//! The hardware backend: real screens through DRM/KMS, real devices through
//! libinput, and the seat (who may use them) through libseat.
//!
//! One GPU drives everything: the one the firmware booted on, which is where
//! the screens are plugged. Screens are assigned roles once, at start-up;
//! known connectors that power off and come back are recovered in place.

use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow};
use coquille_model::{OutputId, Rect, Size as ModelSize};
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
use smithay_drm_extras::display_info;
use smithay_drm_extras::drm_scanner::{DrmScanEvent, DrmScanner};
use tracing::{debug, error, info, warn};

use super::Backend;
use super::hotplug::{
    Connection, ConnectorEvent, HotplugAction, RECOVERY_RETRY_DELAY, decide_event,
    needs_recovery_retry, next_recovery_failure, should_draw_screen,
};
use crate::config::{GameConfig, MouseConfig, ScaleConfig, TouchpadClick, TouchpadConfig};
use crate::game::{Boost, FrameNote};
use crate::outputs::{Connected, ModeInfo, RoleConfig, assign_roles, origins, pick_mode};
use crate::render::scene::{self, Layers, PanelAnimation, SceneElement};
use crate::render::shaders::Shaders;
use crate::shell::ScreenInfo;
use crate::state::State;

type Allocator = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;
type OutputManager = DrmOutputManager<Allocator, Exporter, (), DrmDeviceFd>;
type ScreenSurface = DrmOutput<Allocator, Exporter, (), DrmDeviceFd>;

/// Eight bits per channel, which every screen and driver accepts. Tried in
/// order: the screen needs no alpha channel, so those without come first.
const COLOR_FORMATS: [Fourcc; 4] = [
    Fourcc::Xrgb8888,
    Fourcc::Xbgr8888,
    Fourcc::Argb8888,
    Fourcc::Abgr8888,
];

/// Where a screen is in its frame cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pacing {
    /// Nothing pending: a redraw may start at once.
    Idle,
    /// A frame is on its way to the screen, or one brought no change and a
    /// timer stands in for the screen's refresh. A redraw asked for in the
    /// meantime (see [`crate::redraw::Pending`]) starts as soon as it is done.
    Waiting,
}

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
    pacing: Pacing,
    /// Active timer ending a no-change or failed frame cycle.
    frame_timer: Option<RegistrationToken>,
    /// Active timer telling clients a frame went by on a game's screen.
    callback_timer: Option<RegistrationToken>,
    /// Active delayed retry timer after a failed reconnect mode set.
    recovery_timer: Option<RegistrationToken>,
    /// Duration of one refresh.
    frame: Duration,
    /// Frames that failed in a row, to keep the log readable.
    failures: u32,
    /// A frame was shown on it already: the first one is logged, to time the
    /// start of the session.
    shown: bool,
    /// Game mode: the shortcuts this screen may still take.
    boost: Boost,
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
    /// The frame currently queued in KMS was rendered while locked.
    pending_lock_frame: bool,
    /// A locked frame has already been presented (or confirmed unchanged) since
    /// the last unlocked frame.
    locked_frame_shown: bool,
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

/// Prepares rendering and mode setting on an opened GPU. The screens are left
/// as the login screen left them, until each one is lit.
fn prepare(fd: OwnedFd) -> anyhow::Result<(Gpu, DrmDeviceNotifier)> {
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));
    let node = DrmNode::from_file(&fd).context("cannot identify the GPU")?;
    // Turning every screen off first (`true`) was seen to wait 3 s per screen
    // on NVIDIA after a login from GDM, the screens black meanwhile (see
    // decisions-techniques.md). Each screen keeps the CRTC the login screen gave it (the scanner
    // restores it), so lighting it is the first change.
    let (drm, drm_events) =
        crate::startup::timed("DRM device set up", || DrmDevice::new(fd.clone(), false))
            .context("cannot set up DRM")?;
    let gbm = GbmDevice::new(fd).context("cannot set up GBM")?;

    let mut renderer = crate::startup::timed("EGL renderer created", || create_renderer(&gbm))?;
    let shaders = crate::startup::timed("shaders compiled", || Shaders::compile(&mut renderer))
        .context("cannot compile the shaders")?;

    let render_node = EGLDevice::device_for_display(renderer.egl_context().display())
        .ok()
        .and_then(|device| device.try_get_render_node().ok().flatten())
        .unwrap_or(node);
    let allocator = GbmAllocator::new(
        gbm.clone(),
        GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
    );
    let exporter = GbmFramebufferExporter::new(gbm.clone(), Some(render_node).into());
    let render_formats = renderer.egl_context().dmabuf_render_formats().clone();
    let manager = DrmOutputManager::new(
        drm,
        allocator,
        exporter,
        Some(gbm),
        COLOR_FORMATS,
        render_formats,
    );
    let gpu = Gpu {
        renderer,
        shaders,
        manager,
    };
    Ok((gpu, drm_events))
}

/// The role and place of each screen found; `None` for a screen left off.
/// Roles go by the shape of the screens, places by their logical size.
fn plan(found: &[Found], roles: &RoleConfig, scales: &ScaleConfig) -> Vec<Option<ScreenInfo>> {
    let connected: Vec<Connected> = found
        .iter()
        .map(|screen| {
            let (w, h) = screen.mode.size();
            Connected {
                name: screen.name.clone(),
                size: ModelSize::new(i32::from(w), i32::from(h)),
            }
        })
        .collect();
    let roles = assign_roles(&connected, roles);
    let placed: Vec<_> = connected
        .iter()
        .zip(&roles)
        .filter_map(|(screen, role)| {
            let role = (*role)?;
            Some((role, scales.of(role).logical(screen.size)))
        })
        .collect();
    let mut places = origins(&placed).into_iter().zip(&placed);

    let screens = found.iter().zip(roles);
    screens
        .map(|(found, role)| {
            let role = role?;
            let (corner, (_, size)) = places.next()?;
            Some(ScreenInfo {
                id: OutputId(found.crtc.into()),
                role,
                rect: Rect::new(corner.x, corner.y, size.w, size.h),
                scale: scales.of(role),
            })
        })
        .collect()
}

/// Debug aid: examines the GPU and the screens without showing anything,
/// which works from inside another session. Everything short of taking the
/// seat and setting modes is exercised.
pub fn probe(roles: &RoleConfig, scales: &ScaleConfig) -> anyhow::Result<()> {
    let path = gpu_path("seat0")?;
    info!(gpu = %path.display(), "probing this GPU");
    let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let fd = rustix::fs::open(&path, flags, rustix::fs::Mode::empty())
        .with_context(|| format!("cannot open {}", path.display()))?;
    let (mut gpu, _events) = prepare(fd)?;
    // Marked inactive, the device leaves the screens alone when it is closed.
    gpu.manager.pause();

    let mut scanner = DrmScanner::new();
    let found = scan(&mut scanner, &gpu.manager)?;
    for (screen, info) in found.iter().zip(plan(&found, roles, scales)) {
        let mode = OutputMode::from(screen.mode);
        info!(
            name = screen.name,
            width = mode.size.w,
            height = mode.size.h,
            refresh_mhz = mode.refresh,
            role = ?info.map(|info| info.role),
            position = ?info.map(|info| (info.rect.x, info.rect.y)),
            scale = ?info.map(|info| info.scale.get()),
            vrr_capable = ?flag(
                gpu.manager.device(),
                screen.connector.handle(),
                "vrr_capable"
            ),
            vrr_switch = flag(gpu.manager.device(), screen.crtc, "VRR_ENABLED").is_some(),
            "screen found"
        );
    }
    let sync = supports_syncobj_eventfd(gpu.manager.device().device_fd());
    info!(
        screens = found.len(),
        explicit_sync = sync,
        "probe done: nothing was displayed"
    );
    Ok(())
}

/// Takes the seat, opens the GPU and lights every screen that gets a role.
pub fn init(
    handle: &LoopHandle<'static, State>,
    roles: &RoleConfig,
    scales: &ScaleConfig,
    game: &GameConfig,
    mouse: &MouseConfig,
    touchpad: &TouchpadConfig,
) -> anyhow::Result<(Udev, Vec<(ScreenInfo, Output)>)> {
    let (mut session, session_events) =
        LibSeatSession::new().map_err(|error| anyhow!("cannot take the seat: {error}"))?;
    let seat = session.seat();
    info!(seat, active = session.is_active(), "seat taken");

    let path = gpu_path(&seat)?;
    info!(gpu = %path.display(), "using this GPU");
    let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
    let fd = session
        .open(&path, flags)
        .map_err(|error| anyhow!("cannot open {}: {error}", path.display()))?;
    let (gpu, drm_events) = prepare(fd)?;
    let Gpu {
        mut renderer,
        shaders,
        mut manager,
    } = gpu;

    let udev_backend = UdevBackend::new(&seat)
        .map_err(|error| anyhow!("cannot monitor DRM devices on seat {seat}: {error}"))?;
    let mut scanner = DrmScanner::new();
    let found = scan(&mut scanner, &manager)?;
    let mut screens = Vec::new();
    let mut outputs = Vec::new();
    for (found, info) in found.iter().zip(plan(&found, roles, scales)) {
        let Some(info) = info else {
            warn!(name = found.name, "this screen has no role and stays off");
            continue;
        };
        let step = format!("screen {} lit", found.name);
        let lit = crate::startup::timed(&step, || {
            light(&mut manager, &mut renderer, found, &info, game)
        });
        match lit {
            Ok((screen, output)) => {
                screens.push(screen);
                outputs.push((info, output));
            }
            Err(error) => error!(name = found.name, "cannot light this screen: {error:#}"),
        }
    }
    if screens.is_empty() {
        return Err(anyhow!("no screen could be lit"));
    }

    let mut libinput =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    libinput
        .udev_assign_seat(&seat)
        .map_err(|()| anyhow!("cannot attach input devices to seat {seat}"))?;

    handle
        .insert_source(
            LibinputInputBackend::new(libinput.clone()),
            |event, _, state| {
                if let smithay::backend::input::InputEvent::DeviceAdded { ref device } = event {
                    let led_state = state
                        .seat
                        .get_keyboard()
                        .map(|keyboard| keyboard.led_state());
                    if let Backend::Udev(udev) = &mut state.backend {
                        udev.device_added(device, led_state);
                    }
                    // The settings screen shows the touchpad's settings
                    // only when there is one.
                    state.shell_changed();
                } else if let smithay::backend::input::InputEvent::DeviceRemoved { ref device } =
                    event
                {
                    if let Backend::Udev(udev) = &mut state.backend {
                        udev.device_removed(device);
                    }
                    state.shell_changed();
                }
                state.process_input_event(event);
            },
        )
        .map_err(|error| anyhow!("cannot watch input devices: {error}"))?;
    handle
        .insert_source(session_events, |event, _, state| state.session_event(event))
        .map_err(|error| anyhow!("cannot watch the session: {error}"))?;
    handle
        .insert_source(drm_events, |event, _, state| match event {
            DrmEvent::VBlank(crtc) => state.frame_shown(crtc),
            DrmEvent::Error(error) => error!(%error, "DRM error"),
        })
        .map_err(|error| anyhow!("cannot watch the screens: {error}"))?;
    handle
        .insert_source(udev_backend, |event, _, state| state.udev_event(event))
        .map_err(|error| anyhow!("cannot watch DRM devices: {error}"))?;

    let udev = Udev {
        session,
        libinput,
        renderer,
        shaders,
        manager,
        scanner,
        screens,
        active: true,
        outputs_powered: true,
        syncobj: None,
        game: game.clone(),
        mouse: mouse.clone(),
        touchpad: touchpad.clone(),
        pointer_devices: Vec::new(),
        keyboard_devices: Vec::new(),
    };
    Ok((udev, outputs))
}

/// The GPU the firmware booted on, else the first one of the seat.
fn gpu_path(seat: &str) -> anyhow::Result<PathBuf> {
    let primary = primary_gpu(seat).context("cannot list GPUs")?;
    match primary {
        Some(path) => Ok(path),
        None => all_gpus(seat)
            .context("cannot list GPUs")?
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("no GPU on seat {seat}")),
    }
}

/// Creates the GLES renderer of a GPU.
#[expect(unsafe_code, reason = "Smithay only offers unsafe constructors here")]
fn create_renderer(gbm: &GbmDevice<DrmDeviceFd>) -> anyhow::Result<GlesRenderer> {
    // SAFETY: the display must not be terminated behind Smithay's back by
    // other EGL code using the same native display; nothing else in this
    // process creates an EGL display.
    let display = unsafe { EGLDisplay::new(gbm.clone()) }.context("cannot set up EGL")?;
    let context = EGLContext::new_with_priority(&display, ContextPriority::High)
        .context("cannot create the EGL context")?;
    // SAFETY: the context must not be current on another thread; it was just
    // created on this one and is handed over to the renderer.
    unsafe { GlesRenderer::new(context) }.context("cannot create the renderer")
}

/// The value of an on/off property of a connector or a CRTC, `None` when the
/// driver does not have it. Game mode reads what the screen and the driver
/// say about a variable refresh rate this way.
fn flag<H>(device: &DrmDevice, object: H, name: &str) -> Option<bool>
where
    H: smithay::reexports::drm::control::ResourceHandle,
{
    let properties = device.get_properties(object).ok()?;
    let (handles, values) = properties.as_props_and_values();
    handles.iter().zip(values).find_map(|(handle, value)| {
        let property = device.get_property(*handle).ok()?;
        (property.name().to_str() == Ok(name)).then_some(*value != 0)
    })
}

fn connector_name(connector: &connector::Info) -> String {
    format!(
        "{}-{}",
        connector.interface().as_str(),
        connector.interface_id()
    )
}

/// Every plugged screen that has a CRTC to drive it, with the mode to use.
fn scan(scanner: &mut DrmScanner, manager: &OutputManager) -> anyhow::Result<Vec<Found>> {
    let device = manager.device();
    let events = scanner
        .scan_connectors(device)
        .context("cannot scan connectors")?;

    let mut found = Vec::new();
    for event in events {
        let DrmScanEvent::Connected {
            connector,
            crtc: Some(crtc),
        } = event
        else {
            continue;
        };
        let name = connector_name(&connector);
        let modes: Vec<ModeInfo> = connector
            .modes()
            .iter()
            .map(|mode| {
                let (w, h) = mode.size();
                ModeInfo {
                    size: ModelSize::new(i32::from(w), i32::from(h)),
                    refresh: OutputMode::from(*mode).refresh,
                    preferred: mode.mode_type().contains(ModeTypeFlags::PREFERRED),
                }
            })
            .collect();
        let Some(mode) = pick_mode(&modes).map(|index| connector.modes()[index]) else {
            warn!(name, "this screen offers no mode");
            continue;
        };
        found.push(Found {
            connector,
            crtc,
            name,
            mode,
        });
    }
    // Scan order is not stable across boots; names are.
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// Lists the DRM planes usable on a CRTC, excluding NVIDIA overlay planes.
fn screen_planes(device: &DrmDevice, crtc: crtc::Handle) -> anyhow::Result<Planes> {
    let mut planes = device.planes(&crtc).context("cannot list planes")?;
    let driver = device.get_driver().context("cannot identify the driver")?;
    let is_nvidia = [driver.name(), driver.description()]
        .iter()
        .any(|text| text.to_string_lossy().to_lowercase().contains("nvidia"));
    if is_nvidia {
        // Its overlay planes are too restricted to be worth trying.
        planes.overlay = Vec::new();
    }
    Ok(planes)
}

/// Initializes (or re-initializes) the `DrmOutput` for a connector/CRTC/mode,
/// probing VRR support and building dmabuf scanout feedback.
fn init_surface(
    manager: &mut OutputManager,
    renderer: &mut GlesRenderer,
    connector: connector::Handle,
    crtc: crtc::Handle,
    mode: smithay::reexports::drm::control::Mode,
    output: &Output,
) -> anyhow::Result<(ScreenSurface, Option<VrrSupport>, Option<ScanoutFeedback>)> {
    let planes = screen_planes(manager.device(), crtc)?;
    let surface = manager
        .lock()
        .initialize_output::<GlesRenderer, SceneElement>(
            crtc,
            mode,
            &[connector],
            output,
            Some(planes),
            renderer,
            &DrmOutputRenderElements::default(),
        )
        .map_err(|error| anyhow!("{error}"))?;

    // Game mode: what this screen and the driver say about a variable
    // refresh rate. It is only used where it needs no mode set, which would
    // blank the screen each time a game starts or stops.
    let vrr = surface
        .with_compositor(|compositor| compositor.vrr_supported(connector))
        .ok();
    let feedback = match ScanoutFeedback::new(renderer, manager.device(), &surface) {
        Ok(feedback) => Some(feedback),
        Err(error) => {
            warn!(
                name = output.name(),
                "no scanout feedback for games: {error:#}"
            );
            None
        }
    };
    Ok((surface, vrr, feedback))
}

/// Sets a screen's mode and prepares its frame cycle.
fn light(
    manager: &mut OutputManager,
    renderer: &mut GlesRenderer,
    found: &Found,
    info: &ScreenInfo,
    game: &GameConfig,
) -> anyhow::Result<(Screen, Output)> {
    let device = manager.device();
    let connector = &found.connector;
    let edid = display_info::for_connector(device, connector.handle());
    let describe = |text: Option<String>| text.unwrap_or_else(|| "Unknown".into());
    let (width_mm, height_mm) = connector.size().unwrap_or((0, 0));
    let output = Output::new(
        found.name.clone(),
        PhysicalProperties {
            size: (width_mm as i32, height_mm as i32).into(),
            subpixel: connector.subpixel().into(),
            make: describe(edid.as_ref().and_then(|edid| edid.make())),
            model: describe(edid.as_ref().and_then(|edid| edid.model())),
            serial_number: describe(edid.as_ref().and_then(|edid| edid.serial())),
        },
    );
    let mode = OutputMode::from(found.mode);
    let position = (info.rect.x, info.rect.y).into();
    output.set_preferred(mode);
    let scale = OutputScale::Fractional(info.scale.get());
    output.change_current_state(Some(mode), None, Some(scale), Some(position));

    let (surface, vrr, feedback) = init_surface(
        manager,
        renderer,
        connector.handle(),
        found.crtc,
        found.mode,
        &output,
    )?;
    let vrr_usable = matches!(vrr, Some(VrrSupport::Supported));
    info!(
        name = found.name,
        role = ?info.role,
        width = mode.size.w,
        height = mode.size.h,
        refresh_mhz = mode.refresh,
        scale = info.scale.get(),
        vrr = ?vrr,
        vrr_for_games = game.vrr() && vrr_usable,
        direct_scanout_for_games = game.direct_scanout(),
        "screen lit"
    );
    let screen = Screen {
        feedback,
        fed: None,
        cursor_plane: true,
        pending_lock_frame: false,
        locked_frame_shown: false,
        id: info.id,
        name: found.name.clone(),
        connector: connector.handle(),
        crtc: found.crtc,
        mode: found.mode,
        connection: Connection::Connected,
        surface: Some(surface),
        pacing: Pacing::Idle,
        frame_timer: None,
        callback_timer: None,
        recovery_timer: None,
        frame: Duration::from_secs_f64(1000.0 / f64::from(mode.refresh.max(1))),
        failures: 0,
        shown: false,
        boost: Boost::new(game.direct_scanout(), game.vrr() && vrr_usable),
        vrr_on: false,
        vrr_usable,
    };
    Ok((screen, output))
}

impl Udev {
    /// Coquille is quitting: the screens keep their last image, for the
    /// login screen or the console to take over. Turning them off on the way
    /// out was seen to wait 3 s per screen on NVIDIA (decisions-techniques.md), with
    /// nothing gained since the next owner sets them up again.
    pub fn leave_screens(&mut self) {
        self.manager.pause();
    }

    /// Resets per-screen lock presentation tracking after unlocking.
    pub fn clear_lock_frames(&mut self) {
        for screen in &mut self.screens {
            screen.pending_lock_frame = false;
            screen.locked_frame_shown = false;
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

    pub fn device_added(
        &mut self,
        device: &smithay::reexports::input::Device,
        led_state: Option<smithay::input::keyboard::LedState>,
    ) {
        if device.has_capability(smithay::reexports::input::DeviceCapability::Pointer) {
            let mut dev = device.clone();
            if is_touchpad(&dev) {
                info!(name = %device.name(), "touchpad added");
                apply_touchpad_to_device(&mut dev, &self.touchpad);
            } else {
                info!(name = %device.name(), "pointer device added");
                apply_mouse_to_device(&mut dev, &self.mouse);
            }
            if !self.pointer_devices.contains(&dev) {
                self.pointer_devices.push(dev);
            }
        }
        if device.has_capability(smithay::reexports::input::DeviceCapability::Keyboard) {
            info!(name = %device.name(), "keyboard device added");
            let mut dev = device.clone();
            if let Some(led_state) = led_state {
                dev.led_update(led_state.into());
            }
            if !self.keyboard_devices.contains(&dev) {
                self.keyboard_devices.push(dev);
            }
        }
    }

    pub fn device_removed(&mut self, device: &smithay::reexports::input::Device) {
        self.pointer_devices.retain(|d| d != device);
        self.keyboard_devices.retain(|d| d != device);
    }

    pub fn update_led_state(&mut self, led_state: smithay::input::keyboard::LedState) {
        let leds = led_state.into();
        for device in &mut self.keyboard_devices {
            device.led_update(leds);
        }
    }

    /// The mouse and the touchpad each get their own settings, when they
    /// changed.
    pub fn set_pointers(&mut self, mouse: &MouseConfig, touchpad: &TouchpadConfig) {
        if *mouse != self.mouse {
            info!(?mouse, "mouse settings changed");
            self.mouse = mouse.clone();
            for device in self
                .pointer_devices
                .iter_mut()
                .filter(|device| !is_touchpad(device))
            {
                apply_mouse_to_device(device, mouse);
            }
        }
        if *touchpad != self.touchpad {
            info!(?touchpad, "touchpad settings changed");
            self.touchpad = touchpad.clone();
            for device in self
                .pointer_devices
                .iter_mut()
                .filter(|device| is_touchpad(device))
            {
                apply_touchpad_to_device(device, touchpad);
            }
        }
    }

    /// A touchpad is plugged in (a laptop).
    pub fn has_touchpad(&self) -> bool {
        self.pointer_devices.iter().any(is_touchpad)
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
    fn can_draw(&self) -> bool {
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
                screen.pacing = Pacing::Idle;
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
                screen.pacing = Pacing::Idle;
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

/// Per-batch scene data shared across every output rendered in one `redraw_screens`
/// cycle so `refresh_chrome`, `refresh_switcher`, `panels` and `wallpapers` run once.
struct FrameScene {
    locked: bool,
    lock_surfaces: Vec<(WlSurface, Rect)>,
    overlay: Vec<crate::render::scene::Shape>,
    overlay_alpha: f32,
    switcher: Option<crate::render::scene::SwitcherPanel>,
    panels: Vec<crate::panels::Panel>,
    wallpapers: Vec<(MemoryRenderBuffer, Rect)>,
    freeze: Vec<(MemoryRenderBuffer, Rect)>,
    pointer: smithay::utils::Point<f64, smithay::utils::Logical>,
    now: Instant,
}

impl State {
    fn prepare_frame_scene(&mut self, all_due_anchored: bool) -> FrameScene {
        let locked = self.is_locked();
        let pointer = self.pointer_location();
        let now = Instant::now();
        let empty = |locked, lock_surfaces| FrameScene {
            locked,
            lock_surfaces,
            overlay: Vec::new(),
            overlay_alpha: 0.0,
            switcher: None,
            panels: Vec::new(),
            wallpapers: Vec::new(),
            freeze: Vec::new(),
            pointer,
            now,
        };
        if locked {
            return empty(true, self.lock_surfaces_to_render());
        }
        self.flush_configures();
        self.panel_glass
            .retain(|(surface, _), _| surface.is_alive());
        let any_unanchored = self
            .outputs
            .iter()
            .any(|screen| !self.is_anchored(screen.id));
        // Fast path when only a game screen is due and another screen holds the shell.
        if all_due_anchored
            && any_unanchored
            && self.switcher.is_none()
            && self.screenshot_mode.is_none()
            && self.gesture.is_none()
            && self.overlay_since.is_none()
        {
            return empty(false, Vec::new());
        }
        self.shell
            .refresh_chrome(&mut self.painter, &self.theme, self.hover);
        self.refresh_switcher();
        let overlay = self.overlay();
        let overlay_alpha = self.overlay_alpha(!overlay.is_empty());
        let accent = self.theme.accent;
        let switcher = self
            .switcher
            .as_ref()
            .and_then(|switcher| switcher.panel(self.switcher_look(switcher.rect), accent));
        let panels = self.panels();
        let wallpapers = self.active_wallpapers();
        let freeze = self.active_freeze();
        FrameScene {
            locked: false,
            lock_surfaces: Vec::new(),
            overlay,
            overlay_alpha,
            switcher,
            panels,
            wallpapers,
            freeze,
            pointer,
            now,
        }
    }

    fn redraw_one_screen(&mut self, index: usize) {
        let anchored = match &self.backend {
            Backend::Udev(udev) => udev
                .screens
                .get(index)
                .is_some_and(|screen| self.is_anchored(screen.id)),
            Backend::Winit(_) => return,
        };
        let scene = self.prepare_frame_scene(anchored);
        let rendered = self.render_screen(index, &scene);
        if rendered && !scene.locked {
            self.keep_animating();
        }
    }

    fn connected_screen_ids(&self) -> Vec<OutputId> {
        match &self.backend {
            Backend::Udev(udev) => udev.connected_screen_ids(),
            Backend::Winit(_) => Vec::new(),
        }
    }

    /// Draws the screens that are due. Called after each batch of events.
    pub fn redraw_screens(&mut self) {
        let Backend::Udev(udev) = &self.backend else {
            return;
        };
        if !udev.can_draw() || !self.redraw.any() {
            return;
        }
        // Only the connected screens asked for, and among them the screens of
        // games first: their frame must not wait for the blur of another
        // screen. A screen still showing its last frame draws once it is done.
        let mut due: Vec<(bool, usize)> = udev
            .screens
            .iter()
            .enumerate()
            .filter(|(_, screen)| {
                screen.surface.is_some()
                    && should_draw_screen(
                        udev.active,
                        screen.connection,
                        screen.pacing == Pacing::Idle,
                        self.redraw.is_due(screen.id),
                    )
            })
            .map(|(index, screen)| (!self.is_anchored(screen.id), index))
            .collect();
        if due.is_empty() {
            self.popups.cleanup();
            return;
        }
        due.sort_by_key(|(not_a_game, _)| *not_a_game);
        let all_due_anchored = due.iter().all(|(not_a_game, _)| !*not_a_game);
        let scene = self.prepare_frame_scene(all_due_anchored);
        let mut rendered_any = false;
        for (_, index) in due {
            rendered_any |= self.render_screen(index, &scene);
        }
        if rendered_any && !scene.locked {
            self.keep_animating();
        }
        self.popups.cleanup();
    }

    /// Draws one screen and sends the frame on its way. Returns `true` when
    /// a frame was actually built/submitted for the screen.
    fn render_screen(&mut self, index: usize, scene: &FrameScene) -> bool {
        let (id, connected) = {
            let Backend::Udev(udev) = &self.backend else {
                return false;
            };
            let Some(screen) = udev.screens.get(index) else {
                return false;
            };
            if !screen.is_connected() {
                return false;
            }
            (screen.id, udev.connected_screen_ids())
        };
        if let Some(true) = self.redraw.take(id, &connected) {
            // What damage tracking cannot see: the next frame is drawn
            // whole. Forgetting the buffers' ages is enough; they stay.
            if let Backend::Udev(udev) = &self.backend
                && let Some(surface) = &udev.screens[index].surface
            {
                surface.with_compositor(|compositor| compositor.reset_buffer_ages());
            }
        }
        let locked = scene.locked;
        let scale = self.shell.scale_of(id);
        let cursor = self.cursor(true, scale);
        let dnd_icon = (!locked).then(|| self.dnd_cursor(scale)).flatten();
        let splash = self
            .shell
            .screen(id)
            .map(|info| info.rect)
            .filter(|_| !locked)
            .and_then(|view| self.splash_layer(view));
        let Backend::Udev(udev) = &mut self.backend else {
            return false;
        };
        let Some(screen) = udev.screens.get_mut(index) else {
            return false;
        };
        if !screen.is_connected() {
            return false;
        }
        let Some(view) = self.shell.screen(screen.id).map(|info| info.rect) else {
            return false;
        };
        let scale = scale.get();

        let elements = if locked {
            scene::build_locked(
                &mut udev.renderer,
                view,
                scale,
                &scene.lock_surfaces,
                cursor,
            )
        } else {
            scene::build(
                &mut udev.renderer,
                &udev.shaders,
                &mut self.shell,
                &self.theme,
                Layers {
                    view,
                    scale,
                    overlay: &scene.overlay,
                    panel: scene.switcher.as_ref(),
                    panel_shapes: &mut self.switcher_shapes,
                    panels: &scene.panels,
                    cursor,
                    dnd_icon,
                    wallpapers: &scene.wallpapers,
                    freeze: &scene.freeze,
                    glass: &self.glass,
                    panel_glass: &mut self.panel_glass,
                    bar_glass: &mut self.bar_glass,
                    drop_glass: &mut self.drop_glass,
                    bar_shadow: &mut self.bar_shadow,
                    overlay_shapes: &mut self.overlay_shapes,
                    overlay_alpha: scene.overlay_alpha,
                    panel_motion: PanelAnimation {
                        motions: &mut self.panel_motions,
                        ghosts: &mut self.panel_ghosts,
                        pace: self.pace,
                        pointer: scene.pointer,
                        now: scene.now,
                        splash: splash.as_ref().map(|layer| layer.look),
                    },
                    splash: splash.as_ref(),
                },
            )
        };
        let Screen {
            id,
            crtc,
            surface: Some(surface),
            pacing,
            frame_timer,
            callback_timer,
            frame,
            failures,
            boost,
            vrr_on,
            feedback,
            fed,
            cursor_plane,
            pending_lock_frame,
            locked_frame_shown,
            ..
        } = screen
        else {
            return false;
        };
        let id = *id;
        let crtc = *crtc;
        let frame_duration = *frame;
        // Game mode: a screen held by a fullscreen window may show the
        // buffer of that window as it is, and follow its pace. Every other
        // screen is composited, as it always was. While locked, direct
        // scanout and VRR are bypassed so the lock surface / black screen is
        // always composited.
        let anchored = !locked
            && self
                .shell
                .desk
                .screen(id)
                .is_some_and(|model| model.anchored().is_some());
        // The game hears which buffers the screen shows as they are; a
        // window that stopped being the game hears the usual again.
        let game = self
            .shell
            .desk
            .screen(id)
            .and_then(|model| model.anchored())
            .and_then(|window| self.shell.by_id(window))
            .and_then(|managed| managed.window.wl_surface())
            .map(|surface| surface.into_owned())
            .filter(|_| !locked && boost.scanout(true));
        if *fed != game {
            if let Some(feedback) = feedback {
                if let Some(old) = fed.take().filter(|old| old.alive()) {
                    set_feedback(&old, &feedback.usual);
                }
                if let Some(new) = &game {
                    set_feedback(new, &feedback.scanout);
                }
            }
            *fed = game;
        }
        let wants_vrr = !locked && boost.vrr(anchored);
        if wants_vrr != *vrr_on {
            let switched = surface.with_compositor(|compositor| compositor.use_vrr(wants_vrr));
            match switched {
                Ok(()) => {
                    info!(?crtc, on = wants_vrr, "variable refresh rate switched");
                    *vrr_on = wants_vrr;
                }
                Err(error) => {
                    // Not asked again: the screen keeps its fixed rate.
                    boost.vrr_failed();
                    *vrr_on = false;
                    warn!(?crtc, %error, "the driver refused the variable refresh rate: left off");
                }
            }
        }

        // Around a game (and while locked) the screen is solid black.
        let clear = if locked || anchored {
            [0.0, 0.0, 0.0, 1.0]
        } else {
            self.theme.backdrop.premultiplied()
        };
        let scanout = !locked && boost.scanout(anchored) && self.screenshot_mode.is_none();
        // The game's buffer on the primary plane whatever its format (10
        // bits, with alpha…), and the pointer on the cursor plane, so that a
        // game showing a pointer is still shown as it is. Whatever the
        // driver refuses is composited instead.
        let flags = frame_flags(scanout, *cursor_plane);
        let mut draw = |flags| {
            surface
                .render_frame(&mut udev.renderer, &elements, clear, flags)
                .map(|frame| {
                    let direct = matches!(frame.primary_element, PrimaryPlaneElement::Element(_));
                    (frame.is_empty, direct)
                })
                .map_err(|error| error.to_string())
        };
        let mut rendered = draw(flags);
        let mut gave_up = false;
        if let (Err(error), false) = (&rendered, flags.is_empty()) {
            // Whatever went wrong, the composited path is known to work.
            warn!(
                ?crtc,
                error, scanout, "a frame with planes failed: this screen is composited from now on"
            );
            rendered = draw(FrameFlags::empty());
            if scanout {
                gave_up = boost.scanout_failed();
            }
            if rendered.is_ok() && std::mem::take(cursor_plane) {
                gave_up = true;
            }
        }
        let direct = matches!(rendered, Ok((_, true)));
        match boost.frame_shown(anchored, direct) {
            Some(FrameNote::Direct) => {
                info!(
                    ?crtc,
                    "direct scanout: the buffer of the game is shown as it is"
                );
            }
            Some(FrameNote::Composited) => info!(
                ?crtc,
                elements = elements.len(),
                "direct scanout not possible for this frame: composited \
                 (more than one element means something else is on the screen, \
                 one element that the driver or the buffer format did not allow it)"
            ),
            None => {}
        }
        let queued = match rendered {
            Ok((true, _)) => Ok(false),
            Ok((false, _)) => surface
                .queue_frame(())
                .map(|()| true)
                .map_err(|error| error.to_string()),
            Err(error) => Err(error),
        };
        if queued.is_err() && direct && boost.scanout_failed() {
            warn!(
                ?crtc,
                "a directly shown frame was refused: this screen is composited from now on"
            );
            gave_up = true;
        }
        // A frame that fails while the refresh rate follows the game: the
        // fixed rate is known to work, and comes back with the next frame.
        if queued.is_err() && *vrr_on && boost.vrr_failed() {
            warn!(
                ?crtc,
                "a frame failed with the variable refresh rate on: it is turned off for good"
            );
            gave_up = true;
        }
        if gave_up {
            // Start again from clean buffers, with the next frame.
            surface.reset_buffers();
            self.redraw.whole(id);
        }

        let (sent, failed) = match queued {
            Ok(sent) => {
                *failures = 0;
                (sent, false)
            }
            Err(error) => {
                // Said once, then every few seconds: a broken screen must
                // not flood the log.
                if *failures % 240 == 0 {
                    warn!(?crtc, error, "cannot draw a frame");
                }
                *failures += 1;
                (false, true)
            }
        };
        if locked {
            if sent {
                *pending_lock_frame = true;
            } else if !failed {
                *pending_lock_frame = false;
                *locked_frame_shown = true;
            } else {
                *pending_lock_frame = false;
            }
        } else {
            *pending_lock_frame = false;
            *locked_frame_shown = false;
        }
        // After a failure, another try follows this frame's time.
        if failed {
            self.redraw.screen(id);
        }
        if !sent && !failed && anchored {
            // Nothing changed on a game's screen: it stays ready, so that
            // the game's next frame goes out at once instead of waiting for
            // a refresh that never came (with a variable refresh rate, it
            // would wait for nothing). Clients still hear, a refresh later,
            // that a frame went by.
            *pacing = Pacing::Idle;
            if callback_timer.is_none() {
                let timer = Timer::from_duration(frame_duration);
                let armed = self.loop_handle.insert_source(timer, move |_, _, state| {
                    state.frame_went_by(crtc);
                    TimeoutAction::Drop
                });
                match armed {
                    Ok(token) => *callback_timer = Some(token),
                    Err(error) => error!(%error, "cannot arm a frame timer"),
                }
            }
            return true;
        }
        *pacing = Pacing::Waiting;
        if !sent {
            // Nothing went to the screen, so nothing will come back from it:
            // a timer ends this frame instead.
            if let Some(old) = frame_timer.take() {
                self.loop_handle.remove(old);
            }
            let timer = Timer::from_duration(frame_duration);
            let confirm_locked = locked && !failed && *locked_frame_shown;
            let armed = self.loop_handle.insert_source(timer, move |_, _, state| {
                state.frame_timer_fired(crtc, confirm_locked);
                TimeoutAction::Drop
            });
            match armed {
                Ok(token) => *frame_timer = Some(token),
                Err(error) => {
                    error!(%error, "cannot arm a frame timer");
                    *pacing = Pacing::Idle;
                }
            }
        }
        true
    }

    /// The screen showed the frame that was queued.
    fn frame_shown(&mut self, crtc: crtc::Handle) {
        let outcome = if let Backend::Udev(udev) = &mut self.backend {
            let screen = udev.screens.iter_mut().find(|screen| screen.crtc == crtc);
            if let Some(screen) = screen {
                if let Some(surface) = &screen.surface {
                    if !screen.shown {
                        screen.shown = true;
                        crate::startup::reached(&format!("first frame shown on {}", screen.name));
                    }
                    let submitted = match surface.frame_submitted() {
                        Ok(Some(_)) => true,
                        Ok(None) => false,
                        Err(error) => {
                            debug!(?crtc, %error, "frame not acknowledged");
                            false
                        }
                    };
                    let presented_locked = if submitted {
                        let was_locked = std::mem::take(&mut screen.pending_lock_frame);
                        if was_locked {
                            screen.locked_frame_shown = true;
                        }
                        was_locked || screen.locked_frame_shown
                    } else {
                        false
                    };
                    Some(presented_locked)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(presented_locked) = outcome {
            self.frame_done(crtc, presented_locked);
        }
    }

    /// The fallback/retry timer armed when no frame was sent to DRM fired.
    fn frame_timer_fired(&mut self, crtc: crtc::Handle, presented_locked: bool) {
        if let Backend::Udev(udev) = &mut self.backend
            && let Some(screen) = udev.screens.iter_mut().find(|screen| screen.crtc == crtc)
        {
            screen.frame_timer = None;
        }
        self.frame_done(crtc, presented_locked);
    }

    /// A refresh went by on a game's screen that drew nothing new: clients
    /// may draw again. The screen did not wait for it.
    fn frame_went_by(&mut self, crtc: crtc::Handle) {
        let Backend::Udev(udev) = &mut self.backend else {
            return;
        };
        let Some(screen) = udev.screens.iter_mut().find(|screen| screen.crtc == crtc) else {
            return;
        };
        screen.callback_timer = None;
        if !screen.is_connected() {
            return;
        }
        let id = screen.id;
        self.send_frame_callbacks(Some(id));
    }

    /// A frame cycle ended: clients may draw again, and a redraw asked in
    /// the meantime starts now.
    fn frame_done(&mut self, crtc: crtc::Handle, presented_locked: bool) {
        let Backend::Udev(udev) = &mut self.backend else {
            return;
        };
        let Some(index) = udev.screens.iter().position(|screen| screen.crtc == crtc) else {
            return;
        };
        let powered = udev.can_draw();
        let screen = &mut udev.screens[index];
        screen.pacing = Pacing::Idle;
        let id = screen.id;
        let can_draw = powered && screen.is_connected();

        if presented_locked {
            self.lock_frame_presented(Some(id));
        }
        self.send_frame_callbacks(Some(id));
        if can_draw && self.redraw.is_due(id) {
            self.redraw_one_screen(index);
        }
    }

    /// The screens were powered back on after an idle sleep. Some monitors
    /// drop their connection while asleep: whatever came back meanwhile is
    /// lit again.
    pub fn screens_woke(&mut self) {
        self.sync_connectors();
    }

    /// Handles a udev notification from the DRM subsystem.
    fn udev_event(&mut self, event: UdevEvent) {
        let UdevEvent::Changed { device_id } = event else {
            debug!(?event, "ignoring non-change DRM udev event");
            return;
        };
        let matches_gpu = match &self.backend {
            Backend::Udev(udev) => udev.manager.device().device_id() == device_id,
            Backend::Winit(_) => false,
        };
        if !matches_gpu {
            debug!(device_id, "ignoring udev change for another DRM device");
            return;
        }
        self.sync_connectors();
    }

    /// Rescans DRM connectors and updates known screens that disconnected or
    /// came back. Unknown connectors are ignored (dynamic monitors are out of
    /// scope).
    fn sync_connectors(&mut self) {
        let events = {
            let Backend::Udev(udev) = &mut self.backend else {
                return;
            };
            if !udev.active || !udev.outputs_powered {
                debug!("deferring connector scan while session is paused or outputs are off");
                return;
            }
            match udev.scanner.scan_connectors(udev.manager.device()) {
                Ok(result) => result,
                Err(error) => {
                    warn!(%error, "cannot scan DRM connectors");
                    return;
                }
            }
        };

        let mut handled = Vec::new();
        for event in events {
            let (connector_info, kind) = match event {
                DrmScanEvent::Disconnected { connector, .. } => {
                    (connector, ConnectorEvent::Disconnected)
                }
                DrmScanEvent::Connected { connector, .. } => (connector, ConnectorEvent::Connected),
                DrmScanEvent::Changed { connector, .. } => (connector, ConnectorEvent::Changed),
            };
            let handle = connector_info.handle();
            let action = {
                let Backend::Udev(udev) = &self.backend else {
                    return;
                };
                let known: Vec<_> = udev
                    .screens
                    .iter()
                    .map(|screen| (screen.connector, screen.connection))
                    .collect();
                decide_event(&known, &handle, kind)
            };
            match action {
                HotplugAction::Disconnect { index } => {
                    handled.push(index);
                    self.disconnect_screen(index);
                }
                HotplugAction::Reconnect { index } => {
                    handled.push(index);
                    self.reconnect_screen(index);
                }
                HotplugAction::Noop => {}
                HotplugAction::IgnoreUnknown => {
                    let name = connector_name(&connector_info);
                    info!(
                        name,
                        event = ?kind,
                        "ignoring hotplug event for unknown connector (dynamic monitors are not supported yet)"
                    );
                }
            }
        }

        // If an earlier reconnect failed while the connector stayed connected,
        // a later udev `Changed` event emits no new `DrmScanEvent` unless the
        // mode list changed; retry any known disconnected screen whose
        // connector is now reported connected.
        let retry_indices: Vec<usize> = {
            let Backend::Udev(udev) = &self.backend else {
                return;
            };
            udev.screens
                .iter()
                .enumerate()
                .filter(|(index, _)| !handled.contains(index))
                .filter_map(|(index, screen)| {
                    let is_connected = udev
                        .scanner
                        .connectors()
                        .get(&screen.connector)
                        .is_some_and(|info| info.state() == connector::State::Connected);
                    needs_recovery_retry(screen.connection, is_connected).then_some(index)
                })
                .collect()
        };
        for index in retry_indices {
            self.reconnect_screen(index);
        }
    }

    /// Marks a known screen disconnected, stops frame pacing and timers, and
    /// releases its DRM surface while keeping its windows and layout intact.
    fn disconnect_screen(&mut self, index: usize) {
        let (id, name, role, timers) = {
            let Backend::Udev(udev) = &mut self.backend else {
                return;
            };
            let Some(screen) = udev.screens.get_mut(index) else {
                return;
            };
            let id = screen.id;
            let name = screen.name.clone();
            let role = self.shell.screen(id).map(|info| info.role);

            if let (Some(feedback), Some(old)) = (&screen.feedback, screen.fed.take())
                && old.alive()
            {
                set_feedback(&old, &feedback.usual);
            }

            // Drop the DrmOutput so KMS clears its CRTC/planes and any pending
            // frame inside DrmCompositor is discarded.
            screen.surface = None;
            screen.connection = Connection::Disconnected {
                recovery_attempts: 0,
            };
            screen.pacing = Pacing::Idle;
            screen.vrr_on = false;
            screen.failures = 0;
            screen.pending_lock_frame = false;
            screen.locked_frame_shown = false;

            let timers = [
                screen.frame_timer.take(),
                screen.callback_timer.take(),
                screen.recovery_timer.take(),
            ];
            (id, name, role, timers)
        };

        for token in timers.into_iter().flatten() {
            self.loop_handle.remove(token);
        }
        // Drop any queued redraw for this screen so it does not keep waking
        // the redraw pass while disconnected.
        let connected = self.connected_screen_ids();
        let _ = self.redraw.take(id, &connected);

        info!(name, ?role, "screen disconnected: pausing output rendering");
        // A lock waiting for this screen to turn black waits no more: it
        // shows nothing.
        self.lock_frame_presented(Some(id));
    }

    /// Re-applies mode setting on a known returning screen using its original
    /// CRTC, mode, and `Output`, then schedules a full redraw.
    fn reconnect_screen(&mut self, index: usize) {
        let (id, name, connector, crtc, mode, role) = {
            let Backend::Udev(udev) = &mut self.backend else {
                return;
            };
            if !udev.active || !udev.outputs_powered {
                return;
            }
            let Some(screen) = udev.screens.get_mut(index) else {
                return;
            };
            if screen.is_connected() {
                return;
            }
            if let Some(token) = screen.recovery_timer.take() {
                self.loop_handle.remove(token);
            }
            let id = screen.id;
            let role = self.shell.screen(id).map(|info| info.role);
            (
                id,
                screen.name.clone(),
                screen.connector,
                screen.crtc,
                screen.mode,
                role,
            )
        };
        let Some(output) = self.output(id).cloned() else {
            warn!(name, ?role, "cannot recover screen: Wayland output missing");
            return;
        };

        let result = {
            let Backend::Udev(udev) = &mut self.backend else {
                return;
            };
            init_surface(
                &mut udev.manager,
                &mut udev.renderer,
                connector,
                crtc,
                mode,
                &output,
            )
        };

        match result {
            Ok((surface, vrr, feedback)) => {
                surface.with_compositor(|compositor| compositor.reset_buffer_ages());
                let vrr_usable = matches!(vrr, Some(VrrSupport::Supported));
                if let Backend::Udev(udev) = &mut self.backend
                    && let Some(screen) = udev.screens.get_mut(index)
                {
                    screen.surface = Some(surface);
                    screen.connection = Connection::Connected;
                    screen.pacing = Pacing::Idle;
                    screen.failures = 0;
                    screen.vrr_on = false;
                    screen.vrr_usable = vrr_usable;
                    screen.boost =
                        Boost::new(udev.game.direct_scanout(), udev.game.vrr() && vrr_usable);
                    screen.feedback = feedback;
                    screen.fed = None;
                    screen.cursor_plane = true;
                    screen.pending_lock_frame = false;
                    screen.locked_frame_shown = false;
                }
                self.redraw.whole(id);
                info!(
                    name,
                    ?role,
                    vrr = ?vrr,
                    "screen reconnected: mode restored"
                );
            }
            Err(error) => {
                let should_retry = if let Backend::Udev(udev) = &mut self.backend {
                    if let Some(screen) = udev.screens.get_mut(index) {
                        let (next, retry) = next_recovery_failure(screen.connection);
                        screen.connection = next;
                        retry
                    } else {
                        false
                    }
                } else {
                    false
                };
                warn!(
                    name,
                    ?role,
                    will_retry = should_retry,
                    "screen reconnected but mode recovery failed: {error:#}"
                );
                if should_retry {
                    let timer = Timer::from_duration(RECOVERY_RETRY_DELAY);
                    match self.loop_handle.insert_source(timer, move |_, _, state| {
                        state.retry_screen_recovery(connector);
                        TimeoutAction::Drop
                    }) {
                        Ok(token) => {
                            if let Backend::Udev(udev) = &mut self.backend
                                && let Some(screen) = udev.screens.get_mut(index)
                            {
                                screen.recovery_timer = Some(token);
                            }
                        }
                        Err(timer_error) => {
                            error!(%timer_error, "cannot arm screen recovery retry timer");
                        }
                    }
                }
            }
        }
    }

    /// Retries mode recovery for a connector whose initial reconnect failed
    /// (for instance while the DisplayPort link or EDID was still settling).
    fn retry_screen_recovery(&mut self, connector: connector::Handle) {
        let index = {
            let Backend::Udev(udev) = &mut self.backend else {
                return;
            };
            let Some(index) = udev
                .screens
                .iter()
                .position(|screen| screen.connector == connector)
            else {
                return;
            };
            udev.screens[index].recovery_timer = None;
            if !udev.active || udev.screens[index].is_connected() {
                return;
            }
            let still_connected = udev
                .manager
                .device()
                .get_connector(connector, false)
                .is_ok_and(|info| info.state() == connector::State::Connected);
            if !still_connected {
                return;
            }
            index
        };
        self.reconnect_screen(index);
    }

    /// The user switched to another virtual terminal, or came back.
    fn session_event(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::PauseSession => {
                info!("session paused");
                self.stop_key_repeat();
                let timers: Vec<RegistrationToken> = {
                    let Backend::Udev(udev) = &mut self.backend else {
                        return;
                    };
                    udev.active = false;
                    udev.libinput.suspend();
                    udev.manager.pause();
                    udev.screens
                        .iter_mut()
                        .flat_map(|screen| {
                            screen.pacing = Pacing::Idle;
                            [
                                screen.frame_timer.take(),
                                screen.callback_timer.take(),
                                screen.recovery_timer.take(),
                            ]
                        })
                        .flatten()
                        .collect()
                };
                for token in timers {
                    self.loop_handle.remove(token);
                }
                // Nothing of the desktop is visible from another terminal.
                self.confirm_pending_lock();
            }
            SessionEvent::ActivateSession => {
                info!("session resumed");
                {
                    let Backend::Udev(udev) = &mut self.backend else {
                        return;
                    };
                    if udev.libinput.resume().is_err() {
                        error!("cannot resume input devices");
                    }
                    if let Err(error) = udev.manager.lock().activate(false) {
                        error!(%error, "cannot take the screens back");
                    }
                    udev.active = true;
                    udev.outputs_powered = true;
                    for screen in &mut udev.screens {
                        screen.pacing = Pacing::Idle;
                        // Asked again with the next frame of a game.
                        screen.vrr_on = false;
                        screen.pending_lock_frame = false;
                        screen.locked_frame_shown = false;
                    }
                }
                // Re-scan connectors to catch monitors disconnected or
                // reconnected while another virtual terminal was shown.
                self.sync_connectors();
                // Coming back counts as activity: the idle timer starts over.
                self.wake_idle();
                // `activate` reset the state of each connected screen
                // (`reset_state`); draw every connected screen whole again.
                for id in self.connected_screen_ids() {
                    self.redraw.whole(id);
                }
            }
        }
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

/// A touchpad can be tapped; a mouse cannot.
fn is_touchpad(device: &smithay::reexports::input::Device) -> bool {
    device.config_tap_finger_count() > 0
}

fn apply_touchpad_to_device(
    device: &mut smithay::reexports::input::Device,
    touchpad: &TouchpadConfig,
) {
    use smithay::reexports::input::{ClickMethod, ScrollMethod};

    let name = device.name().into_owned();
    let check = |what: &str, result: Result<(), smithay::reexports::input::DeviceConfigError>| {
        if let Err(error) = result {
            warn!(name = %name, ?error, "cannot set the touchpad's {what}");
        }
    };
    check("tap", device.config_tap_set_enabled(touchpad.tap()));
    check(
        "tap and drag",
        device.config_tap_set_drag_enabled(touchpad.tap_drag()),
    );
    if device.config_dwt_is_available() {
        check(
            "disable while typing",
            device.config_dwt_set_enabled(touchpad.disable_while_typing()),
        );
    }
    if device.config_scroll_has_natural_scroll() {
        check(
            "natural scroll",
            device.config_scroll_set_natural_scroll_enabled(touchpad.natural_scroll()),
        );
    }
    if device
        .config_scroll_methods()
        .contains(&ScrollMethod::TwoFinger)
    {
        check(
            "two-finger scroll",
            device.config_scroll_set_method(ScrollMethod::TwoFinger),
        );
    }
    let method = match touchpad.click_method() {
        TouchpadClick::Fingers => ClickMethod::Clickfinger,
        TouchpadClick::Areas => ClickMethod::ButtonAreas,
    };
    if device.config_click_methods().contains(&method) {
        check("click method", device.config_click_set_method(method));
    }
    if device.config_accel_is_available() {
        let speed = touchpad.accel_speed.unwrap_or(0.0).clamp(-1.0, 1.0);
        check("speed", device.config_accel_set_speed(speed));
    }
}

fn apply_mouse_to_device(device: &mut smithay::reexports::input::Device, mouse: &MouseConfig) {
    use crate::config::MouseAccelProfile;
    use smithay::reexports::input::AccelProfile;

    if device.config_accel_is_available() {
        let speed = mouse
            .accel_speed
            .unwrap_or_else(|| device.config_accel_default_speed());
        let clamped = speed.clamp(-1.0, 1.0);
        if let Err(err) = device.config_accel_set_speed(clamped) {
            warn!(name = %device.name(), ?err, speed = clamped, "cannot set pointer speed");
        }

        let profile = mouse
            .accel_profile
            .map(|p| match p {
                MouseAccelProfile::Flat => AccelProfile::Flat,
                MouseAccelProfile::Adaptive => AccelProfile::Adaptive,
            })
            .or_else(|| device.config_accel_default_profile());
        if let Some(profile) = profile
            && device.config_accel_profiles().contains(&profile)
            && let Err(err) = device.config_accel_set_profile(profile)
        {
            warn!(
                name = %device.name(),
                ?err,
                ?profile,
                "cannot set pointer acceleration profile"
            );
        }
    }

    if device.config_scroll_has_natural_scroll() {
        let natural = mouse
            .natural_scroll
            .unwrap_or_else(|| device.config_scroll_default_natural_scroll_enabled());
        if let Err(err) = device.config_scroll_set_natural_scroll_enabled(natural) {
            warn!(name = %device.name(), ?err, natural, "cannot set natural scroll");
        }
    }

    if device.config_left_handed_is_available() {
        let left_handed = mouse
            .left_handed
            .unwrap_or_else(|| device.config_left_handed_default());
        if let Err(err) = device.config_left_handed_set(left_handed) {
            warn!(name = %device.name(), ?err, left_handed, "cannot set left handed mode");
        }
    }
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
