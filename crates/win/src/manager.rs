//! Core Win32 window manager state connecting WinEvents and AppBars to `coquille_model::Desk`.

#![cfg(windows)]

use crate::appbar::{AppBarEvent, MockAppBar};
use crate::monitors::{
    MonitorDesc, enumerate_monitors, output_for_point, output_for_window, refresh_work_areas,
};
use crate::steam::SteamIndex;
use crate::win32::{
    FilterResult, WindowMeta, apply_floating_position, apply_maximized, apply_minimized,
    close_window_politely, cursor_pos, enum_top_level_windows, focus_window, foreground_window,
    inspect_window, is_borderless_fullscreen, is_iconic, is_valid_window, is_zoomed,
    raise_no_activate, restore_window, window_title,
};
use coquille_ipc::{Command, Event, Screen as IpcScreen, Snapshot, ThemeKind, Window as IpcWindow};
use coquille_model::{
    AppKey, Desk, Metrics, OpenRequest, OutputId, OutputRole, Scale, WindowGeometry, WindowId,
};
use coquille_theme::Tokens;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};
use windows::Win32::Foundation::HWND;

/// Minimum interval between automatic re-maximizations of the same window to avoid
/// fighting loops with applications that restore themselves.
const REMAXIMIZE_COOLDOWN: Duration = Duration::from_millis(350);

/// Runtime options for the `coquille-win` PoC.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub dry_run: bool,
    pub with_appbars: bool,
    pub restore_on_exit: bool,
}

struct ManagedWindow {
    id: WindowId,
    has_maximize_box: bool,
    last_remax: Option<Instant>,
}

/// Owns the `Desk`, the Win32 monitor/window mappings, and the mock AppBars.
pub struct Manager {
    config: Config,
    own_pid: u32,
    monitors: Vec<MonitorDesc>,
    appbars: Vec<MockAppBar>,
    desk: Desk,
    steam: SteamIndex,
    next_id: u64,
    by_hwnd: HashMap<isize, ManagedWindow>,
    by_id: HashMap<WindowId, isize>,
    elevated_logged: HashSet<u32>,
    dragging: Option<isize>,
    theme: ThemeKind,
    accent: Option<String>,
}

impl Manager {
    pub fn new(config: Config) -> Result<Self, String> {
        let own_pid = std::process::id();
        let mut monitors = enumerate_monitors();
        if monitors.is_empty() {
            return Err("No active display monitors found".to_owned());
        }

        let mut appbars = Vec::new();
        if config.with_appbars && !config.dry_run {
            for m in &monitors {
                match MockAppBar::create(m) {
                    Ok(bar) => appbars.push(bar),
                    Err(e) => warn!(output = ?m.id, error = %e, "Failed to create AppBar"),
                }
            }
            refresh_work_areas(&mut monitors);
        }

        for m in &monitors {
            info!(
                output = ?m.id,
                role = ?m.role,
                device = %m.device_name,
                scale = m.scale,
                monitor = ?(m.monitor_rect.left, m.monitor_rect.top, m.monitor_rect.right, m.monitor_rect.bottom),
                work = ?(m.work_rect.left, m.work_rect.top, m.work_rect.right, m.work_rect.bottom),
                "Monitor ready"
            );
        }

        let outputs = monitors.iter().map(MonitorDesc::to_output_info).collect();
        let desk = Desk::new(outputs, Metrics::default());
        let steam = SteamIndex::discover();
        info!(steam_games = steam.len(), "Steam index loaded");

        let (theme, accent) = read_config_appearance();
        let mut mgr = Self {
            config,
            own_pid,
            monitors,
            appbars,
            desk,
            steam,
            next_id: 1,
            by_hwnd: HashMap::new(),
            by_id: HashMap::new(),
            elevated_logged: HashSet::new(),
            dragging: None,
            theme,
            accent,
        };

        mgr.scan_existing_windows();
        Ok(mgr)
    }

    fn scan_existing_windows(&mut self) {
        let existing = enum_top_level_windows();
        let total = existing.len();
        let mut count = 0usize;
        for hwnd in existing {
            if self.try_add_window(hwnd, false) {
                count += 1;
            }
        }
        // Sync current foreground window into Desk focus.
        if let Some(fg) = foreground_window()
            && let Some(managed) = self.by_hwnd.get(&(fg.0 as isize))
        {
            let _ = self.desk.activate(managed.id);
        }
        info!(total, managed = count, "Initial window scan complete");
        self.apply_arrangement();
    }

    /// Handles a WinEvent delivered on the message-pump thread.
    pub fn handle_win_event(&mut self, event: u32, hwnd: HWND) {
        use windows::Win32::UI::WindowsAndMessaging::{
            EVENT_OBJECT_CLOAKED, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE,
            EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_SHOW,
            EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
            EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART,
        };

        let raw = hwnd.0 as isize;
        match event {
            EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED => {
                if self.try_add_window(hwnd, true) {
                    self.apply_arrangement();
                }
            }
            EVENT_OBJECT_DESTROY | EVENT_OBJECT_CLOAKED => {
                if self.remove_window(raw) {
                    self.apply_arrangement();
                }
            }
            EVENT_OBJECT_HIDE => {
                if self.by_hwnd.contains_key(&raw)
                    && (!is_valid_window(hwnd) || !is_iconic(hwnd))
                    && self.remove_window(raw)
                {
                    self.apply_arrangement();
                }
            }
            EVENT_SYSTEM_FOREGROUND => {
                if !self.by_hwnd.contains_key(&raw) {
                    self.try_add_window(hwnd, true);
                }
                if let Some(id) = self.by_hwnd.get(&raw).map(|m| m.id) {
                    let _ = self.desk.activate(id);
                    self.check_fullscreen(hwnd, id);
                    self.apply_arrangement();
                }
            }
            EVENT_SYSTEM_MINIMIZESTART => {
                if let Some(id) = self.by_hwnd.get(&raw).map(|m| m.id) {
                    let _ = self.desk.minimize(id);
                    self.apply_arrangement();
                }
            }
            EVENT_SYSTEM_MINIMIZEEND => {
                if let Some(id) = self.by_hwnd.get(&raw).map(|m| m.id) {
                    let _ = self.desk.activate(id);
                    self.apply_arrangement();
                }
            }
            EVENT_SYSTEM_MOVESIZESTART => {
                if self.by_hwnd.contains_key(&raw) {
                    debug!(hwnd = ?hwnd.0, "Move/size started");
                    self.dragging = Some(raw);
                }
            }
            EVENT_SYSTEM_MOVESIZEEND => {
                if self.dragging == Some(raw) {
                    self.dragging = None;
                    self.on_drag_finished(hwnd);
                }
            }
            EVENT_OBJECT_NAMECHANGE => {
                if let Some(id) = self.by_hwnd.get(&raw).map(|m| m.id) {
                    let title = window_title(hwnd);
                    let _ = self.desk.set_title(id, title);
                }
            }
            EVENT_OBJECT_LOCATIONCHANGE => {
                if self.dragging == Some(raw) {
                    return;
                }
                if let Some(id) = self.by_hwnd.get(&raw).map(|m| m.id) {
                    self.on_location_change(hwnd, id);
                }
            }
            _ => {}
        }
    }

    /// Processes pending AppBar notifications (work area changes & fullscreen apps).
    pub fn handle_appbar_events(&mut self, events: Vec<AppBarEvent>) {
        if events.is_empty() {
            return;
        }
        let mut need_apply = false;
        for ev in events {
            match ev {
                AppBarEvent::PosChanged(_output) => {
                    refresh_work_areas(&mut self.monitors);
                    for m in &self.monitors {
                        let _ = self.desk.set_reserved(m.id, m.reserved_insets());
                    }
                    need_apply = true;
                }
                AppBarEvent::FullscreenApp { output, entering } => {
                    info!(output = ?output, entering, "AppBar ABN_FULLSCREENAPP");
                    if let Some(fg) = foreground_window()
                        && let Some(id) = self.by_hwnd.get(&(fg.0 as isize)).map(|m| m.id)
                    {
                        let _ = if entering {
                            self.desk.set_fullscreen(id, Some(output))
                        } else {
                            self.desk.set_anchored(id, false)
                        };
                        need_apply = true;
                    }
                }
            }
        }
        if need_apply {
            self.apply_arrangement();
        }
    }

    fn try_add_window(&mut self, hwnd: HWND, use_cursor_output: bool) -> bool {
        let raw = hwnd.0 as isize;
        if self.by_hwnd.contains_key(&raw) {
            return false;
        }

        let meta = match inspect_window(hwnd, self.own_pid) {
            FilterResult::Ignore => return false,
            FilterResult::Elevated { pid, exe } => {
                if self.elevated_logged.insert(pid) {
                    info!(pid, exe = ?exe, "Ignoring elevated window (UIPI)");
                }
                return false;
            }
            FilterResult::Manage(meta) => meta,
        };

        let target_output = if use_cursor_output {
            cursor_pos()
                .and_then(|pt| output_for_point(&self.monitors, pt))
                .or_else(|| output_for_window(&self.monitors, hwnd))
        } else {
            output_for_window(&self.monitors, hwnd)
        };
        let Some(target_output) = target_output else {
            return false;
        };

        let app_key = self.resolve_app_key(&meta);
        let id = WindowId(self.next_id);
        self.next_id += 1;

        let mut req = OpenRequest::at(target_output);
        if let Some(monitor) = self.monitor(target_output) {
            req = req.with_size(monitor.physical_size_to_logical(meta.rect));
        }
        if let Some(owner_hwnd) = meta.owner
            && let Some(owner_win) = self.by_hwnd.get(&owner_hwnd)
        {
            req = req.with_parent(owner_win.id);
        } else if meta.is_dialog {
            req = req.as_dialog();
        }

        match self.desk.open_window(id, app_key.clone(), req) {
            Ok(placement) => {
                let _ = self.desk.set_title(id, meta.title.clone());
                let _ = self.desk.set_own_titlebar(id, true);
                if is_iconic(hwnd) {
                    let _ = self.desk.minimize(id);
                }
                info!(
                    id = ?id,
                    hwnd = ?hwnd.0,
                    app = ?app_key,
                    class = %meta.class_name,
                    title = %meta.title,
                    dialog = meta.is_dialog,
                    placement = ?placement,
                    "Managed window"
                );
                self.by_hwnd.insert(
                    raw,
                    ManagedWindow {
                        id,
                        has_maximize_box: meta.has_maximize_box,
                        last_remax: None,
                    },
                );
                self.by_id.insert(id, raw);
                self.check_fullscreen(hwnd, id);
                true
            }
            Err(err) => {
                warn!(hwnd = ?hwnd.0, error = %err, "Desk rejected window");
                false
            }
        }
    }

    fn remove_window(&mut self, raw_hwnd: isize) -> bool {
        let Some(managed) = self.by_hwnd.remove(&raw_hwnd) else {
            return false;
        };
        self.by_id.remove(&managed.id);
        if self.dragging == Some(raw_hwnd) {
            self.dragging = None;
        }
        let _ = self.desk.close_window(managed.id);
        debug!(id = ?managed.id, hwnd = ?(raw_hwnd as *mut std::ffi::c_void), "Removed window");
        true
    }

    fn on_drag_finished(&mut self, hwnd: HWND) {
        let raw = hwnd.0 as isize;
        let Some(id) = self.by_hwnd.get(&raw).map(|m| m.id) else {
            return;
        };
        let target = cursor_pos()
            .and_then(|pt| output_for_point(&self.monitors, pt))
            .or_else(|| output_for_window(&self.monitors, hwnd));
        let Some(target) = target else {
            return;
        };

        match self.desk.move_to_screen(id, target) {
            Ok(()) => info!(id = ?id, target = ?target, "Moved window by drag"),
            Err(err) => {
                info!(id = ?id, target = ?target, error = %err, "Move refused (kept on screen)")
            }
        }
        self.apply_arrangement();
    }

    fn on_location_change(&mut self, hwnd: HWND, id: WindowId) {
        let changed_fs = self.check_fullscreen(hwnd, id);
        if changed_fs {
            self.apply_arrangement();
            return;
        }

        // If a normal maximized window was restored by the user (button or double-click),
        // re-maximize it unless it is currently minimized or anchored.
        let Some(geom) = self.desk.arrangement().into_iter().find(|g| g.id == id) else {
            return;
        };
        if !geom.maximized || geom.floating || geom.anchored || geom.minimized || is_iconic(hwnd) {
            return;
        }

        let raw = hwnd.0 as isize;
        let Some(managed) = self.by_hwnd.get_mut(&raw) else {
            return;
        };
        if !managed.has_maximize_box || is_zoomed(hwnd) {
            return;
        }
        let now = Instant::now();
        if managed
            .last_remax
            .is_some_and(|prev| now.duration_since(prev) < REMAXIMIZE_COOLDOWN)
        {
            return;
        }
        managed.last_remax = Some(now);
        debug!(id = ?id, "Window restored; re-maximizing");
        self.apply_arrangement();
    }

    fn check_fullscreen(&mut self, hwnd: HWND, id: WindowId) -> bool {
        let Some(output) = output_for_window(&self.monitors, hwnd) else {
            return false;
        };
        let Some(monitor) = self.monitor(output) else {
            return false;
        };
        let fs = is_borderless_fullscreen(hwnd, monitor.monitor_rect);
        let was_anchored = self
            .desk
            .screen(output)
            .is_some_and(|s| s.anchored() == Some(id));
        if fs && !was_anchored {
            info!(id = ?id, output = ?output, "Borderless fullscreen detected -> anchoring screen");
            let _ = self.desk.set_fullscreen(id, Some(output));
            return true;
        }
        if !fs && was_anchored {
            info!(id = ?id, output = ?output, "Left fullscreen -> unanchoring screen");
            let _ = self.desk.set_anchored(id, false);
            return true;
        }
        false
    }

    fn resolve_app_key(&self, meta: &WindowMeta) -> Option<AppKey> {
        if let Some(exe_path) = meta.exe_path.as_deref()
            && let Some(steam_key) = self.steam.app_key_for_exe(exe_path)
        {
            return Some(AppKey::new(steam_key));
        }
        meta.exe_name.as_deref().map(AppKey::new)
    }

    fn monitor(&self, id: OutputId) -> Option<&MonitorDesc> {
        self.monitors.iter().find(|m| m.id == id)
    }

    /// Applies `desk.arrangement()` to all managed Win32 windows and AppBars.
    pub fn apply_arrangement(&mut self) {
        // Hide AppBars on anchored (fullscreen game) screens, show them otherwise.
        for bar in &self.appbars {
            let anchored = self
                .desk
                .screen(bar.output)
                .is_some_and(|s| s.anchored().is_some());
            bar.set_visible(!anchored);
        }

        let arrangement = self.desk.arrangement();
        if self.config.dry_run {
            for g in &arrangement {
                debug!(
                    id = ?g.id,
                    output = ?g.output,
                    visible = g.visible,
                    maximized = g.maximized,
                    floating = g.floating,
                    minimized = g.minimized,
                    anchored = g.anchored,
                    frame = ?g.frame,
                    "[dry-run] geometry"
                );
            }
            return;
        }

        for g in &arrangement {
            let Some(&raw_hwnd) = self.by_id.get(&g.id) else {
                continue;
            };
            let hwnd = HWND(raw_hwnd as *mut _);
            if !is_valid_window(hwnd) {
                continue;
            }
            if g.anchored {
                // Never move or restyle a fullscreen game.
                continue;
            }
            if g.minimized {
                apply_minimized(hwnd);
                continue;
            }

            let Some(monitor) = self.monitor(g.output) else {
                continue;
            };
            let has_max = self
                .by_hwnd
                .get(&raw_hwnd)
                .is_some_and(|m| m.has_maximize_box);

            if g.floating {
                let target_rect = monitor.logical_to_physical(g.frame);
                apply_floating_position(hwnd, target_rect);
            } else if g.maximized {
                let on_target = output_for_window(&self.monitors, hwnd) == Some(g.output);
                apply_maximized(hwnd, monitor.work_rect, on_target, has_max);
            }
        }

        // Bring each screen's `shown` window to the top of its screen's stack.
        for screen in self.desk.screens() {
            if screen.anchored().is_some() {
                continue;
            }
            if let Some(shown_id) = self.desk.shown(screen.id())
                && let Some(&raw_hwnd) = self.by_id.get(&shown_id)
            {
                raise_no_activate(HWND(raw_hwnd as *mut _));
            }
        }
    }

    /// Builds the full `coquille_ipc::Snapshot` representing the current `Desk` state.
    pub fn snapshot(&self) -> Snapshot {
        let screens = self
            .monitors
            .iter()
            .map(|m| {
                let logical = m.logical_size();
                let anchored = self
                    .desk
                    .screen(m.id)
                    .is_some_and(|s| s.anchored().is_some());
                IpcScreen {
                    name: m.device_name.clone(),
                    role: m.role,
                    x: (m.monitor_rect.left as f64 / m.scale).round() as i32,
                    y: (m.monitor_rect.top as f64 / m.scale).round() as i32,
                    width: logical.w,
                    height: logical.h,
                    anchored,
                    scale: Scale::new(m.scale),
                    pixel_width: m.monitor_rect.right - m.monitor_rect.left,
                    pixel_height: m.monitor_rect.bottom - m.monitor_rect.top,
                }
            })
            .collect();

        // Indexed once: a lookup per window kept the snapshot quadratic.
        let arrangement: HashMap<WindowId, WindowGeometry> = self
            .desk
            .arrangement()
            .into_iter()
            .map(|geometry| (geometry.id, geometry))
            .collect();
        let focused = self.desk.focused();
        let windows = self
            .desk
            .recent_windows()
            .filter_map(|id| {
                let rec = self.desk.window(id)?;
                let geom = arrangement.get(&id)?;
                let screen = self.desk.screen(geom.output)?.role();
                Some(IpcWindow {
                    id: id.0,
                    app: rec
                        .app
                        .as_ref()
                        .map(|a| a.as_str().to_owned())
                        .unwrap_or_default(),
                    title: rec.title.clone(),
                    screen,
                    active: focused == Some(id),
                    minimized: geom.minimized,
                })
            })
            .collect();

        let accent = if self.theme == ThemeKind::Gold {
            Tokens::new(self.theme).accent.hex()
        } else {
            self.accent
                .clone()
                .unwrap_or_else(|| Tokens::new(self.theme).accent.hex())
        };
        Snapshot {
            theme: self.theme,
            accent,
            simulated: false,
            screens,
            windows,
            x11_scale: Scale::ONE,
            touchpad: false,
            keyboard_layout: String::new(),
            qwerty: false,
            locker: None,
            lock: Default::default(),
        }
    }

    /// Outcome of executing an incoming IPC command.
    pub fn pointer_screen_role(&self) -> Option<OutputRole> {
        let pt = cursor_pos()?;
        let id = output_for_point(&self.monitors, pt)?;
        self.monitor(id).map(|m| m.role)
    }

    /// Executes an incoming IPC command.
    pub fn handle_command(&mut self, command: Command) -> CommandOutcome {
        debug!(?command, "Handling IPC command");
        match command {
            Command::Activate { window } => {
                let id = WindowId(window);
                if self.desk.bring(id).is_ok() {
                    self.apply_arrangement();
                    if let Some(&raw_hwnd) = self.by_id.get(&id) {
                        focus_window(HWND(raw_hwnd as *mut _));
                    }
                }
            }
            Command::Close { window } => {
                if let Some(&raw_hwnd) = self.by_id.get(&WindowId(window)) {
                    close_window_politely(HWND(raw_hwnd as *mut _));
                }
            }
            Command::Minimize { window } => {
                if self.desk.minimize(WindowId(window)).is_ok() {
                    self.apply_arrangement();
                }
            }
            Command::MoveToScreen { window, screen } => {
                if let Some(target) = self.output_for_role(screen)
                    && self.desk.move_to_screen(WindowId(window), target).is_ok()
                {
                    self.apply_arrangement();
                }
            }
            Command::OpenOn { apps, screen } => {
                if let Some(target) = self.output_for_role(screen) {
                    let keys = apps.into_iter().map(AppKey::new).collect();
                    let _ = self.desk.open_next_on(keys, target);
                }
            }
            Command::SetTheme { theme } => {
                self.theme = theme;
            }
            Command::ReloadConfig => {
                let (theme, accent) = read_config_appearance();
                info!(?theme, ?accent, "Reloaded appearance from config.toml");
                self.theme = theme;
                self.accent = accent;
                return CommandOutcome::Emit(Event::ConfigChanged);
            }
            Command::ToggleLauncher => {
                let screen = self.pointer_screen_role();
                return CommandOutcome::Emit(Event::ToggleLauncher { screen });
            }
            Command::Lock => {
                // SAFETY: `LockWorkStation` takes no arguments and locks the active session.
                #[allow(unsafe_code)]
                if let Err(err) = unsafe { windows::Win32::System::Shutdown::LockWorkStation() } {
                    warn!(error = %err, "LockWorkStation failed");
                }
            }
            Command::Quit => return CommandOutcome::Quit,
            Command::Suspend
            | Command::Screenshot { .. }
            | Command::SetGlass { .. }
            | Command::StartFileDrag { .. } => {
                debug!(?command, "Command not yet implemented in coquille-win");
            }
        }
        CommandOutcome::Continue
    }

    fn output_for_role(&self, role: OutputRole) -> Option<OutputId> {
        self.monitors.iter().find(|m| m.role == role).map(|m| m.id)
    }

    /// Clean shutdown: optionally restores windows and unregisters all AppBars.
    pub fn shutdown(mut self) {
        info!("Shutting down coquille-win cleanly");
        if self.config.restore_on_exit && !self.config.dry_run {
            for &raw_hwnd in self.by_id.values() {
                restore_window(HWND(raw_hwnd as *mut _));
            }
        }
        // Dropping `appbars` calls `ABM_REMOVE` and `DestroyWindow` for each bar.
        self.appbars.clear();
    }
}

/// Action requested by `Manager::handle_command`.
pub enum CommandOutcome {
    Continue,
    Emit(Event),
    Quit,
}

fn read_config_appearance() -> (ThemeKind, Option<String>) {
    let text = coquille_config::default_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let settings = coquille_config::Settings::parse(&text);
    (settings.theme(), settings.accent)
}
