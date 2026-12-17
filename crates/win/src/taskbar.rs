//! Reversible Windows taskbar hiding (§3.10) with crash-safe state persistence (§4.5).
//!
//! Hides `Shell_TrayWnd` and all `Shell_SecondaryTrayWnd` windows and enables
//! `ABS_AUTOHIDE` so `rcWork` reclaims the taskbar area on every monitor. The
//! previous auto-hide setting is persisted to `state_dir()/taskbar-state.json`
//! before any change so a hard kill or crash can always be recovered by
//! `restore_taskbar()` or `coquille-win-supervisor --restore`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

/// Persisted snapshot of the Windows taskbar state before coquille hid it.
// Pure logic, tested everywhere; only the Windows build uses it.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskbarState {
    pub hidden: bool,
    pub was_autohide: bool,
}

// Pure logic, tested everywhere; only the Windows build uses it.
#[cfg_attr(not(windows), allow(dead_code))]
impl TaskbarState {
    pub fn load_from(path: &Path) -> Option<Self> {
        let text = fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| format!("serialize: {e}"))?;
        coquille_config::write_atomic(path, json.as_bytes(), 0o644, true)
            .map_err(|e| format!("write taskbar state: {e}"))
    }
}

#[cfg(windows)]
mod win_taskbar {
    use super::TaskbarState;
    use std::fs;
    use std::path::PathBuf;
    use tracing::{info, warn};
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::Shell::{
        ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowW, GetClassNameW, SW_HIDE, SW_SHOW, ShowWindow,
    };
    use windows::core::{BOOL, w};

    fn state_path() -> Option<PathBuf> {
        coquille_config::paths::state_dir().map(|d| d.join("taskbar-state.json"))
    }

    fn find_primary_taskbar() -> Option<HWND> {
        // SAFETY: `FindWindowW` with a valid UTF-16 class name literal.
        #[allow(unsafe_code)]
        let hwnd = unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.ok()?;
        (!hwnd.0.is_null()).then_some(hwnd)
    }

    fn find_all_taskbars() -> Vec<HWND> {
        let mut out = Vec::new();
        if let Some(primary) = find_primary_taskbar() {
            out.push(primary);
        }
        // SAFETY: `out` lives for the duration of the synchronous `EnumWindows` call.
        #[allow(unsafe_code)]
        unsafe {
            let _ = EnumWindows(Some(enum_secondary_proc), LPARAM((&raw mut out) as isize));
        }
        out
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn enum_secondary_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let mut buf = [0u16; 64];
        // SAFETY: `buf` is valid writable storage for `GetClassNameW`.
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        if len > 0 && String::from_utf16_lossy(&buf[..len as usize]) == "Shell_SecondaryTrayWnd" {
            // SAFETY: `lparam` points to `out` in `find_all_taskbars`.
            let list = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
            list.push(hwnd);
        }
        BOOL(1)
    }

    fn get_autohide(tray: HWND) -> bool {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: tray,
            ..Default::default()
        };
        // SAFETY: Valid `APPBARDATA` with `cbSize` set.
        #[allow(unsafe_code)]
        let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) };
        (state & (ABS_AUTOHIDE as usize)) != 0
    }

    fn set_autohide(tray: HWND, autohide: bool) {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: tray,
            lParam: LPARAM(if autohide { ABS_AUTOHIDE as isize } else { 0 }),
            ..Default::default()
        };
        // SAFETY: Valid `APPBARDATA` with `cbSize` set.
        #[allow(unsafe_code)]
        unsafe {
            SHAppBarMessage(ABM_SETSTATE, &mut abd);
        }
    }

    /// Hides the Windows taskbar on all monitors and enables `ABS_AUTOHIDE`
    /// so `rcWork` reclaims the space. Persists the previous state first.
    pub fn hide_taskbar() {
        let Some(primary) = find_primary_taskbar() else {
            warn!("Shell_TrayWnd not found; skipping taskbar hide");
            return;
        };

        let existing = state_path().and_then(|p| TaskbarState::load_from(&p));
        let was_autohide = existing
            .filter(|s| s.hidden)
            .map_or_else(|| get_autohide(primary), |s| s.was_autohide);

        let state = TaskbarState {
            hidden: true,
            was_autohide,
        };
        if let Some(path) = state_path()
            && let Err(err) = state.save_to(&path)
        {
            warn!(error = %err, "Failed to persist taskbar state");
        }

        set_autohide(primary, true);
        for hwnd in find_all_taskbars() {
            // SAFETY: Valid taskbar `HWND` discovered just above.
            #[allow(unsafe_code)]
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        info!(was_autohide, "Windows taskbar hidden");
    }

    /// Restores the Windows taskbar and its original auto-hide setting.
    /// Safe to call even if the taskbar is already visible or state file is missing.
    pub fn restore_taskbar() {
        let path = state_path();
        let saved = path.as_deref().and_then(TaskbarState::load_from);
        let was_autohide = saved.is_some_and(|s| s.was_autohide);

        if let Some(primary) = find_primary_taskbar() {
            set_autohide(primary, was_autohide);
        }
        for hwnd in find_all_taskbars() {
            // SAFETY: Valid taskbar `HWND` discovered just above.
            #[allow(unsafe_code)]
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
        }
        if let Some(path) = path {
            let _ = fs::remove_file(path);
        }
        info!(was_autohide, "Windows taskbar restored");
    }

    /// Restores the taskbar only if a previous run left `taskbar-state.json`
    /// marked as hidden (e.g. after a hard crash).
    #[allow(dead_code)]
    pub fn restore_if_dirty() {
        if let Some(path) = state_path()
            && let Some(state) = TaskbarState::load_from(&path)
            && state.hidden
        {
            warn!("Found dirty taskbar state from a previous session; restoring");
            restore_taskbar();
        }
    }

    /// RAII guard that hides the Windows taskbar on creation and restores it on drop.
    #[allow(dead_code)]
    pub struct TaskbarGuard {
        active: bool,
    }

    #[allow(dead_code)]
    impl TaskbarGuard {
        pub fn hide() -> Self {
            hide_taskbar();
            Self { active: true }
        }

        pub fn restore(mut self) {
            if self.active {
                self.active = false;
                restore_taskbar();
            }
        }
    }

    impl Drop for TaskbarGuard {
        fn drop(&mut self) {
            if self.active {
                self.active = false;
                restore_taskbar();
            }
        }
    }
}

#[cfg(windows)]
#[allow(unused_imports)]
pub use win_taskbar::{TaskbarGuard, hide_taskbar, restore_if_dirty, restore_taskbar};

#[cfg(test)]
mod tests {
    use super::TaskbarState;

    #[test]
    fn taskbar_state_roundtrips_json() {
        let dir =
            std::env::temp_dir().join(format!("coquille-taskbar-test-{}", std::process::id()));
        let path = dir.join("taskbar-state.json");
        let original = TaskbarState {
            hidden: true,
            was_autohide: false,
        };
        original.save_to(&path).expect("save");
        let loaded = TaskbarState::load_from(&path).expect("load");
        assert_eq!(loaded, original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_or_broken_state_file_restores_nothing() {
        let dir =
            std::env::temp_dir().join(format!("coquille-taskbar-broken-{}", std::process::id()));
        let path = dir.join("taskbar-state.json");
        assert_eq!(TaskbarState::load_from(&path), None);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(TaskbarState::load_from(&path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_again_replaces_the_state_and_leaves_no_temporary() {
        let dir =
            std::env::temp_dir().join(format!("coquille-taskbar-again-{}", std::process::id()));
        let path = dir.join("nested").join("taskbar-state.json");
        for hidden in [true, false] {
            let state = TaskbarState {
                hidden,
                was_autohide: !hidden,
            };
            state.save_to(&path).unwrap();
            assert_eq!(TaskbarState::load_from(&path), Some(state));
        }
        let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(names, ["taskbar-state.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
