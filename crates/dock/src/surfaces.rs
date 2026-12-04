//! Platform surface facade for the dock: layer-shell on Linux, iced multi-window
//! with Win32 AppBar and DWM Acrylic on Windows.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use iced::{Task, window};

use crate::app::Message;
use crate::model::Side;
use crate::model::notify::ToastAnchor;

/// Which display output a surface targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputTarget {
    Active,
    OutputName(String),
}

/// Role and layout intent of a dock surface.
#[derive(Debug, Clone, Copy)]
pub enum SurfaceRole {
    SideBar {
        side: Side,
        width: u32,
        exclusive: i32,
    },
    Home,
    Launcher,
    Controls,
    Osd {
        width: u32,
        height: u32,
        margin_bottom: i32,
    },
    Toasts {
        anchor: ToastAnchor,
        width: u32,
        height: u32,
    },
}

/// Specification for opening a shell surface.
#[derive(Debug, Clone)]
pub struct SurfaceSpec {
    pub role: SurfaceRole,
    pub output: OutputTarget,
    pub namespace: String,
}

/// Specification for opening a contextual popup menu.
#[derive(Debug, Clone)]
pub struct PopupSpec {
    pub parent: window::Id,
    pub size: (u32, u32),
    pub anchor_rect: (i32, i32, i32, i32),
    /// Side of the bar the popup opens from (`None` for launcher app grid popups).
    pub side: Option<Side>,
}

/// Opens a shell surface (layer-shell on Linux, Win32 AppBar / overlay window on Windows).
pub fn open_surface(spec: SurfaceSpec, dark: bool) -> (window::Id, Task<Message>) {
    platform::open_surface(spec, dark)
}

/// Opens a contextual popup menu attached to `spec.parent`.
pub fn open_popup(spec: PopupSpec, dark: bool) -> (window::Id, Task<Message>) {
    platform::open_popup(spec, dark)
}

/// Restricts the input region of a surface to `rect` (Wayland only; no-op on Windows).
pub fn set_input_region(id: window::Id, rect: (i32, i32, i32, i32)) -> Task<Message> {
    platform::set_input_region(id, rect)
}

/// Resizes an existing shell surface.
pub fn resize_surface(id: window::Id, size: (u32, u32)) -> Task<Message> {
    platform::resize_surface(id, size)
}

/// Updates the exclusive zone reserved by a side bar (layer-shell on Linux).
pub fn set_exclusive_zone(id: window::Id, zone_size: i32) -> Task<Message> {
    platform::set_exclusive_zone(id, zone_size)
}

/// Called when a surface closes so platform resources (e.g. Win32 AppBars) are released.
pub fn on_surface_closed(id: window::Id) {
    platform::on_surface_closed(id);
}

/// Releases all remaining platform surface registrations on process exit.
pub fn cleanup_all() {
    platform::cleanup_all();
}

#[cfg(target_os = "linux")]
mod platform {
    use iced::{Task, window};
    use iced_layershell::actions::{ActionCallback, IcedNewPopupSettings};
    use iced_layershell::reexport::{
        Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption, PopupAnchor,
        PopupGravity,
    };

    use super::{OutputTarget, PopupSpec, SurfaceRole, SurfaceSpec};
    use crate::app::Message;
    use crate::model::Side;
    use crate::model::notify::ToastAnchor;

    fn output_option(target: OutputTarget) -> OutputOption {
        match target {
            OutputTarget::Active => OutputOption::Active,
            OutputTarget::OutputName(name) => OutputOption::OutputName(name),
        }
    }

    pub fn open_surface(spec: SurfaceSpec, _dark: bool) -> (window::Id, Task<Message>) {
        let output_option = output_option(spec.output);
        let namespace = Some(spec.namespace);
        let settings = match spec.role {
            SurfaceRole::SideBar {
                side,
                width,
                exclusive,
            } => {
                let anchor = match side {
                    Side::Left => Anchor::Left | Anchor::Top | Anchor::Bottom,
                    Side::Right => Anchor::Right | Anchor::Top | Anchor::Bottom,
                };
                NewLayerShellSettings {
                    size: Some((width, 0)),
                    layer: Layer::Top,
                    anchor,
                    exclusive_zone: Some(exclusive),
                    margin: None,
                    keyboard_interactivity: KeyboardInteractivity::None,
                    output_option,
                    events_transparent: false,
                    namespace,
                }
            }
            SurfaceRole::Home => NewLayerShellSettings {
                size: None,
                layer: Layer::Bottom,
                anchor: Anchor::Left | Anchor::Right | Anchor::Top | Anchor::Bottom,
                exclusive_zone: Some(0),
                margin: None,
                keyboard_interactivity: KeyboardInteractivity::OnDemand,
                output_option,
                events_transparent: false,
                namespace,
            },
            SurfaceRole::Launcher | SurfaceRole::Controls => NewLayerShellSettings {
                size: None,
                layer: Layer::Overlay,
                anchor: Anchor::Left | Anchor::Right | Anchor::Top | Anchor::Bottom,
                exclusive_zone: Some(0),
                margin: None,
                keyboard_interactivity: KeyboardInteractivity::Exclusive,
                output_option,
                events_transparent: false,
                namespace,
            },
            SurfaceRole::Osd {
                width,
                height,
                margin_bottom,
            } => NewLayerShellSettings {
                size: Some((width, height)),
                layer: Layer::Overlay,
                anchor: Anchor::Bottom,
                exclusive_zone: Some(-1),
                margin: Some((0, 0, margin_bottom, 0)),
                keyboard_interactivity: KeyboardInteractivity::None,
                output_option,
                events_transparent: true,
                namespace,
            },
            SurfaceRole::Toasts {
                anchor,
                width,
                height,
            } => {
                let anchor = match anchor {
                    ToastAnchor::BottomLeft => Anchor::Left | Anchor::Bottom,
                    ToastAnchor::BottomRight => Anchor::Right | Anchor::Bottom,
                };
                NewLayerShellSettings {
                    size: Some((width, height)),
                    layer: Layer::Overlay,
                    anchor,
                    exclusive_zone: Some(0),
                    margin: None,
                    keyboard_interactivity: KeyboardInteractivity::None,
                    output_option,
                    events_transparent: false,
                    namespace,
                }
            }
        };
        Message::layershell_open(settings)
    }

    pub fn open_popup(spec: PopupSpec, _dark: bool) -> (window::Id, Task<Message>) {
        let (corner, grows) = match spec.side {
            Some(Side::Left) => (PopupAnchor::TopRight, PopupGravity::BottomRight),
            Some(Side::Right) => (PopupAnchor::TopLeft, PopupGravity::BottomLeft),
            None => (PopupAnchor::TopLeft, PopupGravity::BottomRight),
        };
        let settings = IcedNewPopupSettings::new(spec.parent, spec.size, spec.anchor_rect)
            .anchor(corner)
            .gravity(grows);
        Message::popup_open(settings)
    }

    pub fn set_input_region(id: window::Id, rect: (i32, i32, i32, i32)) -> Task<Message> {
        let (x, y, width, height) = rect;
        Task::done(Message::SetInputRegion {
            id,
            callback: ActionCallback::new(move |region| region.add(x, y, width, height)),
        })
    }

    pub fn resize_surface(id: window::Id, size: (u32, u32)) -> Task<Message> {
        Task::done(Message::SizeChange { id, size })
    }

    pub fn set_exclusive_zone(id: window::Id, zone_size: i32) -> Task<Message> {
        Task::done(Message::ExclusiveZoneChange { id, zone_size })
    }

    pub fn on_surface_closed(_id: window::Id) {}

    pub fn cleanup_all() {}
}

#[cfg(windows)]
mod platform {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::{LazyLock, Mutex};

    use iced::{Point, Size, Task, window};
    use raw_window_handle::RawWindowHandle;
    use tracing::{debug, info, warn};
    use windows::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{
        DWM_SYSTEMBACKDROP_TYPE, DWMNCRP_DISABLED, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW,
        DWMWA_NCRENDERING_POLICY, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TRANSITIONS_FORCEDISABLED,
        DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
    };
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
    };
    use windows::Win32::System::Console::SetConsoleCtrlHandler;
    use windows::Win32::UI::Controls::MARGINS;
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::Shell::{
        ABE_LEFT, ABE_RIGHT, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
        SHAppBarMessage,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetWindowLongW, HWND_BOTTOM, HWND_TOPMOST, SW_SHOW,
        SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SetWindowLongW, SetWindowPos, ShowWindow, WM_APP, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_SYSMENU, WS_VISIBLE,
    };
    use windows::core::BOOL;

    use super::{OutputTarget, PopupSpec, SurfaceRole, SurfaceSpec};
    use crate::app::Message;
    use crate::model::Side;
    use crate::model::notify::ToastAnchor;

    const WM_DOCK_APPBAR: u32 = WM_APP + 10;

    static APPBARS: LazyLock<Mutex<HashMap<window::Id, isize>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));

    #[derive(Debug, Clone)]
    struct MonitorInfo {
        name: String,
        primary: bool,
        monitor_rect: RECT,
        work_rect: RECT,
        scale: f64,
    }

    fn resolve_monitor(target: &OutputTarget) -> MonitorInfo {
        let monitors = enumerate_monitors();
        let found = match target {
            OutputTarget::OutputName(name) => monitors
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(name))
                .cloned(),
            OutputTarget::Active => None,
        };
        found
            .or_else(|| monitors.iter().find(|m| m.primary).cloned())
            .or_else(|| monitors.into_iter().next())
            .unwrap_or(MonitorInfo {
                name: String::new(),
                primary: true,
                monitor_rect: RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1080,
                },
                work_rect: RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1032,
                },
                scale: 1.0,
            })
    }

    pub fn open_surface(spec: SurfaceSpec, dark: bool) -> (window::Id, Task<Message>) {
        let mon = resolve_monitor(&spec.output);
        let s = mon.scale as f32;
        let work_x = mon.work_rect.left as f32 / s;
        let work_y = mon.work_rect.top as f32 / s;
        let work_w = ((mon.work_rect.right - mon.work_rect.left) as f32 / s).max(100.0);
        let work_h = ((mon.work_rect.bottom - mon.work_rect.top) as f32 / s).max(100.0);

        let (pos, size, level, round) = match spec.role {
            SurfaceRole::SideBar {
                side, exclusive, ..
            } => {
                // On Windows, the AppBar window is strictly the bar's exclusive width
                // (no 240px Wayland click-through tooltip lane).
                let w = exclusive.max(1) as f32;
                let x = match side {
                    Side::Left => work_x,
                    Side::Right => work_x + work_w - w,
                };
                (
                    Point::new(x, work_y),
                    Size::new(w, work_h),
                    window::Level::AlwaysOnTop,
                    window::settings::platform::CornerPreference::DoNotRound,
                )
            }
            SurfaceRole::Home => (
                Point::new(work_x, work_y),
                Size::new(work_w, work_h),
                window::Level::AlwaysOnBottom,
                window::settings::platform::CornerPreference::DoNotRound,
            ),
            SurfaceRole::Launcher | SurfaceRole::Controls => (
                // Never cover the full monitor rect: stay on rcWork so Windows does not
                // treat the overlay as a fullscreen app (`ABN_FULLSCREENAPP`).
                Point::new(work_x, work_y),
                Size::new(work_w, work_h),
                window::Level::AlwaysOnTop,
                window::settings::platform::CornerPreference::DoNotRound,
            ),
            SurfaceRole::Osd {
                width,
                height,
                margin_bottom,
            } => {
                let w = width as f32;
                let h = height as f32;
                let x = work_x + (work_w - w) * 0.5;
                let y = work_y + work_h - h - margin_bottom as f32;
                (
                    Point::new(x, y),
                    Size::new(w, h),
                    window::Level::AlwaysOnTop,
                    window::settings::platform::CornerPreference::Round,
                )
            }
            SurfaceRole::Toasts {
                anchor,
                width,
                height,
            } => {
                let w = width as f32;
                let h = height as f32;
                let x = match anchor {
                    ToastAnchor::BottomLeft => work_x,
                    ToastAnchor::BottomRight => work_x + work_w - w,
                };
                let y = work_y + work_h - h;
                (
                    Point::new(x, y),
                    Size::new(w, h),
                    window::Level::AlwaysOnTop,
                    window::settings::platform::CornerPreference::Round,
                )
            }
        };

        let settings = window::Settings {
            size,
            position: window::Position::Specific(pos),
            visible: false,
            decorations: false,
            transparent: true,
            resizable: false,
            level,
            platform_specific: window::settings::PlatformSpecific {
                skip_taskbar: true,
                undecorated_shadow: false,
                corner_preference: round,
                ..Default::default()
            },
            ..window::Settings::default()
        };

        let (id, open_task) = window::open(settings);
        let role = spec.role;
        let mon_rect = mon.monitor_rect;
        let mon_scale = mon.scale;
        let setup = open_task
            .then(move |opened_id| {
                window::run(opened_id, move |w| {
                    configure_win32_surface(opened_id, w, role, mon_rect, mon_scale, dark)
                })
                .then(move |placed| {
                    if let Some((raw_hwnd, rc)) = placed {
                        // Re-assert exact AppBar rect after Explorer's async SPI_SETWORKAREA
                        // settles, so the bar stays locked inside its reserved band.
                        Task::perform(
                            async move {
                                tokio::time::sleep(std::time::Duration::from_millis(180)).await;
                                force_window_rect(HWND(raw_hwnd as *mut c_void), rc);
                            },
                            |()| (),
                        )
                    } else {
                        Task::none()
                    }
                })
            })
            .discard();
        (id, setup)
    }

    pub fn open_popup(spec: PopupSpec, dark: bool) -> (window::Id, Task<Message>) {
        let settings = window::Settings {
            size: Size::new(spec.size.0 as f32, spec.size.1 as f32),
            visible: false,
            decorations: false,
            transparent: true,
            resizable: false,
            level: window::Level::AlwaysOnTop,
            platform_specific: window::settings::PlatformSpecific {
                skip_taskbar: true,
                undecorated_shadow: true,
                corner_preference: window::settings::platform::CornerPreference::Round,
                ..Default::default()
            },
            ..window::Settings::default()
        };
        let (id, open_task) = window::open(settings);
        let setup = open_task
            .then(move |opened_id| {
                window::run(opened_id, move |w| {
                    if let Some(hwnd) = hwnd_of(w) {
                        apply_backdrop(hwnd, dark, true);
                        show_window(hwnd, true);
                    }
                })
            })
            .discard();
        (id, setup)
    }

    pub fn set_input_region(_id: window::Id, _rect: (i32, i32, i32, i32)) -> Task<Message> {
        Task::none()
    }

    pub fn resize_surface(id: window::Id, size: (u32, u32)) -> Task<Message> {
        if size.0 == 0 || size.1 == 0 {
            return Task::none();
        }
        window::resize(id, Size::new(size.0 as f32, size.1 as f32))
    }

    pub fn set_exclusive_zone(_id: window::Id, _zone_size: i32) -> Task<Message> {
        Task::none()
    }

    pub fn on_surface_closed(id: window::Id) {
        let raw = APPBARS.lock().ok().and_then(|mut map| map.remove(&id));
        if let Some(raw) = raw {
            unregister_appbar(HWND(raw as *mut c_void));
        }
    }

    pub fn cleanup_all() {
        let all: Vec<isize> = APPBARS
            .lock()
            .ok()
            .map(|mut map| map.drain().map(|(_, h)| h).collect())
            .unwrap_or_default();
        for raw in all {
            unregister_appbar(HWND(raw as *mut c_void));
        }
    }

    fn hwnd_of(win: &dyn window::Window) -> Option<HWND> {
        let handle = win.window_handle().ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        Some(HWND(win32.hwnd.get() as *mut c_void))
    }

    fn configure_win32_surface(
        id: window::Id,
        win: &dyn window::Window,
        role: SurfaceRole,
        monitor_rect: RECT,
        scale: f64,
        dark: bool,
    ) -> Option<(isize, RECT)> {
        install_ctrl_handler_once();
        let Some(hwnd) = hwnd_of(win) else {
            warn!("Could not obtain Win32 HWND for dock surface");
            return None;
        };
        // DWM Acrylic blurs the entire HWND rectangle, even where iced draws alpha=0.
        // Apply Acrylic to surfaces that fill their window (`SideBar`, `Home`, `Launcher`,
        // `Osd`), and keep `Controls` / `Toasts` as pure transparent DirectComposition
        // overlays so they do not blur the whole desktop behind a small popover card.
        let use_acrylic = !matches!(role, SurfaceRole::Controls | SurfaceRole::Toasts { .. });
        apply_backdrop(hwnd, dark, use_acrylic);

        match role {
            SurfaceRole::SideBar {
                side, exclusive, ..
            } => {
                let placed =
                    register_appbar(id, hwnd, side, exclusive.max(1) as u32, monitor_rect, scale);
                show_window(hwnd, false);
                placed
            }
            SurfaceRole::Home => {
                // SAFETY: `hwnd` is a live window owned by this thread.
                #[allow(unsafe_code)]
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_BOTTOM),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                show_window(hwnd, false);
                None
            }
            SurfaceRole::Launcher | SurfaceRole::Controls => {
                show_window(hwnd, true);
                None
            }
            SurfaceRole::Osd { .. } | SurfaceRole::Toasts { .. } => {
                show_window(hwnd, false);
                None
            }
        }
    }

    fn show_window(hwnd: HWND, activate: bool) {
        let cmd = if activate { SW_SHOW } else { SW_SHOWNOACTIVATE };
        // SAFETY: `hwnd` is our own live window on the UI thread.
        #[allow(unsafe_code)]
        unsafe {
            let _ = ShowWindow(hwnd, cmd);
        }
    }

    fn force_window_rect(hwnd: HWND, rc: RECT) {
        // SAFETY: `SetWindowPos` with `SWP_NOACTIVATE` repositions our own AppBar HWND.
        #[allow(unsafe_code)]
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                rc.left,
                rc.top,
                rc.right - rc.left,
                rc.bottom - rc.top,
                SWP_NOACTIVATE,
            );
        }
    }

    fn install_ctrl_handler_once() {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            // SAFETY: Registers a standard Win32 console Ctrl-C handler to unregister AppBars.
            #[allow(unsafe_code)]
            unsafe {
                let _ = SetConsoleCtrlHandler(Some(ctrl_handler), true);
            }
        });
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn ctrl_handler(_ctrl_type: u32) -> BOOL {
        cleanup_all();
        BOOL(0)
    }

    fn apply_backdrop(hwnd: HWND, dark: bool, acrylic: bool) {
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let dark_val: i32 = i32::from(dark);
        let disable_transitions: i32 = 1;
        let backdrop: DWM_SYSTEMBACKDROP_TYPE = if acrylic {
            DWMSBT_TRANSIENTWINDOW
        } else {
            DWMSBT_NONE
        };

        // SAFETY: `hwnd` is a live window on the UI thread; attribute pointers match documented sizes.
        #[allow(unsafe_code)]
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_STYLE);
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let mut changed = false;
            if (style as u32) & WS_SYSMENU.0 != 0 {
                let _ = SetWindowLongW(hwnd, GWL_STYLE, ((style as u32) & !WS_SYSMENU.0) as i32);
                changed = true;
            }
            if ex & WS_EX_TOOLWINDOW.0 == 0 {
                let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, (ex | WS_EX_TOOLWINDOW.0) as i32);
                changed = true;
            }
            if changed {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&raw const disable_transitions).cast(),
                std::mem::size_of::<i32>() as u32,
            );
            if acrylic {
                let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    (&raw const dark_val).cast(),
                    std::mem::size_of::<i32>() as u32,
                );
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    (&raw const backdrop).cast(),
                    std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
                );
            } else {
                // Pure DirectComposition alpha overlay: disable DWM non-client
                // rendering so no outer window shadow is cast along the screen edge.
                let policy = DWMNCRP_DISABLED;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_NCRENDERING_POLICY,
                    (&raw const policy).cast(),
                    std::mem::size_of::<windows::Win32::Graphics::Dwm::DWMNCRENDERINGPOLICY>()
                        as u32,
                );
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    (&raw const backdrop).cast(),
                    std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
                );
            }
        }
    }

    fn register_appbar(
        id: window::Id,
        hwnd: HWND,
        side: Side,
        width: u32,
        monitor_rect: RECT,
        scale: f64,
    ) -> Option<(isize, RECT)> {
        let edge = match side {
            Side::Left => ABE_LEFT,
            Side::Right => ABE_RIGHT,
        };
        let width_px = (f64::from(width) * scale).round() as i32;

        // Convert the winit window to a pure popup tool window so Windows/Explorer
        // never shifts it out of the AppBar band when `rcWork` updates.
        // SAFETY: `hwnd` is our own live window on the UI thread.
        #[allow(unsafe_code)]
        unsafe {
            let popup_style = (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS).0 as i32;
            let _ = SetWindowLongW(hwnd, GWL_STYLE, popup_style);
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let new_ex = ex | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0 | WS_EX_NOACTIVATE.0;
            let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, new_ex as i32);
        }

        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            uCallbackMessage: WM_DOCK_APPBAR,
            uEdge: edge,
            rc: monitor_rect,
            ..Default::default()
        };

        // SAFETY: Standard Win32 AppBar registration (`ABM_NEW`, `ABM_QUERYPOS`, `ABM_SETPOS`).
        #[allow(unsafe_code)]
        unsafe {
            if SHAppBarMessage(ABM_NEW, &mut abd) == 0 {
                warn!(hwnd = ?hwnd.0, "SHAppBarMessage(ABM_NEW) returned 0");
                return None;
            }
            SHAppBarMessage(ABM_QUERYPOS, &mut abd);
            if edge == ABE_LEFT {
                abd.rc.right = abd.rc.left + width_px;
            } else {
                abd.rc.left = abd.rc.right - width_px;
            }
            SHAppBarMessage(ABM_SETPOS, &mut abd);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                abd.rc.left,
                abd.rc.top,
                abd.rc.right - abd.rc.left,
                abd.rc.bottom - abd.rc.top,
                SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }

        if let Ok(mut map) = APPBARS.lock() {
            map.insert(id, hwnd.0 as isize);
        }
        info!(
            hwnd = ?hwnd.0,
            ?side,
            rc = ?(abd.rc.left, abd.rc.top, abd.rc.right, abd.rc.bottom),
            "Registered iced dock AppBar"
        );
        Some((hwnd.0 as isize, abd.rc))
    }

    fn unregister_appbar(hwnd: HWND) {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            ..Default::default()
        };
        // SAFETY: Unregisters a previously registered AppBar HWND.
        #[allow(unsafe_code)]
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut abd);
        }
        debug!(hwnd = ?hwnd.0, "Unregistered iced dock AppBar");
    }

    fn enumerate_monitors() -> Vec<MonitorInfo> {
        let mut list: Vec<MonitorInfo> = Vec::new();
        // SAFETY: `list` lives for the duration of synchronous `EnumDisplayMonitors`.
        #[allow(unsafe_code)]
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(enum_mon_proc),
                LPARAM((&raw mut list) as isize),
            );
        }
        list
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn enum_mon_proc(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _clip: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        // SAFETY: `lparam` points to `list` in `enumerate_monitors`.
        let list = unsafe { &mut *(lparam.0 as *mut Vec<MonitorInfo>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !unsafe { GetMonitorInfoW(hmonitor, (&raw mut info.monitorInfo).cast()).as_bool() } {
            return BOOL(1);
        }
        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        let _ = unsafe { GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let name = String::from_utf16_lossy(&info.szDevice[..len]);
        list.push(MonitorInfo {
            name,
            primary: (info.monitorInfo.dwFlags & 1) != 0,
            monitor_rect: info.monitorInfo.rcMonitor,
            work_rect: info.monitorInfo.rcWork,
            scale: (dpi_x.max(96) as f64) / 96.0,
        });
        BOOL(1)
    }
}
