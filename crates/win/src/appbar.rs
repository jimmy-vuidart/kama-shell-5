//! Pure Win32 mock side bars registered as Windows AppBars (§3.1 & §5.2).
//!
//! Each screen gets one 48 logical px AppBar so Explorer updates `rcWork`
//! accordingly and sends `ABN_FULLSCREENAPP` when a fullscreen game takes over.

#![cfg(windows)]

use crate::monitors::MonitorDesc;
use coquille_model::{OutputId, OutputRole};
use std::cell::RefCell;
use tracing::{info, warn};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    ABE_LEFT, ABE_RIGHT, ABM_ACTIVATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS,
    ABM_WINDOWPOSCHANGED, ABN_FULLSCREENAPP, ABN_POSCHANGED, APPBARDATA, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
    GetWindowLongPtrW, HWND_TOPMOST, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_ACTIVATE, WM_APP,
    WM_PAINT, WM_WINDOWPOSCHANGED, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

const APPBAR_CLASS: PCWSTR = w!("coquille_win_appbar");
const WM_APPBAR_CALLBACK: u32 = WM_APP + 1;
const BAR_LOGICAL_WIDTH: i32 = 48;

/// Callback notification sent from an AppBar's window procedure to the manager.
#[derive(Debug, Clone, Copy)]
pub enum AppBarEvent {
    PosChanged(OutputId),
    FullscreenApp { output: OutputId, entering: bool },
}

thread_local! {
    static PENDING_EVENTS: RefCell<Vec<AppBarEvent>> = const { RefCell::new(Vec::new()) };
}

/// Drains all AppBar notifications accumulated on the Win32 message-pump thread.
pub fn take_events() -> Vec<AppBarEvent> {
    PENDING_EVENTS.with(|q| std::mem::take(&mut *q.borrow_mut()))
}

struct BarMeta {
    output: OutputId,
    edge: u32,
    width_px: i32,
    monitor_rect: RECT,
}

/// A registered AppBar window on one monitor. Automatically unregisters on `Drop`.
pub struct MockAppBar {
    pub output: OutputId,
    pub hwnd: HWND,
    /// Heap allocation owned until `Drop` clears `GWLP_USERDATA` and destroys `hwnd`.
    /// Stored as a raw pointer rather than `Box` so re-entrant reads from
    /// `appbar_wndproc` during Win32 calls never alias a live unique `Box` tag.
    meta: *mut BarMeta,
    registered: bool,
}

impl MockAppBar {
    /// Creates and registers one mock AppBar on `monitor`.
    pub fn create(monitor: &MonitorDesc) -> Result<Self, String> {
        register_class_once()?;

        let edge = match monitor.role {
            OutputRole::Right => ABE_RIGHT,
            OutputRole::Left | OutputRole::Center => ABE_LEFT,
        };
        let width_px = (BAR_LOGICAL_WIDTH as f64 * monitor.scale).round() as i32;

        // SAFETY: `GetModuleHandleW(None)` returns the current process HINSTANCE.
        #[allow(unsafe_code)]
        let hinstance =
            unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandleW: {e}"))?;

        let x = if edge == ABE_RIGHT {
            monitor.monitor_rect.right - width_px
        } else {
            monitor.monitor_rect.left
        };
        let y = monitor.monitor_rect.top;
        let h = monitor.monitor_rect.bottom - monitor.monitor_rect.top;

        // SAFETY: `APPBAR_CLASS` was registered above; parameters are valid Win32 window args.
        #[allow(unsafe_code)]
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                APPBAR_CLASS,
                w!("coquille-bar"),
                WS_POPUP | WS_VISIBLE,
                x,
                y,
                width_px,
                h,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW(AppBar): {e}"))?;

        let meta = Box::into_raw(Box::new(BarMeta {
            output: monitor.id,
            edge,
            width_px,
            monitor_rect: monitor.monitor_rect,
        }));
        // SAFETY: `meta` stays valid and immutable until `Drop` clears `GWLP_USERDATA`
        // and destroys `hwnd`. Nothing between here and returning `Ok(bar)` can fail.
        #[allow(unsafe_code)]
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, meta as isize);
        }

        let mut bar = Self {
            output: monitor.id,
            hwnd,
            meta,
            registered: false,
        };
        bar.register();
        bar.apply_position();
        Ok(bar)
    }

    fn register(&mut self) {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            uCallbackMessage: WM_APPBAR_CALLBACK,
            ..Default::default()
        };
        // SAFETY: `abd.cbSize` is set and `self.hwnd` is a live window on this thread.
        #[allow(unsafe_code)]
        let ok = unsafe { SHAppBarMessage(ABM_NEW, &mut abd) } != 0;
        self.registered = ok;
        if ok {
            // SAFETY: `self.meta` is immutable and valid for the lifetime of `self`.
            #[allow(unsafe_code)]
            let meta = unsafe { &*self.meta };
            info!(
                output = ?self.output,
                hwnd = ?self.hwnd.0,
                edge = meta.edge,
                width_px = meta.width_px,
                "AppBar registered"
            );
        } else {
            warn!(output = ?self.output, "SHAppBarMessage(ABM_NEW) returned 0");
        }
    }

    /// Negotiates (`ABM_QUERYPOS`) and commits (`ABM_SETPOS`) this AppBar's band.
    pub fn apply_position(&self) {
        if !self.registered {
            return;
        }
        // SAFETY: `self.meta` is immutable and valid for the lifetime of `self`.
        #[allow(unsafe_code)]
        let meta = unsafe { &*self.meta };
        apply_bar_pos(self.hwnd, meta);
    }

    /// Shows or hides the bar (e.g. when a fullscreen game anchors this monitor).
    pub fn set_visible(&self, visible: bool) {
        let cmd = if visible { SW_SHOWNOACTIVATE } else { SW_HIDE };
        // SAFETY: `self.hwnd` is a live window owned by this thread.
        #[allow(unsafe_code)]
        unsafe {
            let _ = ShowWindow(self.hwnd, cmd);
        }
    }
}

impl Drop for MockAppBar {
    fn drop(&mut self) {
        if self.registered {
            let mut abd = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                hWnd: self.hwnd,
                ..Default::default()
            };
            // SAFETY: Unregistering our own live AppBar before destroying its HWND.
            #[allow(unsafe_code)]
            unsafe {
                SHAppBarMessage(ABM_REMOVE, &mut abd);
            }
            self.registered = false;
        }
        // SAFETY: Clear user data pointer and destroy `hwnd` before reclaiming
        // `self.meta` so `appbar_wndproc` can never dereference freed memory.
        #[allow(unsafe_code)]
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            drop(Box::from_raw(self.meta));
        }
    }
}

fn apply_bar_pos(hwnd: HWND, meta: &BarMeta) {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uEdge: meta.edge,
        rc: meta.monitor_rect,
        ..Default::default()
    };

    // SAFETY: Standard Win32 AppBar negotiation sequence (`ABM_QUERYPOS` -> adjust -> `ABM_SETPOS`).
    #[allow(unsafe_code)]
    unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        if meta.edge == ABE_LEFT {
            abd.rc.right = abd.rc.left + meta.width_px;
        } else {
            abd.rc.left = abd.rc.right - meta.width_px;
        }
        SHAppBarMessage(ABM_SETPOS, &mut abd);

        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            abd.rc.left,
            abd.rc.top,
            abd.rc.right - abd.rc.left,
            abd.rc.bottom - abd.rc.top,
            SWP_NOACTIVATE,
        );
    }
}

fn register_class_once() -> Result<(), String> {
    use std::sync::OnceLock;
    static REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();
    REGISTERED
        .get_or_init(|| {
            // SAFETY: `GetModuleHandleW(None)` returns current process module.
            #[allow(unsafe_code)]
            let hinstance =
                unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandleW: {e}"))?;
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(appbar_wndproc),
                hInstance: hinstance.into(),
                lpszClassName: APPBAR_CLASS,
                ..Default::default()
            };
            // SAFETY: `wc` is valid and `APPBAR_CLASS` is a static wide string.
            #[allow(unsafe_code)]
            let atom = unsafe { RegisterClassW(&wc) };
            if atom == 0 {
                return Err("RegisterClassW(coquille_win_appbar) failed".to_owned());
            }
            Ok(())
        })
        .clone()
}

#[allow(unsafe_code)]
unsafe extern "system" fn appbar_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APPBAR_CALLBACK => {
            // SAFETY: `hwnd` is the AppBar window this procedure was registered for; reading its user data has no other precondition.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const BarMeta;
            if !ptr.is_null() {
                // SAFETY: non-null `GWLP_USERDATA` is the `Box<BarMeta>` set at creation; `Drop` clears it before freeing the box, so it is live here.
                let meta = unsafe { &*ptr };
                match wparam.0 as u32 {
                    ABN_POSCHANGED => {
                        apply_bar_pos(hwnd, meta);
                        PENDING_EVENTS
                            .with(|q| q.borrow_mut().push(AppBarEvent::PosChanged(meta.output)));
                    }
                    ABN_FULLSCREENAPP => {
                        let entering = lparam.0 != 0;
                        let cmd = if entering { SW_HIDE } else { SW_SHOWNOACTIVATE };
                        // SAFETY: `hwnd` is a live window owned by this thread.
                        let _ = unsafe { ShowWindow(hwnd, cmd) };
                        PENDING_EVENTS.with(|q| {
                            q.borrow_mut().push(AppBarEvent::FullscreenApp {
                                output: meta.output,
                                entering,
                            });
                        });
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let mut abd = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                hWnd: hwnd,
                ..Default::default()
            };
            // SAFETY: `abd` is a fully initialized `APPBARDATA` with its `cbSize` set.
            unsafe {
                SHAppBarMessage(ABM_ACTIVATE, &mut abd);
            }
            // SAFETY: default processing of a message received for this live window.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_WINDOWPOSCHANGED => {
            let mut abd = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                hWnd: hwnd,
                ..Default::default()
            };
            // SAFETY: `abd` is a fully initialized `APPBARDATA`; `hwnd` is a live window owned by this thread.
            unsafe {
                SHAppBarMessage(ABM_WINDOWPOSCHANGED, &mut abd);
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: `ps` is a stack `PAINTSTRUCT` filled by `BeginPaint` for this window during `WM_PAINT`.
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            // Dark smoked-glass placeholder color (#181820).
            // SAFETY: creates a GDI brush deleted below in the same message.
            let brush = unsafe { CreateSolidBrush(COLORREF(0x0020_1818)) };
            // SAFETY: `hdc` and `ps` come from the matching `BeginPaint` above; the brush is deleted once used.
            unsafe {
                FillRect(hdc, &ps.rcPaint, brush);
                let _ = DeleteObject(brush.into());
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        // SAFETY: default processing of a message received for this live window.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
