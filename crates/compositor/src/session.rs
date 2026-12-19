//! Login session lifecycle: exporting Wayland/X11/IPC environment variables to
//! D-Bus activation and `systemd --user`, starting `coquille-session.target`,
//! and tearing both down on exit via a RAII guard.
//!
//! Only used when the compositor owns the user's session services
//! (`--export-environment` on the hardware backend, never in nested mode or
//! manual virtual-terminal trials).

use std::process::Command;

use tracing::{info, warn};

use crate::app_theme;
use crate::state::State;
use crate::xwayland;

/// Systemd user target representing a running coquille login session.
pub const SESSION_TARGET: &str = "coquille-session.target";

/// Session variables always cleared from `systemd --user` on exit so
/// subsequent sessions (Plasma, GNOME) never inherit coquille's state.
pub const CLEANUP_ENV_VARS: &[&str] = &[
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
    "XDG_SESSION_DESKTOP",
    "GNOME_DESKTOP_SESSION_ID",
    coquille_ipc::SOCKET_ENV,
];

/// Snapshot of the session parameters exported to D-Bus activation and
/// `systemd --user` when the compositor owns the login session's services.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedEnv {
    pub wayland_display: String,
    pub qt_platform_theme: Option<String>,
    pub ipc_socket: Option<String>,
    pub xdisplay: Option<String>,
    pub steam_scale: Option<String>,
}

impl ExportedEnv {
    /// Captures the environment variables to export from the running
    /// compositor state.
    pub fn from_state(state: &State) -> Self {
        let xdisplay = state.xdisplay.map(xwayland::display_name);
        let steam_scale = xdisplay
            .as_ref()
            .and_then(|_| xwayland::steam_scale(state.x11_scale));
        Self {
            wayland_display: state.socket_name.to_string_lossy().into_owned(),
            qt_platform_theme: app_theme::qt_platform_theme().map(str::to_owned),
            ipc_socket: state.ipc.as_ref().map(|ipc| ipc.path.display().to_string()),
            xdisplay,
            steam_scale,
        }
    }

    /// Formats `KEY=VALUE` assignments for `dbus-update-activation-environment`
    /// and `systemctl --user set-environment`.
    pub fn export_assignments(&self) -> Vec<String> {
        let mut assignments = vec![
            format!("WAYLAND_DISPLAY={}", self.wayland_display),
            "XDG_CURRENT_DESKTOP=coquille".to_owned(),
            "XDG_SESSION_TYPE=wayland".to_owned(),
            "XDG_SESSION_DESKTOP=coquille".to_owned(),
            // Chromium and Electron keep their keys in the Secret Service only
            // on a desktop they know; this variable makes them (see
            // `coquille-session`).
            "GNOME_DESKTOP_SESSION_ID=this-is-deprecated".to_owned(),
        ];
        // Qt applications started by session services follow the theme too.
        if let Some(theme) = &self.qt_platform_theme {
            assignments.push(format!("{}={theme}", app_theme::QT_PLATFORM_THEME_VAR));
        }
        // Where shell clients started by session services find the compositor.
        if let Some(socket) = &self.ipc_socket {
            assignments.push(format!("{}={socket}", coquille_ipc::SOCKET_ENV));
        }
        // Where X11 applications started by session services find the X server.
        if let Some(display) = &self.xdisplay {
            assignments.push(format!("DISPLAY={display}"));
            if let Some(scale) = &self.steam_scale {
                assignments.push(format!("{}={scale}", xwayland::STEAM_SCALE_VAR));
            }
        }
        assignments
    }

    /// Names of the variables to unset from `systemd --user` when the session
    /// ends. Always clears the core session variables, plus any optional
    /// variable that coquille itself exported.
    pub fn cleanup_env_vars(&self) -> Vec<&'static str> {
        let mut vars = CLEANUP_ENV_VARS.to_vec();
        if self.qt_platform_theme.is_some() {
            vars.push(app_theme::QT_PLATFORM_THEME_VAR);
        }
        if self.xdisplay.is_some() && self.steam_scale.is_some() {
            vars.push(xwayland::STEAM_SCALE_VAR);
        }
        vars
    }
}

/// Arguments for `dbus-update-activation-environment`.
pub fn dbus_update_args(assignments: &[String]) -> Vec<String> {
    let mut args = Vec::with_capacity(assignments.len() + 1);
    args.push("--systemd".to_owned());
    args.extend(assignments.iter().cloned());
    args
}

/// Arguments for `systemctl` when setting user environment variables directly.
pub fn set_environment_args(assignments: &[String]) -> Vec<String> {
    let mut args = Vec::with_capacity(assignments.len() + 2);
    args.push("--user".to_owned());
    args.push("set-environment".to_owned());
    args.extend(assignments.iter().cloned());
    args
}

/// Arguments for `systemctl` when starting the session target asynchronously.
pub fn start_target_args() -> &'static [&'static str] {
    &["--user", "--no-block", "start", SESSION_TARGET]
}

/// Arguments for `systemctl` when stopping the session target asynchronously on exit.
pub fn stop_target_args() -> &'static [&'static str] {
    &["--user", "--no-block", "stop", SESSION_TARGET]
}

/// Arguments for `systemctl` when clearing exported session variables on exit.
pub fn unset_environment_args<'a>(vars: &'a [&'a str]) -> Vec<&'a str> {
    let mut args = Vec::with_capacity(vars.len() + 2);
    args.push("--user");
    args.push("unset-environment");
    args.extend_from_slice(vars);
    args
}

/// RAII guard running a cleanup callback on drop (normal exit, early error
/// return, or unwinding panic).
struct SessionGuard<F: FnOnce(&[&'static str])> {
    cleanup_vars: Vec<&'static str>,
    cleanup: Option<F>,
}

impl<F: FnOnce(&[&'static str])> SessionGuard<F> {
    fn new(cleanup_vars: Vec<&'static str>, cleanup: F) -> Self {
        Self {
            cleanup_vars,
            cleanup: Some(cleanup),
        }
    }
}

impl<F: FnOnce(&[&'static str])> Drop for SessionGuard<F> {
    fn drop(&mut self) {
        if let Some(cleanup) = self.cleanup.take() {
            cleanup(&self.cleanup_vars);
        }
    }
}

/// Owns the systemd user session lifecycle while the compositor runs.
///
/// Dropping this handle stops `coquille-session.target` and clears the
/// exported session variables from `systemd --user`.
pub struct Session {
    _guard: SessionGuard<fn(&[&'static str])>,
}

impl Session {
    /// Exports session environment variables to D-Bus activation and
    /// `systemd --user`, then starts `coquille-session.target` without
    /// blocking the compositor's event loop.
    pub fn start(state: &State) -> Self {
        let env = ExportedEnv::from_state(state);
        let assignments = env.export_assignments();
        export_environment(&assignments);
        start_target();
        Self {
            _guard: SessionGuard::new(env.cleanup_env_vars(), stop_session),
        }
    }
}

/// Updates the D-Bus activation environment and `systemd --user` environment.
/// Falls back to `systemctl --user set-environment` if
/// `dbus-update-activation-environment` is unavailable or fails.
fn export_environment(assignments: &[String]) {
    let result = Command::new("dbus-update-activation-environment")
        .args(dbus_update_args(assignments))
        .status();
    let exported = match result {
        Ok(status) if status.success() => true,
        Ok(status) => {
            warn!(%status, "cannot export the environment via dbus-update-activation-environment");
            false
        }
        Err(error) => {
            warn!(%error, "cannot export the environment via dbus-update-activation-environment");
            false
        }
    };
    if !exported {
        let fallback = Command::new("systemctl")
            .args(set_environment_args(assignments))
            .status();
        match fallback {
            Ok(status) if status.success() => {}
            Ok(status) => warn!(%status, "cannot set systemd user environment"),
            Err(error) => warn!(%error, "cannot set systemd user environment"),
        }
    }
}

fn start_target() {
    let result = Command::new("systemctl").args(start_target_args()).status();
    match result {
        Ok(status) if status.success() => {
            info!(target = SESSION_TARGET, "started systemd session target");
        }
        Ok(status) => {
            warn!(%status, target = SESSION_TARGET, "cannot start systemd session target");
        }
        Err(error) => {
            warn!(%error, target = SESSION_TARGET, "cannot start systemd session target");
        }
    }
}

fn stop_session(cleanup_vars: &[&'static str]) {
    let stop = Command::new("systemctl").args(stop_target_args()).status();
    match stop {
        Ok(status) if status.success() => {
            info!(target = SESSION_TARGET, "stopped systemd session target");
        }
        Ok(status) => {
            warn!(%status, target = SESSION_TARGET, "cannot stop systemd session target");
        }
        Err(error) => {
            warn!(%error, target = SESSION_TARGET, "cannot stop systemd session target");
        }
    }

    let unset = Command::new("systemctl")
        .args(unset_environment_args(cleanup_vars))
        .status();
    match unset {
        Ok(status) if status.success() => {
            info!("cleared session environment from systemd");
        }
        Ok(status) => {
            warn!(%status, "cannot clear session environment from systemd");
        }
        Err(error) => {
            warn!(%error, "cannot clear session environment from systemd");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};

    use super::*;

    fn minimal_env() -> ExportedEnv {
        ExportedEnv {
            wayland_display: "wayland-1".to_owned(),
            qt_platform_theme: None,
            ipc_socket: None,
            xdisplay: None,
            steam_scale: None,
        }
    }

    fn full_env() -> ExportedEnv {
        ExportedEnv {
            wayland_display: "wayland-1".to_owned(),
            qt_platform_theme: Some("gtk3".to_owned()),
            ipc_socket: Some("/run/user/1000/coquille-wayland-1.sock".to_owned()),
            xdisplay: Some(":0".to_owned()),
            steam_scale: Some("2".to_owned()),
        }
    }

    /// Returns `(key, value)` pairs inside `[section]` of an INI-like file,
    /// skipping comments and blank lines.
    fn ini_section_entries<'a>(content: &'a str, section: &str) -> Vec<(&'a str, &'a str)> {
        let mut in_section = false;
        let mut entries = Vec::new();
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                in_section = &line[1..line.len() - 1] == section;
                continue;
            }
            if in_section && let Some((key, value)) = line.split_once('=') {
                entries.push((key.trim(), value.trim()));
            }
        }
        entries
    }

    #[test]
    fn export_assignments_minimal() {
        let assignments = minimal_env().export_assignments();
        assert_eq!(
            assignments,
            vec![
                "WAYLAND_DISPLAY=wayland-1",
                "XDG_CURRENT_DESKTOP=coquille",
                "XDG_SESSION_TYPE=wayland",
                "XDG_SESSION_DESKTOP=coquille",
                "GNOME_DESKTOP_SESSION_ID=this-is-deprecated",
            ]
        );
    }

    #[test]
    fn export_assignments_full() {
        let assignments = full_env().export_assignments();
        assert_eq!(
            assignments,
            vec![
                "WAYLAND_DISPLAY=wayland-1",
                "XDG_CURRENT_DESKTOP=coquille",
                "XDG_SESSION_TYPE=wayland",
                "XDG_SESSION_DESKTOP=coquille",
                "GNOME_DESKTOP_SESSION_ID=this-is-deprecated",
                "QT_QPA_PLATFORMTHEME=gtk3",
                "COQUILLE_SOCKET=/run/user/1000/coquille-wayland-1.sock",
                "DISPLAY=:0",
                "STEAM_FORCE_DESKTOPUI_SCALING=2",
            ]
        );
    }

    #[test]
    fn export_assignments_ignores_steam_scale_without_xdisplay() {
        let mut env = minimal_env();
        env.steam_scale = Some("2".to_owned());
        let assignments = env.export_assignments();
        assert!(
            assignments
                .iter()
                .all(|entry| !entry.starts_with(xwayland::STEAM_SCALE_VAR))
        );
        assert!(!env.cleanup_env_vars().contains(&xwayland::STEAM_SCALE_VAR));
    }

    #[test]
    fn cleanup_env_vars_always_includes_core_session_variables() {
        let vars = minimal_env().cleanup_env_vars();
        assert_eq!(
            vars,
            vec![
                "WAYLAND_DISPLAY",
                "DISPLAY",
                "XDG_CURRENT_DESKTOP",
                "XDG_SESSION_TYPE",
                "XDG_SESSION_DESKTOP",
                "GNOME_DESKTOP_SESSION_ID",
                "COQUILLE_SOCKET",
            ]
        );
    }

    #[test]
    fn cleanup_env_vars_includes_optional_exported_variables_without_duplicates() {
        let vars = full_env().cleanup_env_vars();
        assert!(vars.contains(&app_theme::QT_PLATFORM_THEME_VAR));
        assert!(vars.contains(&xwayland::STEAM_SCALE_VAR));
        let unique: HashSet<&str> = vars.iter().copied().collect();
        assert_eq!(unique.len(), vars.len());
    }

    #[test]
    fn systemd_command_arguments() {
        let assignments = minimal_env().export_assignments();
        assert_eq!(dbus_update_args(&assignments)[0], "--systemd");
        assert_eq!(dbus_update_args(&assignments).len(), assignments.len() + 1);

        let set_args = set_environment_args(&assignments);
        assert_eq!(&set_args[..2], &["--user", "set-environment"]);
        assert_eq!(&set_args[2..], assignments.as_slice());

        assert_eq!(
            start_target_args(),
            &["--user", "--no-block", "start", "coquille-session.target"]
        );
        assert_eq!(
            stop_target_args(),
            &["--user", "--no-block", "stop", "coquille-session.target"]
        );

        let vars = minimal_env().cleanup_env_vars();
        let unset_args = unset_environment_args(&vars);
        assert_eq!(&unset_args[..2], &["--user", "unset-environment"]);
        assert_eq!(&unset_args[2..], vars.as_slice());
    }

    #[test]
    fn session_guard_runs_cleanup_on_normal_drop() {
        let recorded = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let recorded_clone = Arc::clone(&recorded);
        {
            let _guard = SessionGuard::new(minimal_env().cleanup_env_vars(), move |vars| {
                recorded_clone.lock().unwrap().extend_from_slice(vars);
            });
            assert!(recorded.lock().unwrap().is_empty());
        }
        assert_eq!(*recorded.lock().unwrap(), CLEANUP_ENV_VARS);
    }

    #[test]
    fn session_guard_runs_cleanup_on_panic_unwind() {
        let recorded = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let recorded_clone = Arc::clone(&recorded);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _guard = SessionGuard::new(full_env().cleanup_env_vars(), move |vars| {
                recorded_clone.lock().unwrap().extend_from_slice(vars);
            });
            panic!("simulated compositor panic");
        }));
        assert!(outcome.is_err());
        let cleaned = recorded.lock().unwrap();
        assert_eq!(*cleaned, full_env().cleanup_env_vars());
    }

    #[test]
    fn portals_config_defines_gtk_default_and_explicit_fallbacks() {
        const PORTALS_CONF: &str = include_str!("../../../config/coquille-portals.conf");
        let entries = ini_section_entries(PORTALS_CONF, "preferred");
        assert!(entries.contains(&("default", "gtk")));
        assert!(entries.contains(&(
            "org.freedesktop.impl.portal.Secret",
            "coquille;gnome-keyring"
        )));
        assert!(entries.contains(&(
            "org.freedesktop.impl.portal.FileChooser",
            "coquille-files;gtk"
        )));
        assert!(entries.contains(&("org.freedesktop.impl.portal.Settings", "gtk")));
    }

    #[test]
    fn systemd_target_and_clip_persist_units_match_lifecycle() {
        const TARGET: &str = include_str!("../../../config/coquille-session.target");
        let unit = ini_section_entries(TARGET, "Unit");
        assert!(unit.contains(&("BindsTo", "graphical-session.target")));
        // Ordering before the autostart target avoids a dependency cycle that
        // makes systemd drop the autostart entries.
        assert!(unit.contains(&(
            "Before",
            "graphical-session.target xdg-desktop-autostart.target"
        )));
        assert!(unit.contains(&(
            "Wants",
            "graphical-session-pre.target xdg-desktop-autostart.target"
        )));
        assert!(unit.contains(&("After", "graphical-session-pre.target")));

        const CLIP_SERVICE: &str = include_str!("../../../config/coquille-clip-persist.service");
        let clip_unit = ini_section_entries(CLIP_SERVICE, "Unit");
        assert!(clip_unit.contains(&("PartOf", SESSION_TARGET)));
        assert!(clip_unit.contains(&("After", SESSION_TARGET)));
        assert!(
            clip_unit
                .iter()
                .any(|(key, val)| *key == "ConditionPathExists" && val.contains("wl-clip-persist"))
        );

        let clip_install = ini_section_entries(CLIP_SERVICE, "Install");
        assert!(clip_install.contains(&("WantedBy", SESSION_TARGET)));
    }
}
