//! The hardware backend: real screens through DRM/KMS, real devices through
//! libinput, and the seat (who may use them) through libseat.
//!
//! One GPU drives everything: the one the firmware booted on, which is where
//! the screens are plugged. Connectors are matched to roles at start-up and
//! as the set of connected screens changes.
//!
//! `setup` takes the hardware, `render` draws the screens that are due (the
//! pacing decisions are pure, in `backend::pacing`), `connectors` follows
//! screens plugged and unplugged, `session` the virtual terminals and
//! `devices` the input devices.

mod connectors;
mod devices;
mod edid;
mod render;
mod scanout;
mod session;
mod setup;

pub use setup::{init, probe};

use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow};
use coquille_model::{OutputId, OutputRole, Rect, Size as ModelSize};
use smithay::backend::allocator::Fourcc;
use smithay::backend::allocator::gbm::{GbmAllocator, GbmBufferFlags, GbmDevice};
use smithay::backend::drm::compositor::{FrameFlags, PrimaryPlaneElement};
use smithay::backend::drm::exporter::gbm::GbmFramebufferExporter;
use smithay::backend::drm::output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements};
use smithay::backend::drm::{
    DrmDevice, DrmDeviceFd, DrmDeviceNotifier, DrmEvent, DrmNode, Planes, VrrSupport,
};

use smithay::backend::egl::context::ContextPriority;
use smithay::backend::egl::{EGLContext, EGLDevice, EGLDisplay};
use smithay::backend::libinput::{LibinputInputBackend, LibinputSessionInterface};
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::session::libseat::LibSeatSession;
use smithay::backend::session::{Event as SessionEvent, Session};
use smithay::backend::udev::{UdevBackend, UdevEvent, all_gpus, primary_gpu};
use smithay::output::{Mode as OutputMode, Output, PhysicalProperties, Scale as OutputScale};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{LoopHandle, RegistrationToken};
use smithay::reexports::drm::Device as _;
use smithay::reexports::drm::control::Device as _;
use smithay::reexports::drm::control::{ModeTypeFlags, connector, crtc};
use smithay::reexports::input::Libinput;
use smithay::reexports::rustix;
use smithay::reexports::rustix::fs::OFlags;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::DeviceFd;
use smithay::reexports::wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::backend::renderer::ImportDma;
use smithay::utils::IsAlive;
use smithay::wayland::seat::WaylandFocus;
use smithay::wayland::compositor::{TraversalAction, with_surface_tree_downward};
use smithay::wayland::dmabuf::{DmabufFeedback, DmabufFeedbackBuilder, SurfaceDmabufFeedbackState};
use smithay::wayland::drm_syncobj::{DrmSyncobjState, supports_syncobj_eventfd};
use smithay_drm_extras::drm_scanner::DrmScanner;
use tracing::{debug, error, info, warn};

use super::Backend;
use super::hotplug::{Connection, should_draw_screen};

use super::pacing::{FramePacer, Outcome};
use crate::config::{GameConfig, MouseConfig, ScaleConfig, TouchpadClick, TouchpadConfig};
use crate::game::Boost;
use crate::outputs::{Connected, ModeInfo, RoleConfig, assign_roles, origins, pick_mode};
use crate::render::scene::{self, Layers, PanelAnimation, SceneElement};
use crate::render::shaders::Shaders;
use crate::shell::ScreenInfo;
use crate::state::State;
use scanout::{Attempt, Composition, FramePath, ScanoutFrame, ScanoutStats};

type Allocator = GbmAllocator<DrmDeviceFd>;

type Exporter = GbmFramebufferExporter<DrmDeviceFd>;

type OutputManager = DrmOutputManager<Allocator, Exporter, Option<ScanoutFrame>, DrmDeviceFd>;

type ScreenSurface = DrmOutput<Allocator, Exporter, Option<ScanoutFrame>, DrmDeviceFd>;

/// Eight bits per channel, which every screen and driver accepts. Tried in
/// order: the screen needs no alpha channel, so those without come first.
const COLOR_FORMATS: [Fourcc; 4] = [
    Fourcc::Xrgb8888,
    Fourcc::Xbgr8888,
    Fourcc::Argb8888,
    Fourcc::Abgr8888,
];

/// A known screen, lit when connected or parked while its connector is off.
struct Screen {
    id: OutputId,
    name: String,
    connector: connector::Handle,
    crtc: crtc::Handle,
    mode: smithay::reexports::drm::control::Mode,
    connection: Connection,
    /// `None` while the connector is disconnected or waiting to recover.
    /// Dropping the `DrmOutput` releases its CRTC and planes in KMS and
    /// discards any stuck pending-frame state inside `DrmCompositor`.
    surface: Option<ScreenSurface>,
    /// Where it is in its frame cycle, and which frames showed the lock.
    pacer: FramePacer,
    /// Active timer ending a no-change or failed frame cycle.
    frame_timer: Option<RegistrationToken>,
    /// Active timer telling clients a frame went by on a game's screen.
    callback_timer: Option<RegistrationToken>,
    /// Duration of one refresh.
    frame: Duration,
    /// A frame was shown on it already: the first one is logged, to time the
    /// start of the session.
    shown: bool,
    /// Game mode: the shortcuts this screen may still take.
    boost: Boost,
    scanout_stats: ScanoutStats,
    /// The refresh rate follows the game at the moment.
    vrr_on: bool,
    /// The screen and the driver can follow a game without a mode set.
    vrr_usable: bool,
    /// What clients hear about the buffers this screen can show as they
    /// are, if it could be built.
    feedback: Option<ScanoutFeedback>,
    /// The game told so, to tell it back the usual feedback when it leaves.
    fed: Option<WlSurface>,
    /// The cursor plane may be used: given up after it made a frame fail.
    cursor_plane: bool,
}

impl Screen {
    /// Whether this screen is connected and owns an active DRM surface.
    fn is_connected(&self) -> bool {
        self.connection.is_connected() && self.surface.is_some()
    }
}

/// The dmabuf feedback of a screen: the usual one, and the one given to a
/// game holding it, which also names the formats its primary plane shows
/// directly (`TrancheFlags::Scanout`), so that the game allocates buffers
/// the screen can show without compositing.
struct ScanoutFeedback {
    usual: DmabufFeedback,
    scanout: DmabufFeedback,
}

impl ScanoutFeedback {
    fn new(
        renderer: &GlesRenderer,
        device: &DrmDevice,
        surface: &ScreenSurface,
    ) -> anyhow::Result<Self> {
        let render_node = EGLDevice::device_for_display(renderer.egl_context().display())
            .ok()
            .and_then(|device| device.try_get_render_node().ok().flatten())
            .context("no render node")?;
        let scanout_node =
            DrmNode::from_file(device.device_fd()).context("cannot identify the screen's GPU")?;
        let formats = renderer.dmabuf_formats();
        let primary =
            surface.with_compositor(|compositor| compositor.surface().plane_info().formats.clone());
        // Only what can be composited too: scanout may always fail.
        let scanout: Vec<_> = primary.intersection(&formats).copied().collect();
        let usual = DmabufFeedbackBuilder::new(render_node.dev_id(), formats.clone()).build()?;
        let scanout = DmabufFeedbackBuilder::new(render_node.dev_id(), formats)
            .add_preference_tranche(scanout_node.dev_id(), TrancheFlags::Scanout, scanout, 4..=6)
            .build()?;
        Ok(Self { usual, scanout })
    }
}

/// What the compositor lets the planes of the screen show as they are: the
/// game's buffer on the primary plane in game mode, whatever its format,
/// and the pointer on its own plane.
fn frame_flags(scanout: bool, cursor_plane: bool) -> FrameFlags {
    let mut flags = FrameFlags::empty();
    if scanout {
        flags |=
            FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT | FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT_ANY;
    }
    if cursor_plane {
        flags |= FrameFlags::ALLOW_CURSOR_PLANE_SCANOUT;
    }
    flags
}

pub struct Udev {
    session: LibSeatSession,
    libinput: Libinput,
    pub renderer: GlesRenderer,
    pub shaders: Shaders,
    manager: OutputManager,
    /// Tracks connector plug/unplug transitions on the active GPU.
    scanner: DrmScanner,
    screens: Vec<Screen>,
    connector_timer: Option<RegistrationToken>,
    next_output_id: u32,
    roles: RoleConfig,
    scales: ScaleConfig,
    /// False while another virtual terminal is shown.
    active: bool,
    /// False while screens are powered off via DPMS (idle sleep).
    outputs_powered: bool,
    /// Explicit synchronisation with clients, where the driver has it.
    pub syncobj: Option<DrmSyncobjState>,
    /// What the configuration allows in game mode, as it was read last.
    game: GameConfig,
    mouse: MouseConfig,
    touchpad: TouchpadConfig,
    pointer_devices: Vec<smithay::reexports::input::Device>,
    keyboard_devices: Vec<smithay::reexports::input::Device>,
}

/// A plugged screen found while scanning, before it is lit.
struct Found {
    connector: connector::Info,
    crtc: crtc::Handle,
    name: String,
    mode: smithay::reexports::drm::control::Mode,
}

/// A GPU ready to draw, with its screens not lit yet.
struct Gpu {
    renderer: GlesRenderer,
    shaders: Shaders,
    manager: OutputManager,
}

impl Udev {
    /// Coquille is quitting: the screens keep their last image, for the
    /// login screen or the console to take over. Turning them off on the way
    /// out was seen to wait 3 s per screen on NVIDIA (decisions-techniques.md), with
    /// nothing gained since the next owner sets them up again.
    pub fn leave_screens(&mut self) {
        for screen in &mut self.screens {
            screen.scanout_stats.finish(&screen.name);
        }
        self.manager.pause();
    }

    /// Resets per-screen lock presentation tracking after unlocking.
    pub fn clear_lock_frames(&mut self) {
        for screen in &mut self.screens {
            screen.pacer.clear_lock();
        }
    }

    /// The configuration was read again: what it allows in game mode takes
    /// effect at the next frame. Nothing moves when it says the same as
    /// before, so that a shortcut given up after a failure stays given up.
    pub fn set_game(&mut self, game: &GameConfig) {
        if *game == self.game {
            return;
        }
        info!(
            direct_scanout = game.direct_scanout(),
            vrr = game.vrr(),
            "game mode: settings changed"
        );
        for screen in &mut self.screens {
            let vrr = game.vrr() && screen.vrr_usable;
            screen.boost.allow(game.direct_scanout(), vrr);
        }
        self.game = game.clone();
    }

    /// Whether this VT session currently holds the DRM master.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// The screens that show what is drawn right now: none while another
    /// virtual terminal is shown or the screens sleep, else the connected
    /// ones.
    pub fn visible_screen_ids(&self) -> Vec<OutputId> {
        if self.can_draw() {
            self.connected_screen_ids()
        } else {
            Vec::new()
        }
    }

    pub fn switch_vt(&mut self, vt: i32) {
        if let Err(error) = self.session.change_vt(vt) {
            warn!(vt, %error, "cannot switch terminal");
        }
    }

    /// True when the session holds the DRM device and screens are powered on.
    pub(crate) fn can_draw(&self) -> bool {
        self.active && self.outputs_powered
    }

    /// Turns every screen off via DRM DPMS (`false`) or prepares them to
    /// resume displaying frames (`true`).
    pub fn set_outputs_power(&mut self, on: bool) {
        if self.outputs_powered == on {
            return;
        }
        self.outputs_powered = on;
        if !self.active {
            debug!(on, "outputs power state recorded while session is paused");
            return;
        }
        if on {
            info!("waking outputs (DPMS on)");
            for screen in &mut self.screens {
                screen.pacer.stop();
                // Asked again with the next frame of a game.
                screen.vrr_on = false;
                // A disconnected screen has no surface: it is lit again when
                // its connector comes back (`sync_connectors`).
                let Some(surface) = &screen.surface else {
                    continue;
                };
                surface.with_compositor(|compositor| {
                    if let Err(error) = compositor.reset_state() {
                        warn!(crtc = ?screen.crtc, %error, "cannot reset DRM state on wake");
                    }
                    compositor.reset_buffer_ages();
                });
            }
        } else {
            info!("powering outputs off (DPMS off)");
            for screen in &mut self.screens {
                screen.scanout_stats.finish(&screen.name);
                screen.pacer.stop();
                screen.vrr_on = false;
                let Some(surface) = &screen.surface else {
                    continue;
                };
                let cleared = surface.with_compositor(|compositor| compositor.clear());
                if let Err(error) = cleared {
                    warn!(crtc = ?screen.crtc, %error, "cannot power off output");
                }
            }
        }
    }

    /// Offers explicit synchronisation to clients when the driver can do it;
    /// the proprietary NVIDIA driver needs it for flicker-free clients.
    pub fn init_explicit_sync(&mut self, dh: &smithay::reexports::wayland_server::DisplayHandle) {
        let fd = self.manager.device().device_fd().clone();
        if supports_syncobj_eventfd(&fd) {
            self.syncobj = Some(DrmSyncobjState::new::<State>(dh, fd));
            info!("explicit sync is available");
        } else {
            info!("explicit sync is not available on this GPU");
        }
    }

    fn connected_screen_ids(&self) -> Vec<OutputId> {
        self.screens
            .iter()
            .filter(|screen| screen.is_connected())
            .map(|screen| screen.id)
            .collect()
    }
}

impl Drop for Udev {
    fn drop(&mut self) {
        // Ensure DRM outputs are paused even on early error returns or panics,
        // avoiding a 3 s per-screen teardown stall on NVIDIA.
        self.leave_screens();
    }
}

/// Tells every surface of a window tree that asked for it which buffers
/// suit it.
fn set_feedback(surface: &WlSurface, feedback: &DmabufFeedback) {
    with_surface_tree_downward(
        surface,
        (),
        |_, _, &()| TraversalAction::DoChildren(()),
        |_, states, &()| {
            if let Some(state) = SurfaceDmabufFeedbackState::from_states(states) {
                state.set_feedback(feedback);
            }
        },
        |_, _, &()| true,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_is_shown_whatever_its_format_with_the_pointer_on_its_plane() {
        let flags = frame_flags(true, true);
        assert!(flags.contains(FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT_ANY));
        assert!(flags.contains(FrameFlags::ALLOW_CURSOR_PLANE_SCANOUT));
        assert!(!flags.contains(FrameFlags::ALLOW_OVERLAY_PLANE_SCANOUT));
    }

    #[test]
    fn the_desktop_only_uses_the_cursor_plane() {
        assert_eq!(
            frame_flags(false, true),
            FrameFlags::ALLOW_CURSOR_PLANE_SCANOUT
        );
        // Given up after a failure: everything is composited.
        assert!(frame_flags(false, false).is_empty());
    }
}
