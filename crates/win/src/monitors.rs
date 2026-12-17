//! Monitor enumeration, DPI scaling, and logical ↔ physical coordinate conversion.

#![cfg(windows)]

use coquille_model::{Insets, OutputId, OutputInfo, OutputRole, Rect, Size};
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::{LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW,
    MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows::core::BOOL;

/// A physical Windows monitor mapped to a coquille `OutputId` and `OutputRole`.
#[derive(Debug, Clone)]
pub struct MonitorDesc {
    pub id: OutputId,
    pub role: OutputRole,
    pub hmonitor: isize,
    pub device_name: String,
    /// Full monitor rectangle in physical pixels.
    pub monitor_rect: RECT,
    /// Work area (excluding taskbar and AppBars) in physical pixels.
    pub work_rect: RECT,
    /// DPI scale factor (`dpi / 96.0`).
    pub scale: f64,
}

impl MonitorDesc {
    pub fn logical_size(&self) -> Size {
        let w = ((self.monitor_rect.right - self.monitor_rect.left) as f64 / self.scale).round();
        let h = ((self.monitor_rect.bottom - self.monitor_rect.top) as f64 / self.scale).round();
        Size::new(w.max(1.0) as i32, h.max(1.0) as i32)
    }

    pub fn reserved_insets(&self) -> Insets {
        let to_logical = |px: i32| ((px.max(0) as f64) / self.scale).round() as i32;
        Insets {
            left: to_logical(self.work_rect.left - self.monitor_rect.left),
            right: to_logical(self.monitor_rect.right - self.work_rect.right),
            top: to_logical(self.work_rect.top - self.monitor_rect.top),
            bottom: to_logical(self.monitor_rect.bottom - self.work_rect.bottom),
        }
    }

    pub fn to_output_info(&self) -> OutputInfo {
        let mut info = OutputInfo::new(self.id, self.role, self.logical_size());
        info.reserved = self.reserved_insets();
        info
    }

    /// Converts a logical rectangle relative to this monitor into physical screen coordinates.
    pub fn logical_to_physical(&self, rect: Rect) -> RECT {
        let x = self.monitor_rect.left + (rect.x as f64 * self.scale).round() as i32;
        let y = self.monitor_rect.top + (rect.y as f64 * self.scale).round() as i32;
        let w = (rect.w as f64 * self.scale).round() as i32;
        let h = (rect.h as f64 * self.scale).round() as i32;
        RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }

    /// Converts a physical width/height into logical `Size` on this monitor.
    pub fn physical_size_to_logical(&self, rect: RECT) -> Size {
        let w = ((rect.right - rect.left) as f64 / self.scale).round() as i32;
        let h = ((rect.bottom - rect.top) as f64 / self.scale).round() as i32;
        Size::new(w.max(1), h.max(1))
    }
}

/// Enables Per-Monitor DPI Awareness v2 so all Win32 coordinates are physical pixels.
pub fn enable_per_monitor_dpi_v2() {
    // SAFETY: Standard Win32 process-wide DPI awareness setup called once at startup.
    #[allow(unsafe_code)]
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

struct RawMonitor {
    hmonitor: isize,
    device_name: String,
    monitor_rect: RECT,
    work_rect: RECT,
    scale: f64,
}

/// Enumerates all active monitors and assigns `Left` / `Center` / `Right` roles
/// using the same rule as Linux: widest monitor is `Center`, others are `Left`
/// or `Right` by horizontal center.
pub fn enumerate_monitors() -> Vec<MonitorDesc> {
    let mut raw: Vec<RawMonitor> = Vec::new();
    // SAFETY: `raw` lives for the duration of the synchronous `EnumDisplayMonitors` call.
    #[allow(unsafe_code)]
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(enum_proc), LPARAM((&raw mut raw) as isize));
    }

    if raw.is_empty() {
        return Vec::new();
    }

    // Widest monitor becomes Center (or the lone monitor if there is only one).
    let center_idx = raw
        .iter()
        .enumerate()
        .max_by_key(|(_, m)| m.monitor_rect.right - m.monitor_rect.left)
        .map(|(i, _)| i)
        .unwrap_or(0);
    let center_mid_x = (raw[center_idx].monitor_rect.left + raw[center_idx].monitor_rect.right) / 2;

    let mut monitors: Vec<MonitorDesc> = raw
        .into_iter()
        .enumerate()
        .map(|(idx, m)| {
            let role = if idx == center_idx {
                OutputRole::Center
            } else {
                let mid_x = (m.monitor_rect.left + m.monitor_rect.right) / 2;
                if mid_x < center_mid_x {
                    OutputRole::Left
                } else {
                    OutputRole::Right
                }
            };
            MonitorDesc {
                id: OutputId((idx + 1) as u32),
                role,
                hmonitor: m.hmonitor,
                device_name: m.device_name,
                monitor_rect: m.monitor_rect,
                work_rect: m.work_rect,
                scale: m.scale,
            }
        })
        .collect();

    // Stable order: Left, Center, Right.
    monitors.sort_by_key(|m| m.role);
    for (idx, m) in monitors.iter_mut().enumerate() {
        m.id = OutputId((idx + 1) as u32);
    }
    monitors
}

/// Refreshes `work_rect` and `monitor_rect` on existing monitors (e.g. after AppBar registration).
pub fn refresh_work_areas(monitors: &mut [MonitorDesc]) {
    for m in monitors {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `info.monitorInfo.cbSize` is initialized and `m.hmonitor` is a valid HMONITOR.
        #[allow(unsafe_code)]
        let ok = unsafe {
            GetMonitorInfoW(
                HMONITOR(m.hmonitor as *mut _),
                (&raw mut info.monitorInfo).cast(),
            )
            .as_bool()
        };
        if ok {
            m.monitor_rect = info.monitorInfo.rcMonitor;
            m.work_rect = info.monitorInfo.rcWork;
        }
    }
}

/// Finds the `OutputId` containing the given physical screen point.
pub fn output_for_point(monitors: &[MonitorDesc], pt: POINT) -> Option<OutputId> {
    // SAFETY: `MonitorFromPoint` is safe with any `POINT`.
    #[allow(unsafe_code)]
    let hmon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    let raw = hmon.0 as isize;
    monitors
        .iter()
        .find(|m| m.hmonitor == raw)
        .or_else(|| monitors.first())
        .map(|m| m.id)
}

/// Finds the `OutputId` currently hosting `hwnd`.
pub fn output_for_window(monitors: &[MonitorDesc], hwnd: HWND) -> Option<OutputId> {
    // SAFETY: `MonitorFromWindow` safely handles any HWND and falls back to nearest monitor.
    #[allow(unsafe_code)]
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let raw = hmon.0 as isize;
    monitors
        .iter()
        .find(|m| m.hmonitor == raw)
        .or_else(|| monitors.first())
        .map(|m| m.id)
}

#[allow(unsafe_code)]
unsafe extern "system" fn enum_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    // SAFETY: `lparam` points to the `Vec<RawMonitor>` stack variable in `enumerate_monitors`.
    let list = unsafe { &mut *(lparam.0 as *mut Vec<RawMonitor>) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a stack `MONITORINFOEXW` whose `cbSize` is initialized to its full size.
    let ok = unsafe { GetMonitorInfoW(hmonitor, (&raw mut info).cast()).as_bool() };
    if !ok {
        return BOOL(1);
    }

    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    // SAFETY: `hmonitor` comes from the enumeration callback and both out-pointers are live stack locals.
    let _ = unsafe { GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
    let scale = (dpi_x.max(96) as f64) / 96.0;

    let name_len = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    let device_name = String::from_utf16_lossy(&info.szDevice[..name_len]);

    list.push(RawMonitor {
        hmonitor: hmonitor.0 as isize,
        device_name,
        monitor_rect: info.monitorInfo.rcMonitor,
        work_rect: info.monitorInfo.rcWork,
        scale,
    });
    BOOL(1)
}
