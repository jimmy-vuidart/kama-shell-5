//! The compositor state and its Wayland globals.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Instant;

use coquille_model::{OutputId, OutputRole, Point as ModelPoint, Rect, Scale, WindowId};
use smithay::backend::egl::EGLDevice;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::renderer::{ImportDma, ImportMemWl};
use smithay::desktop::{LayerSurface, PopupManager};
use smithay::input::keyboard::XkbConfig;
use smithay::input::pointer::{CursorImageAttributes, CursorImageStatus};
use smithay::input::{Seat, SeatState};
use smithay::output::Output;
use smithay::reexports::calloop::{LoopHandle, LoopSignal, RegistrationToken};
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::reexports::wayland_server::backend::{
    ClientData, ClientId, DisconnectReason, GlobalId,
};
use smithay::utils::{IsAlive, Logical, Point};
use smithay::wayland::compositor::{CompositorClientState, CompositorState, with_states};
use smithay::wayland::cursor_shape::CursorShapeManagerState;
use smithay::wayland::dmabuf::{DmabufFeedbackBuilder, DmabufGlobal, DmabufState};
use smithay::wayland::fractional_scale::FractionalScaleManagerState;
use smithay::wayland::idle_inhibit::IdleInhibitManagerState;
use smithay::wayland::idle_notify::IdleNotifierState;
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::pointer_constraints::PointerConstraintsState;
use smithay::wayland::relative_pointer::RelativePointerManagerState;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::selection::ext_data_control::DataControlState as ExtDataControlState;
use smithay::wayland::selection::wlr_data_control::DataControlState as WlrDataControlState;
use smithay::wayland::session_lock::SessionLockManagerState;
use smithay::wayland::shell::wlr_layer::WlrLayerShellState;
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shell::xdg::decoration::XdgDecorationState;
use smithay::wayland::shm::ShmState;
use smithay::wayland::viewporter::ViewporterState;
use smithay::wayland::xdg_activation::XdgActivationState;
use smithay::wayland::xwayland_shell::XWaylandShellState;
use smithay::xwayland::X11Wm;
use tracing::{debug, info, warn};

use crate::animation::Pace;
use crate::app_theme::AppTheme;
use crate::backend::Backend;
use crate::config::{GlassConfig, IdleConfig, WallpaperConfig};
use crate::cursor::CursorImages;
use crate::decoration::layout::TitlebarButton;
use crate::decoration::naming::Applications;
use crate::decoration::paint::Painter;
use crate::game::ModTap;
use crate::idle::IdleController;
use crate::input::{Gesture, ScreenshotMode};
use crate::ipc::Ipc;
use crate::keyboard_layout::KeyboardLayout;
use crate::lock::SessionLock;
use crate::render::glass::GlassCache;
use crate::render::scene::Cursor;
use crate::shell::{ScreenInfo, Shell};
use crate::shortcuts::ModKey;
use crate::switcher::Switcher;
use crate::theme::{Rgba, Theme, ThemeKind};
use crate::wallpaper::{ScreenWallpaper, WallpaperManager};

pub struct Options {
    pub theme: ThemeKind,
    /// The accent the user chose, when it is not the one of the theme.
    /// The font of the title bars and the switcher.
    pub font: coquille_theme::UiFont,
    pub accent: Option<Rgba>,
    pub keyboard: KeyboardLayout,
    /// The layout comes from the command line: the configuration file does
    /// not change it.
    pub keyboard_pinned: bool,
    /// Num Lock is on from the start.
    pub numlock: bool,
    /// The scale comes from the command line: the configuration file does
    /// not change it.
    pub scale_pinned: bool,
    /// The configuration file, when it is not the usual one.
    pub config_path: Option<PathBuf>,
    pub mod_key: ModKey,
    /// Command of the terminal opened by the shortcut.
    pub terminal: String,
    /// Optional command of the screen locker (`Mod+L` / dock lock button).
    pub lock_command: Option<String>,
    /// Screen idle and DPMS power management settings.
    pub idle: IdleConfig,
    pub glass: GlassConfig,
    pub wallpaper: WallpaperConfig,
    /// Whether animations run, and how fast.
    pub pace: Pace,
    /// The login screen (`--greeter`): no shortcut that starts a program,
    /// no program started once the login screen is.
    pub greeter: bool,
    /// The session leaves its appearance to the login screen of coquille
    /// (`coquille_config::login`).
    pub shares_appearance: bool,
}

/// A screen as clients see it.
pub struct ScreenOutput {
    pub id: OutputId,
    pub output: Output,
    pub global: GlobalId,
}

impl ScreenOutput {
    pub fn new(id: OutputId, output: Output, dh: &DisplayHandle) -> Self {
        let global = output.create_global::<State>(dh);
        Self { id, output, global }
    }
}

/// The state of the Wayland protocols the compositor serves: what Smithay
/// handlers ask for, and the globals kept alive for as long as they exist.
pub struct Protocols {
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub layer_shell_state: WlrLayerShellState,
    pub shm_state: ShmState,
    pub seat_state: SeatState<State>,
    pub data_device_state: DataDeviceState,
    pub wlr_data_control_state: WlrDataControlState,
    pub ext_data_control_state: ExtDataControlState,
    pub dmabuf_state: DmabufState,
    pub xwayland_shell_state: XWaylandShellState,
    pub xdg_activation_state: XdgActivationState,
    pub idle_notifier_state: IdleNotifierState<State>,
    pub session_lock_state: SessionLockManagerState,
    // Kept alive for as long as their globals must exist.
    _dmabuf_global: DmabufGlobal,
    _output_manager_state: OutputManagerState,
    _decoration_state: XdgDecorationState,
    _cursor_shape_state: CursorShapeManagerState,
    _pointer_constraints_state: PointerConstraintsState,
    _relative_pointer_state: RelativePointerManagerState,
    _viewporter_state: ViewporterState,
    _fractional_scale_state: FractionalScaleManagerState,
    _idle_inhibit_state: IdleInhibitManagerState,
}

/// What the drawing of the shell chrome keeps from one frame to the next:
/// glass, shadows and shapes per view, and the motion of the panels.
pub struct RenderCaches {
    pub panel_glass: crate::render::scene::PanelGlass,
    pub bar_glass: crate::render::per_view::PerView<GlassCache>,
    pub drop_glass: HashMap<coquille_model::Rect, GlassCache>,
    pub bar_shadow: crate::render::per_view::PerView<crate::render::ShadowCache>,
    /// The highlight of the chosen tile of the window switcher.
    pub switcher_shapes: [crate::render::per_view::PerView<crate::render::scene::ShapeCache>; 2],
    pub overlay_shapes: crate::render::scene::OverlayShapes,
    /// How the panels of the shell come in, and those gone fading out.
    pub panel_motions: crate::render::scene::PanelMotions,
    pub panel_ghosts: Vec<crate::render::scene::PanelGhost>,
}

/// The keyboard as the compositor itself reads it: shortcuts swallowed or
/// repeated, the tap of the shell modifier, the layout chord.
pub struct Keys {
    /// Keys whose press triggered a shortcut: their release is swallowed too.
    pub suppressed_keys: Vec<u32>,
    /// A held key whose shortcut repeats (volume, brightness): its code and
    /// the timer that repeats it. Clients repeat keys themselves; shortcuts
    /// the compositor keeps need their own repeat.
    pub key_repeat: Option<(u32, RegistrationToken)>,
    /// Tells the shell modifier tapped alone from its use in a shortcut.
    pub mod_tap: ModTap,
    /// Alt + Shift, held then let go: QWERTY on or off.
    pub layout_chord: crate::keyboard_layout::LayoutChord,
}

pub struct State {
    pub start_time: Instant,
    pub display_handle: DisplayHandle,
    pub loop_signal: LoopSignal,
    pub loop_handle: LoopHandle<'static, State>,
    pub socket_name: OsString,

    pub protocols: Protocols,

    pub popups: PopupManager,
    /// Active session lock state (`ext-session-lock-v1`).
    pub lock: SessionLock,
    pub power: crate::power::Power,
    /// The X11 window manager, once XWayland runs. Never taken out again:
    /// X11 events rely on it.
    pub xwm: Option<X11Wm>,
    /// The number of the X server, for the `DISPLAY` of the programs started
    /// from here.
    pub xdisplay: Option<u32>,
    /// The scale X11 applications draw at, chosen when XWayland starts.
    pub x11_scale: Scale,

    pub idle: IdleController,
    pub seat: Seat<State>,
    pub cursor_status: CursorImageStatus,
    pub cursor_images: CursorImages,
    /// Visual indicator following the pointer during an inter-app drag-and-drop.
    pub dnd_visual: Option<crate::dnd::DragVisual>,
    pub keys: Keys,
    pub mod_key: ModKey,
    /// The window the user freed the pointer from with a tap of the shell
    /// modifier: it may not hold the pointer again before the next click.
    pub pointer_freed: Option<WindowId>,
    /// Why the pointer constraint under the pointer was last left inactive,
    /// logged once per change so it does not repeat at every motion.
    pub constraint_refusal: Option<&'static str>,
    /// Nested: where the host said its pointer was last, to tell clients
    /// how far it went.
    pub last_absolute: Option<Point<f64, Logical>>,
    pub terminal: String,
    pub lock_command: Option<String>,
    /// The layout of the keyboard in use, and whether the configuration
    /// file may change it.
    pub keyboard: KeyboardLayout,
    /// The layout the configuration (or the command line) asks for; the
    /// one in use differs while QWERTY is forced.
    pub keyboard_base: KeyboardLayout,
    /// QWERTY is forced from the side bar, for games, until switched back.
    /// Never written anywhere: a restart gives the usual layout back.
    pub qwerty: bool,
    pub keyboard_pinned: bool,
    pub scale_pinned: bool,
    /// The configuration file, when it is not the usual one.
    pub config_path: Option<PathBuf>,
    /// The login screen: see [`Options::greeter`].
    pub greeter: bool,
    /// Once the login screen is started, nothing more is.
    pub spawn_closed: bool,
    /// Shell commands whose status no other component needs.
    children: Vec<Child>,
    pub shares_appearance: bool,

    pub outputs: Vec<ScreenOutput>,
    pub backend: Backend,
    pub shell: Shell,
    /// The applications installed, for the names and icons of title bars.
    pub applications: Applications,
    pub theme: Theme,
    /// The accent the user chose, kept across changes of theme.
    pub accent: Option<Rgba>,
    pub painter: Painter,
    /// The socket of the shell, once it is open.
    pub ipc: Option<Ipc>,
    /// Gives the applications the light or dark of the chrome, when they
    /// are to be told.
    pub app_theme: Option<AppTheme>,
    /// The title bar button under the pointer.
    pub hover: Option<(WindowId, TitlebarButton)>,
    /// The window switcher, while Alt is held after Tab.
    pub switcher: Option<Switcher>,
    /// The panel the user clicked to type in: it has the keyboard until a
    /// click elsewhere.
    pub panel_focus: Option<LayerSurface>,
    /// What the left mouse button is doing since it went down.
    pub gesture: Option<Gesture>,
    pub screencast: crate::screencast::ScreenCast,
    /// An interactive screenshot selection in progress.
    pub screenshot_mode: Option<ScreenshotMode>,
    /// Pre-captured screen freeze for interactive region screenshot.
    pub screenshot_freeze: Option<crate::screenshot::ScreenshotFreeze>,
    /// The left button went down for the shell: its release is not for a
    /// client either.
    pub swallowed_press: bool,

    /// The client surface under the pointer, with its corner, as of the
    /// last move: a locked pointer does not look for it again.
    pub pointer_on: Option<(
        smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        Point<f64, Logical>,
    )>,
    /// The screens due a frame, and those to draw whole.
    pub redraw: crate::redraw::Pending,
    /// Sizes asked of clients while the pointer drags, sent once a frame.
    pub configures: crate::shell::ConfigurePacing,
    pub glass: GlassConfig,
    pub caches: RenderCaches,
    /// The liquid glass the panels of the shell asked for, by namespace and
    /// screen.
    pub liquid: HashMap<(String, OutputRole), Vec<coquille_ipc::GlassShape>>,
    /// Whether animations run, and how fast.
    pub pace: Pace,
    /// The startup splash, while it lasts (`splash.rs`).
    pub splash: Option<crate::splash::Splash>,
    pub splash_art: Option<crate::render::splash::SplashArt>,
    /// The drop zones have been shown since then: they fade in.
    pub overlay_since: Option<Instant>,
    pub wallpaper_config: WallpaperConfig,
    pub wallpaper_manager: WallpaperManager,
    pub wallpapers: Vec<ScreenWallpaper>,
}

impl State {
    pub fn new(
        display_handle: DisplayHandle,
        loop_signal: LoopSignal,
        loop_handle: LoopHandle<'static, State>,
        socket_name: OsString,
        mut backend: Backend,
        screens: Vec<(ScreenInfo, Output)>,
        options: Options,
    ) -> anyhow::Result<Self> {
        let dh = &display_handle;
        let renderer = backend.renderer();

        let compositor_state = CompositorState::new::<Self>(dh);
        let xdg_shell_state = XdgShellState::new::<Self>(dh);
        // Panels of the shell: the side bars and the launchers of the dock.
        let layer_shell_state = WlrLayerShellState::new::<Self>(dh);
        let decoration_state = XdgDecorationState::new::<Self>(dh);
        let shm_state = ShmState::new::<Self>(dh, renderer.shm_formats());
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(dh);
        let data_device_state = DataDeviceState::new::<Self>(dh);
        let allow_session_globals = !options.greeter;
        let wlr_data_control_state =
            WlrDataControlState::new::<Self, _>(dh, None, move |_| allow_session_globals);
        let ext_data_control_state =
            ExtDataControlState::new::<Self, _>(dh, None, move |_| allow_session_globals);
        let cursor_shape_state = CursorShapeManagerState::new::<Self>(dh);
        // Only XWayland may use it, to pair X11 windows with their surfaces.
        let xwayland_shell_state = XWaylandShellState::new::<Self>(dh);
        // Games: hold the pointer in place, and read how far the mouse went.
        let pointer_constraints_state = PointerConstraintsState::new::<Self>(dh);
        let relative_pointer_state = RelativePointerManagerState::new::<Self>(dh);
        // Lets a client stretch a small buffer over its surface: how
        // XWayland shows a game that asked for a lower resolution.
        let viewporter_state = ViewporterState::new::<Self>(dh);
        // Clients learn the scale of their screen, fractions included, and
        // draw sharp at 125 % as at 200 % (see `scale.rs`).
        let fractional_scale_state = FractionalScaleManagerState::new::<Self>(dh);
        // An application asks to come forward: its tray icon, a second
        // launch, a notification.
        let xdg_activation_state = XdgActivationState::new::<Self>(dh);
        // Idle notifications (`ext-idle-notify-v1`) and inhibition
        // (`zwp_idle_inhibit_manager_v1`) for video players and screen lockers.
        let idle_notifier_state = IdleNotifierState::new(dh, loop_handle.clone());
        let idle_inhibit_state = IdleInhibitManagerState::new::<Self>(dh);
        let session_lock_state =
            SessionLockManagerState::new::<Self, _>(dh, move |_| allow_session_globals);
        let (dmabuf_state, dmabuf_global) = init_dmabuf(dh, renderer);

        let mut seat_state = SeatState::new();
        let mut seat: Seat<Self> = seat_state.new_wl_seat(dh, "seat0");
        let keyboard = &options.keyboard;
        info!(
            layout = keyboard.layout,
            variant = keyboard.variant,
            "keyboard layout"
        );
        seat.add_keyboard(
            XkbConfig {
                layout: &keyboard.layout,
                variant: &keyboard.variant,
                options: keyboard.options.clone(),
                ..XkbConfig::default()
            },
            200,
            25,
        )?;
        if options.numlock
            && let Some(keyboard) = seat.get_keyboard()
        {
            let mut locks = keyboard.modifier_state();
            locks.num_lock = true;
            keyboard.set_modifier_state(locks);
        }
        seat.add_pointer();

        let mut outputs = Vec::new();
        let mut infos = Vec::new();
        for (info, output) in screens {
            info!(
                name = output.name(),
                role = ?info.role,
                rect = ?info.rect,
                "screen"
            );
            outputs.push(ScreenOutput::new(info.id, output, dh));
            infos.push(info);
        }

        let mut state = Self {
            start_time: Instant::now(),
            display_handle,
            loop_signal,
            loop_handle,
            socket_name,
            protocols: Protocols {
                compositor_state,
                xdg_shell_state,
                layer_shell_state,
                shm_state,
                seat_state,
                data_device_state,
                wlr_data_control_state,
                ext_data_control_state,
                dmabuf_state,
                xwayland_shell_state,
                xdg_activation_state,
                idle_notifier_state,
                session_lock_state,
                _dmabuf_global: dmabuf_global,
                _output_manager_state: output_manager_state,
                _decoration_state: decoration_state,
                _cursor_shape_state: cursor_shape_state,
                _pointer_constraints_state: pointer_constraints_state,
                _relative_pointer_state: relative_pointer_state,
                _viewporter_state: viewporter_state,
                _fractional_scale_state: fractional_scale_state,
                _idle_inhibit_state: idle_inhibit_state,
            },
            popups: PopupManager::default(),
            lock: SessionLock::default(),
            power: crate::power::Power::default(),
            xwm: None,
            xdisplay: None,
            x11_scale: Scale::ONE,
            idle: IdleController::new(options.idle),
            seat,
            cursor_status: CursorImageStatus::default_named(),
            cursor_images: CursorImages::load(),
            dnd_visual: None,
            keys: Keys {
                suppressed_keys: Vec::new(),
                key_repeat: None,
                mod_tap: ModTap::default(),
                layout_chord: Default::default(),
            },
            mod_key: options.mod_key,
            pointer_freed: None,
            constraint_refusal: None,
            last_absolute: None,
            terminal: options.terminal,
            lock_command: options.lock_command,
            keyboard_base: options.keyboard.clone(),
            keyboard: options.keyboard,
            qwerty: false,
            keyboard_pinned: options.keyboard_pinned,
            scale_pinned: options.scale_pinned,
            config_path: options.config_path,
            greeter: options.greeter,
            spawn_closed: false,
            children: Vec::new(),
            shares_appearance: options.shares_appearance,
            outputs,
            backend,
            shell: Shell::new(infos),
            theme: match options.accent {
                Some(accent) => Theme::new(options.theme).with_accent(accent),
                None => Theme::new(options.theme),
            },
            accent: options.accent,
            applications: crate::startup::timed("applications listed", Applications::load),
            painter: crate::startup::timed("fonts loaded", || {
                let mut painter = Painter::new();
                painter.set_font(options.font);
                painter
            }),
            ipc: None,
            app_theme: None,
            hover: None,
            switcher: None,
            panel_focus: None,
            gesture: None,
            screencast: Default::default(),
            screenshot_mode: None,
            screenshot_freeze: None,
            swallowed_press: false,
            pointer_on: None,
            redraw: crate::redraw::Pending::everything(),
            configures: crate::shell::ConfigurePacing::default(),
            glass: options.glass,
            caches: RenderCaches {
                panel_glass: HashMap::new(),
                bar_glass: Default::default(),
                drop_glass: HashMap::new(),
                bar_shadow: Default::default(),
                switcher_shapes: Default::default(),
                overlay_shapes: HashMap::new(),
                panel_motions: HashMap::new(),
                panel_ghosts: Vec::new(),
            },
            liquid: HashMap::new(),
            pace: options.pace,
            splash: None,
            splash_art: None,
            overlay_since: None,
            wallpaper_config: options.wallpaper,
            wallpaper_manager: WallpaperManager::new(),
            wallpapers: Vec::new(),
        };
        let (wp_tx, wp_rx) = smithay::reexports::calloop::channel::channel();
        if let Err(error) = state.loop_handle.insert_source(wp_rx, |event, _, state| {
            if let smithay::reexports::calloop::channel::Event::Msg(batch) = event {
                let rects: Vec<(OutputId, Rect)> =
                    state.shell.screens.iter().map(|s| (s.id, s.rect)).collect();
                if let Some(wallpapers) = state.wallpaper_manager.apply_batch(batch, &rects) {
                    state.wallpapers = wallpapers;
                    state.redraw_whole();
                    state.queue_redraw();
                }
            }
        }) {
            tracing::warn!(%error, "cannot register wallpaper channel; decoding stays synchronous");
        } else {
            state.wallpaper_manager.set_sender(wp_tx);
        }
        crate::startup::timed("wallpapers loaded", || state.refresh_wallpapers());
        state.arm_idle_timer();
        Ok(state)
    }

    fn wallpaper_screens(&self) -> Vec<(OutputId, OutputRole, Rect, Scale)> {
        self.outputs
            .iter()
            .filter_map(|screen| {
                let info = self.shell.screen(screen.id)?;
                Some((screen.id, info.role, info.rect, info.scale))
            })
            .collect()
    }

    /// Re-evaluates wallpapers synchronously (startup).
    pub fn refresh_wallpapers(&mut self) {
        let screens = self.wallpaper_screens();
        self.wallpapers = self.wallpaper_manager.update(
            &screens,
            &self.wallpaper_config,
            self.theme.kind,
            self.theme.backdrop,
        );
    }

    /// Re-evaluates wallpapers on a worker thread (live theme/config/scale changes).
    pub fn refresh_wallpapers_async(&mut self) {
        let screens = self.wallpaper_screens();
        self.wallpapers = self.wallpaper_manager.update_async(
            &screens,
            &self.wallpaper_config,
            self.theme.kind,
            self.theme.backdrop,
            &self.wallpapers,
        );
    }

    /// Active screen wallpapers (omitted on screens anchored by a game).
    pub fn active_wallpapers(
        &self,
    ) -> Vec<(
        smithay::backend::renderer::element::memory::MemoryRenderBuffer,
        Rect,
    )> {
        self.wallpapers
            .iter()
            .filter(|wp| !self.is_anchored(wp.output_id))
            .map(|wp| (wp.buffer.clone(), wp.rect))
            .collect()
    }

    /// Frozen screen buffers when interactive region screenshot is active.
    pub fn active_freeze(
        &self,
    ) -> Vec<(
        smithay::backend::renderer::element::memory::MemoryRenderBuffer,
        Rect,
    )> {
        self.screenshot_freeze
            .as_ref()
            .map(|freeze| freeze.buffers())
            .unwrap_or_default()
    }

    /// Starts interactive region screenshot mode by pre-freezing the screens.
    pub fn start_region_screenshot(&mut self) {
        if self.is_locked() || self.screenshot_mode.is_some() {
            return;
        }
        self.stop_key_repeat();
        self.cancel_gesture_silent();
        self.switcher = None;
        self.dnd_visual = None;
        let serial = smithay::utils::SERIAL_COUNTER.next_serial();
        if let Some(pointer) = self.seat.get_pointer()
            && pointer.is_grabbed()
        {
            pointer.unset_grab(self, serial, smithay::backend::input::InputTime::now());
        }
        if let Some(keyboard) = self.seat.get_keyboard()
            && keyboard.is_grabbed()
        {
            keyboard.unset_grab(self);
        }
        let freeze = crate::screenshot::freeze_screens(self);
        self.screenshot_freeze = Some(freeze);
        self.screenshot_mode = Some(ScreenshotMode::SelectingRegion);
        self.redraw.whole_all();
        self.set_cursor(CursorImageStatus::Named(
            smithay::input::pointer::CursorIcon::Crosshair,
        ));
        self.queue_redraw();
    }

    pub fn output(&self, id: OutputId) -> Option<&Output> {
        self.outputs
            .iter()
            .find(|screen| screen.id == id)
            .map(|screen| &screen.output)
    }

    /// Asks for a frame on every screen.
    pub fn queue_redraw(&mut self) {
        self.redraw.all();
    }

    /// Asks for a frame on one screen only.
    pub fn queue_redraw_on(&mut self, id: OutputId) {
        self.redraw.screen(id);
    }

    /// Asks for a frame on the screens `rect` (global space) touches, or on
    /// every screen when it touches none.
    pub fn queue_redraw_in(&mut self, rect: Rect) {
        let mut touched = false;
        for screen in &self.shell.screens {
            if screen.rect.intersects(rect) {
                self.redraw.screen(screen.id);
                touched = true;
            }
        }
        if !touched {
            self.redraw.all();
        }
    }

    /// Every screen is drawn whole at its next frame: after what damage
    /// tracking cannot see (a new theme, a screen woken from sleep).
    pub fn redraw_whole(&mut self) {
        self.redraw.whole_all();
    }

    pub fn pointer_location(&self) -> Point<f64, Logical> {
        self.seat
            .get_pointer()
            .map(|pointer| pointer.current_location())
            .unwrap_or_default()
    }

    /// The screen the pointer is on.
    pub fn pointer_screen(&self) -> Option<ScreenInfo> {
        let location = self.pointer_location();
        let point = ModelPoint::new(location.x.floor() as i32, location.y.floor() as i32);
        self.shell.screen_at(point).copied()
    }

    /// A client (or the shell) changed the pointer image.
    pub fn set_cursor(&mut self, image: CursorImageStatus) {
        if self.cursor_status == image {
            return;
        }
        self.backend.show_host_cursor(&image);
        self.cursor_status = image;
        self.queue_redraw();
    }

    /// What to draw at the pointer, on a screen of `scale`. Nested, named
    /// cursors are left to the host; on real hardware (`draw_named`) the
    /// compositor draws them.
    pub fn cursor(&mut self, draw_named: bool, scale: Scale) -> Option<Cursor> {
        let location = self.pointer_location().to_i32_round();
        match &self.cursor_status {
            CursorImageStatus::Hidden => None,
            CursorImageStatus::Surface(surface) if surface.alive() => {
                let hotspot = with_states(surface, |states| {
                    states
                        .data_map
                        .get::<std::sync::Mutex<CursorImageAttributes>>()
                        .and_then(|attributes| attributes.lock().ok().map(|a| a.hotspot))
                        .unwrap_or_default()
                });
                Some(Cursor::Surface {
                    surface: surface.clone(),
                    location: location - hotspot,
                })
            }
            // A cursor surface that died: back to the default arrow.
            CursorImageStatus::Surface(_) => {
                self.set_cursor(CursorImageStatus::default_named());
                self.cursor(draw_named, scale)
            }
            CursorImageStatus::Named(icon) if draw_named => {
                // As many pixels as the screen shows it with, at the size
                // of the theme in logical pixels.
                let sprite = self.cursor_images.get(*icon, scale);
                let s = scale.get();
                let (w, h) = sprite.pixels;
                let (x, y) = sprite.hotspot;
                let hotspot = Point::<f64, Logical>::from((f64::from(x) / s, f64::from(y) / s));
                let logical = |pixels: i32| (f64::from(pixels) / s).round() as i32;
                Some(Cursor::Image {
                    buffer: sprite.buffer.clone(),
                    location: self.pointer_location() - hotspot,
                    pixels: (w, h).into(),
                    size: (logical(w), logical(h)).into(),
                })
            }
            CursorImageStatus::Named(_) => None,
        }
    }

    /// Runs a shell command as a client of this compositor.
    pub fn spawn(&mut self, command: &str) {
        if let Some(child) = self.spawn_child(command) {
            self.children.push(child);
        }
    }

    /// Called by the event-loop timer, independently of frames. The greeter's
    /// first child and Smithay's XWayland server have their own waiters.
    pub fn reap_children(&mut self) {
        self.children.retain_mut(|child| match child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                debug!(pid = child.id(), %status, "reaped shell command");
                false
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => true,
            Err(error) => {
                warn!(pid = child.id(), %error, "cannot wait for shell command");
                false
            }
        });
    }

    /// Runs a shell command as a client of this compositor, and gives its
    /// process.
    pub fn spawn_child(&self, command: &str) -> Option<Child> {
        if self.spawn_closed {
            warn!(command, "the login screen starts nothing");
            return None;
        }
        let mut child = Command::new("sh");
        child.arg("-c").arg(command);
        self.configure_client_command(&mut child);
        match child.spawn() {
            Ok(child) => {
                info!(command, pid = child.id(), "spawned");
                Some(child)
            }
            Err(error) => {
                warn!(command, %error, "cannot spawn");
                None
            }
        }
    }

    pub(crate) fn configure_client_command(&self, child: &mut Command) {
        child.env("WAYLAND_DISPLAY", &self.socket_name);
        if let Some(ipc) = &self.ipc {
            child.env(coquille_ipc::SOCKET_ENV, &ipc.path);
        }
        if let Some(theme) = crate::app_theme::qt_platform_theme() {
            child.env(crate::app_theme::QT_PLATFORM_THEME_VAR, theme);
        }
        if let Some(scale) = crate::xwayland::steam_scale(self.x11_scale) {
            child.env(crate::xwayland::STEAM_SCALE_VAR, scale);
        }
        match self.xdisplay {
            Some(number) => child.env("DISPLAY", crate::xwayland::display_name(number)),
            // Never the X server of another session.
            None => child.env_remove("DISPLAY"),
        };
    }

    /// Leaves the appearance of the session to the login screen of coquille,
    /// when it is installed (`coquille_config::login`).
    pub fn share_appearance(&self) {
        if !self.shares_appearance {
            return;
        }
        let Some(path) = self
            .config_path
            .clone()
            .or_else(crate::config::default_path)
        else {
            return;
        };
        let Some(user) = std::env::var_os("USER").and_then(|u| u.into_string().ok()) else {
            return;
        };
        if !coquille_config::login::is_valid_user(&user) {
            warn!(user, "ignoring invalid USER when sharing appearance");
            return;
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                warn!(%error, path = %path.display(), "cannot read configuration to share appearance");
                return;
            }
        };
        let root = std::path::Path::new(coquille_config::login::LOGIN_DIR);
        match coquille_config::login::write_appearance(root, &user, &text) {
            Ok(true) => info!("appearance left to the login screen"),
            Ok(false) => {}
            Err(error) => warn!(%error, "cannot leave the appearance to the login screen"),
        }
    }
}

/// Lets clients hand over GPU buffers, which every OpenGL or Vulkan client
/// needs.
fn init_dmabuf(dh: &DisplayHandle, renderer: &mut GlesRenderer) -> (DmabufState, DmabufGlobal) {
    let formats = renderer.dmabuf_formats();
    let render_node = EGLDevice::device_for_display(renderer.egl_context().display())
        .and_then(|device| device.try_get_render_node());

    let mut state = DmabufState::new();
    let feedback = match render_node {
        Ok(Some(node)) => DmabufFeedbackBuilder::new(node.dev_id(), formats.clone())
            .build()
            .ok(),
        Ok(None) => None,
        Err(error) => {
            warn!(%error, "cannot find the render node");
            None
        }
    };
    let global = match feedback {
        Some(feedback) => state.create_global_with_default_feedback::<State>(dh, &feedback),
        None => state.create_global::<State>(dh, formats),
    };
    (state, global)
}

/// Data attached to each client connection.
#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}
