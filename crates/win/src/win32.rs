//! Win32 window inspection, filtering (§3.3), UIPI elevation check (§4.1),
//! and safe asynchronous window placement (§3.4).

#![cfg(windows)]

use std::path::PathBuf;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetCursorPos,
    GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, HWND_TOP, IsHungAppWindow, IsIconic, IsWindow,
    IsWindowVisible, IsZoomed, PostMessageW, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow,
    SetWindowPos, ShowWindowAsync, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WS_CAPTION, WS_CHILD,
    WS_DISABLED, WS_EX_APPWINDOW, WS_EX_DLGMODALFRAME, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_MAXIMIZEBOX, WS_POPUP, WS_THICKFRAME,
};
use windows::core::{BOOL, PWSTR};

/// System and shell window classes never managed by coquille (§3.3).
const EXCLUDED_CLASSES: &[&str] = &[
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Progman",
    "WorkerW",
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "coquille_win_appbar",
    "MultitaskingViewFrame",
    "TaskListThumbnailWnd",
    "ForegroundStaging",
    "ApplicationManager_DesktopShellWindow",
];

/// Default unmanaged executables: games (§4.2) and coquille's own dock.
const EXCLUDED_EXES: &[&str] = &["ffxiv_dx11.exe", "exefile.exe", "coquille-dock.exe"];

/// Result of inspecting a candidate `HWND` against the §3.3 filter.
#[derive(Debug, Clone)]
pub enum FilterResult {
    Ignore,
    Elevated { pid: u32, exe: Option<String> },
    Manage(WindowMeta),
}

/// Metadata extracted from a managed Win32 window.
#[derive(Debug, Clone)]
pub struct WindowMeta {
    pub class_name: String,
    pub title: String,
    pub exe_path: Option<PathBuf>,
    pub exe_name: Option<String>,
    pub owner: Option<isize>,
    pub is_dialog: bool,
    pub has_maximize_box: bool,
    pub rect: RECT,
}

/// Enumerates all current top-level `HWND`s.
pub fn enum_top_level_windows() -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::new();
    // SAFETY: `list` lives for the duration of the synchronous `EnumWindows` call.
    #[allow(unsafe_code)]
    unsafe {
        let _ = EnumWindows(Some(enum_win_proc), LPARAM((&raw mut list) as isize));
    }
    list
}

#[allow(unsafe_code)]
unsafe extern "system" fn enum_win_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` points to `list` in `enum_top_level_windows`.
    let list = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    list.push(hwnd);
    BOOL(1)
}

/// Inspects `hwnd` and decides whether it should be ignored, skipped as elevated, or managed.
pub fn inspect_window(hwnd: HWND, own_pid: u32) -> FilterResult {
    if !is_valid_window(hwnd) || !is_visible(hwnd) {
        return FilterResult::Ignore;
    }

    let pid = window_pid(hwnd);
    if pid == 0 || pid == own_pid {
        return FilterResult::Ignore;
    }

    let style = window_style(hwnd);
    let ex_style = window_ex_style(hwnd);

    if style.contains(WS_CHILD) || style.contains(WS_DISABLED) {
        return FilterResult::Ignore;
    }
    if ex_style.contains(WS_EX_NOACTIVATE) {
        tracing::debug!(hwnd = ?hwnd.0, title = %window_title(hwnd), "skip: WS_EX_NOACTIVATE");
        return FilterResult::Ignore;
    }
    if ex_style.contains(WS_EX_TOOLWINDOW) && !ex_style.contains(WS_EX_APPWINDOW) {
        return FilterResult::Ignore;
    }
    if is_cloaked(hwnd) {
        tracing::debug!(hwnd = ?hwnd.0, title = %window_title(hwnd), "skip: cloaked");
        return FilterResult::Ignore;
    }

    let class_name = window_class(hwnd);
    if EXCLUDED_CLASSES.iter().any(|c| *c == class_name) {
        return FilterResult::Ignore;
    }

    // Check elevation (§4.1): never attempt to move elevated windows.
    let (exe_path, elevated) = query_process_info(pid);
    let exe_name = exe_path
        .as_deref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase());

    if elevated {
        return FilterResult::Elevated { pid, exe: exe_name };
    }
    if exe_name
        .as_deref()
        .is_some_and(|name| EXCLUDED_EXES.contains(&name))
    {
        return FilterResult::Ignore;
    }

    let rect = window_rect(hwnd);
    if rect.right - rect.left <= 0 || rect.bottom - rect.top <= 0 {
        return FilterResult::Ignore;
    }

    let owner = window_owner(hwnd);
    let is_borderless_fs = is_borderless_fullscreen_on_any_monitor(hwnd, style, rect);
    let is_dialog = !is_borderless_fs
        && (owner.is_some()
            || class_name == "#32770"
            || ex_style.contains(WS_EX_DLGMODALFRAME)
            || (style.contains(WS_POPUP) && !style.contains(WS_CAPTION)));

    let title = window_title(hwnd);
    // Skip invisible/zero-title popup helpers unless they are dialogs or real app windows.
    if title.is_empty() && !style.contains(WS_CAPTION) && !is_dialog {
        return FilterResult::Ignore;
    }

    FilterResult::Manage(WindowMeta {
        class_name,
        title,
        exe_path,
        exe_name,
        owner,
        is_dialog,
        has_maximize_box: style.contains(WS_MAXIMIZEBOX),
        rect,
    })
}

/// Returns true if `hwnd` looks like a borderless fullscreen window covering `monitor_rect`.
pub fn is_borderless_fullscreen(hwnd: HWND, monitor_rect: RECT) -> bool {
    let style = window_style(hwnd);
    if style.contains(WS_CAPTION) || style.contains(WS_THICKFRAME) {
        return false;
    }
    let r = window_rect(hwnd);
    r.left <= monitor_rect.left
        && r.top <= monitor_rect.top
        && r.right >= monitor_rect.right
        && r.bottom >= monitor_rect.bottom
}

fn is_borderless_fullscreen_on_any_monitor(hwnd: HWND, style: WINDOW_STYLE, r: RECT) -> bool {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    if style.contains(WS_CAPTION) || style.contains(WS_THICKFRAME) {
        return false;
    }
    // SAFETY: `MonitorFromWindow` + `GetMonitorInfoW` with initialized `cbSize`.
    #[allow(unsafe_code)]
    let mon_rect = unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            info.rcMonitor
        } else {
            return false;
        }
    };
    r.left <= mon_rect.left
        && r.top <= mon_rect.top
        && r.right >= mon_rect.right
        && r.bottom >= mon_rect.bottom
}

/// Safely maximizes `hwnd` on `target_work_rect` (native `SW_MAXIMIZE` when `has_maximize_box`,
/// else border-adjusted `SetWindowPos`). Never blocks on hung windows.
pub fn apply_maximized(
    hwnd: HWND,
    target_work_rect: RECT,
    on_target_monitor: bool,
    has_maximize_box: bool,
) {
    if is_hung(hwnd) {
        return;
    }

    if has_maximize_box {
        if on_target_monitor && is_zoomed(hwnd) {
            return;
        }
        // Moving across monitors requires restoring first, placing inside target work area, then maximizing.
        if !on_target_monitor {
            if is_zoomed(hwnd) || is_iconic(hwnd) {
                show_async(hwnd, SW_RESTORE);
            }
            set_pos_async(
                hwnd,
                target_work_rect.left + 32,
                target_work_rect.top + 32,
                (target_work_rect.right - target_work_rect.left - 64).max(200),
                (target_work_rect.bottom - target_work_rect.top - 64).max(200),
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS,
            );
        }
        show_async(hwnd, SW_MAXIMIZE);
    } else {
        if is_iconic(hwnd) {
            show_async(hwnd, SW_RESTORE);
        }
        let adjusted = compensate_invisible_border(hwnd, target_work_rect);
        set_pos_async(
            hwnd,
            adjusted.left,
            adjusted.top,
            adjusted.right - adjusted.left,
            adjusted.bottom - adjusted.top,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS,
        );
    }
}

/// Positions a floating dialog without altering its size.
pub fn apply_floating_position(hwnd: HWND, target_rect: RECT) {
    if is_hung(hwnd) {
        return;
    }
    set_pos_async(
        hwnd,
        target_rect.left,
        target_rect.top,
        0,
        0,
        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS,
    );
}

/// Brings `hwnd` to the top of the non-topmost Z-order without stealing focus.
pub fn raise_no_activate(hwnd: HWND) {
    if is_hung(hwnd) {
        return;
    }
    // SAFETY: `SetWindowPos` with `SWP_ASYNCWINDOWPOS` is non-blocking on cross-thread HWNDs.
    #[allow(unsafe_code)]
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
    }
}

/// Minimizes `hwnd` asynchronously if not already minimized.
pub fn apply_minimized(hwnd: HWND) {
    if is_hung(hwnd) || is_iconic(hwnd) {
        return;
    }
    show_async(hwnd, SW_MINIMIZE);
}

/// Restores `hwnd` asynchronously (used on clean shutdown).
pub fn restore_window(hwnd: HWND) {
    if is_valid_window(hwnd) && !is_hung(hwnd) && (is_zoomed(hwnd) || is_iconic(hwnd)) {
        show_async(hwnd, SW_RESTORE);
    }
}

/// Gives input focus to `hwnd` (restoring it first if minimized).
pub fn focus_window(hwnd: HWND) {
    if !is_valid_window(hwnd) || is_hung(hwnd) {
        return;
    }
    if is_iconic(hwnd) {
        show_async(hwnd, SW_RESTORE);
    }
    // SAFETY: `SetForegroundWindow` is safe on any valid HWND.
    #[allow(unsafe_code)]
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Politely asks `hwnd` to close via `WM_CLOSE` (never kills the process).
pub fn close_window_politely(hwnd: HWND) {
    if !is_valid_window(hwnd) {
        return;
    }
    // SAFETY: `PostMessageW` is non-blocking and safe on any valid HWND.
    #[allow(unsafe_code)]
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

fn compensate_invisible_border(hwnd: HWND, desired: RECT) -> RECT {
    let win = window_rect(hwnd);
    let Some(ext) = extended_frame_bounds(hwnd) else {
        return desired;
    };
    let left_margin = ext.left - win.left;
    let top_margin = ext.top - win.top;
    let right_margin = win.right - ext.right;
    let bottom_margin = win.bottom - ext.bottom;
    RECT {
        left: desired.left - left_margin,
        top: desired.top - top_margin,
        right: desired.right + right_margin,
        bottom: desired.bottom + bottom_margin,
    }
}

fn extended_frame_bounds(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: `rect` has exact size of `RECT` expected by `DWMWA_EXTENDED_FRAME_BOUNDS`.
    #[allow(unsafe_code)]
    let res = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut rect).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    };
    res.ok().map(|()| rect)
}

fn set_pos_async(
    hwnd: HWND,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS,
) {
    // SAFETY: `SWP_ASYNCWINDOWPOS` avoids deadlocks with cross-process windows.
    #[allow(unsafe_code)]
    unsafe {
        let _ = SetWindowPos(hwnd, None, x, y, cx, cy, flags);
    }
}

fn show_async(hwnd: HWND, cmd: windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD) {
    // SAFETY: `ShowWindowAsync` posts the command without blocking on the target thread.
    #[allow(unsafe_code)]
    unsafe {
        let _ = ShowWindowAsync(hwnd, cmd);
    }
}

pub fn cursor_pos() -> Option<POINT> {
    let mut pt = POINT::default();
    // SAFETY: `pt` is a valid out-pointer for `GetCursorPos`.
    #[allow(unsafe_code)]
    unsafe { GetCursorPos(&mut pt) }.ok().map(|()| pt)
}

pub fn foreground_window() -> Option<HWND> {
    // SAFETY: `GetForegroundWindow` has no preconditions.
    #[allow(unsafe_code)]
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() { None } else { Some(hwnd) }
}

pub fn is_valid_window(hwnd: HWND) -> bool {
    // SAFETY: `IsWindow` safely validates any HWND value.
    #[allow(unsafe_code)]
    unsafe { IsWindow(Some(hwnd)) }.as_bool()
}

pub fn is_visible(hwnd: HWND) -> bool {
    // SAFETY: `IsWindowVisible` is safe on any HWND.
    #[allow(unsafe_code)]
    unsafe { IsWindowVisible(hwnd) }.as_bool()
}

pub fn is_zoomed(hwnd: HWND) -> bool {
    // SAFETY: `IsZoomed` is safe on any HWND.
    #[allow(unsafe_code)]
    unsafe { IsZoomed(hwnd) }.as_bool()
}

pub fn is_iconic(hwnd: HWND) -> bool {
    // SAFETY: `IsIconic` is safe on any HWND.
    #[allow(unsafe_code)]
    unsafe { IsIconic(hwnd) }.as_bool()
}

pub fn is_hung(hwnd: HWND) -> bool {
    // SAFETY: `IsHungAppWindow` is safe on any HWND.
    #[allow(unsafe_code)]
    unsafe { IsHungAppWindow(hwnd) }.as_bool()
}

pub fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    // SAFETY: `cloaked` matches `u32` expected by `DWMWA_CLOAKED`.
    #[allow(unsafe_code)]
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    }
    .is_ok();
    ok && cloaked != 0
}

pub fn window_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: `rect` is a valid out-pointer for `GetWindowRect`.
    #[allow(unsafe_code)]
    unsafe {
        let _ = GetWindowRect(hwnd, &mut rect);
    }
    rect
}

pub fn window_style(hwnd: HWND) -> WINDOW_STYLE {
    // SAFETY: `GetWindowLongW` with `GWL_STYLE` is safe on any HWND.
    #[allow(unsafe_code)]
    WINDOW_STYLE(unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32)
}

pub fn window_ex_style(hwnd: HWND) -> WINDOW_EX_STYLE {
    // SAFETY: `GetWindowLongW` with `GWL_EXSTYLE` is safe on any HWND.
    #[allow(unsafe_code)]
    WINDOW_EX_STYLE(unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32)
}

pub fn window_pid(hwnd: HWND) -> u32 {
    let mut pid: u32 = 0;
    // SAFETY: `pid` is a valid out-pointer for `GetWindowThreadProcessId`.
    #[allow(unsafe_code)]
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

pub fn window_owner(hwnd: HWND) -> Option<isize> {
    // SAFETY: `GetWindow(GW_OWNER)` is safe on any HWND.
    #[allow(unsafe_code)]
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) }.ok()?;
    if owner.0.is_null() {
        None
    } else {
        Some(owner.0 as isize)
    }
}

pub fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: `buf` is a valid mutable wide-char buffer.
    #[allow(unsafe_code)]
    let len = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..len])
}

pub fn window_title(hwnd: HWND) -> String {
    // SAFETY: `GetWindowTextLengthW` is safe on any HWND.
    #[allow(unsafe_code)]
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    // SAFETY: `buf` has space for `len + 1` UTF-16 code units.
    #[allow(unsafe_code)]
    let copied = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..copied])
}

/// Returns `(exe_path, is_elevated)` for `pid`. If access is denied, assumes elevated (UIPI).
fn query_process_info(pid: u32) -> (Option<PathBuf>, bool) {
    // SAFETY: `OpenProcess` with `PROCESS_QUERY_LIMITED_INFORMATION` is read-only.
    #[allow(unsafe_code)]
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return (None, true);
    };

    let mut exe_path = None;
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` holds `len` UTF-16 elements for `QueryFullProcessImageNameW`.
    #[allow(unsafe_code)]
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
    };
    if ok {
        exe_path = Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..len as usize],
        )));
    }

    let mut elevated = false;
    let mut token = windows::Win32::Foundation::HANDLE::default();
    // SAFETY: Opening the process token for `TOKEN_QUERY` only.
    #[allow(unsafe_code)]
    if unsafe { OpenProcessToken(handle, TOKEN_QUERY, &mut token) }.is_ok() {
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        // SAFETY: `elev` matches `TokenElevation` struct size.
        #[allow(unsafe_code)]
        if unsafe {
            GetTokenInformation(
                token,
                TokenElevation,
                Some((&raw mut elev).cast()),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret_len,
            )
        }
        .is_ok()
        {
            elevated = elev.TokenIsElevated != 0;
        }
        // SAFETY: Closing the token handle opened above.
        #[allow(unsafe_code)]
        unsafe {
            let _ = CloseHandle(token);
        }
    } else {
        elevated = true;
    }

    // SAFETY: Closing the process handle opened above.
    #[allow(unsafe_code)]
    unsafe {
        let _ = CloseHandle(handle);
    }

    (exe_path, elevated)
}
