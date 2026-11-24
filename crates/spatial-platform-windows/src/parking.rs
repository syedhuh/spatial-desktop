//! Virtual Display (`IddCx` VDD) Monitor 2 detection and off-viewport coordinate parking (`P4-02`).

use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsZoomed, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SW_RESTORE,
};

use crate::journal::ParkedWindowRecord;

const MONITORINFOF_PRIMARY_FLAG: u32 = 1;

/// Metadata for an active Windows display monitor (physical or Virtual Display Adapter).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    pub device_name: String,
    /// Full display bounds `[left, top, right, bottom]` in Win32 virtual screen coordinates.
    pub monitor_rect: [i32; 4],
    /// Taskbar-free work area `[left, top, right, bottom]`.
    pub work_rect: [i32; 4],
    pub is_primary: bool,
}

impl MonitorInfo {
    pub fn width(&self) -> i32 {
        (self.monitor_rect[2] - self.monitor_rect[0]).max(1)
    }

    pub fn height(&self) -> i32 {
        (self.monitor_rect[3] - self.monitor_rect[1]).max(1)
    }

    pub fn area(&self) -> i64 {
        (self.width() as i64) * (self.height() as i64)
    }
}

/// Policy controlling how live desktop windows are moved out of the 3D viewport's way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParkingPreference {
    /// Use a 2nd / Virtual Display (`IddCx`) if present; otherwise park just past the primary edge.
    #[default]
    Auto,
    /// Park only when a non-primary monitor exists; otherwise keep windows at their current positions.
    VirtualDisplayOnly,
    /// Force zero-driver off-viewport coordinate parking past the rightmost display edge.
    OffViewport,
    /// Leave native windows at their current desktop positions (no relocation).
    Disabled,
}

/// Resolved destination where hosted spatial windows are parked while running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveParkingTarget {
    VirtualDisplay(MonitorInfo),
    OffViewport { origin_x: i32, origin_y: i32 },
    Disabled,
}

impl ActiveParkingTarget {
    /// Human-readable one-line description for startup telemetry and debugging.
    pub fn describe(&self) -> String {
        match self {
            Self::VirtualDisplay(mon) => format!(
                "Virtual/Secondary Display '{}' ({}x{} at [{}, {}])",
                mon.device_name,
                mon.width(),
                mon.height(),
                mon.monitor_rect[0],
                mon.monitor_rect[1]
            ),
            Self::OffViewport { origin_x, origin_y } => {
                format!("Off-Viewport Fallback (x={origin_x}, y={origin_y})")
            }
            Self::Disabled => "Disabled (windows stay in place)".to_string(),
        }
    }
}

unsafe extern "system" fn monitor_enum_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = &mut *(lparam.0 as *mut Vec<MonitorInfo>);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    let ok = GetMonitorInfoW(
        hmonitor,
        &mut info as *mut MONITORINFOEXW as *mut MONITORINFO,
    )
    .as_bool();
    if ok {
        let end = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let device_name = String::from_utf16_lossy(&info.szDevice[..end]);
        let r = info.monitorInfo.rcMonitor;
        let w = info.monitorInfo.rcWork;
        out.push(MonitorInfo {
            device_name,
            monitor_rect: [r.left, r.top, r.right, r.bottom],
            work_rect: [w.left, w.top, w.right, w.bottom],
            is_primary: (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY_FLAG) != 0,
        });
    }
    BOOL(1)
}

/// Enumerates all attached Win32 displays via `EnumDisplayMonitors`.
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut monitors = Vec::new();
    let ptr = &mut monitors as *mut Vec<MonitorInfo> as isize;
    unsafe {
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(monitor_enum_proc), LPARAM(ptr));
    }
    monitors
}

/// Resolves the active parking strategy given connected monitors and user preference.
pub fn resolve_parking_target(
    monitors: &[MonitorInfo],
    pref: ParkingPreference,
) -> ActiveParkingTarget {
    if pref == ParkingPreference::Disabled {
        return ActiveParkingTarget::Disabled;
    }

    let secondary = monitors
        .iter()
        .filter(|m| !m.is_primary)
        .max_by_key(|m| m.area())
        .cloned();

    match pref {
        ParkingPreference::Disabled => ActiveParkingTarget::Disabled,
        ParkingPreference::VirtualDisplayOnly => match secondary {
            Some(mon) => ActiveParkingTarget::VirtualDisplay(mon),
            None => ActiveParkingTarget::Disabled,
        },
        ParkingPreference::Auto => {
            if let Some(mon) = secondary {
                return ActiveParkingTarget::VirtualDisplay(mon);
            }
            resolve_off_viewport(monitors)
        }
        ParkingPreference::OffViewport => resolve_off_viewport(monitors),
    }
}

fn resolve_off_viewport(monitors: &[MonitorInfo]) -> ActiveParkingTarget {
    let max_right = monitors
        .iter()
        .map(|m| m.monitor_rect[2])
        .max()
        .unwrap_or(1920);
    let primary_top = monitors
        .iter()
        .find(|m| m.is_primary)
        .map(|m| m.monitor_rect[1])
        .unwrap_or(0);
    ActiveParkingTarget::OffViewport {
        origin_x: max_right + 80,
        origin_y: primary_top,
    }
}

/// Returns the primary monitor's work-area rect `[left, top, right, bottom]`, defaulting to `[0, 0, 1920, 1040]`.
pub fn primary_work_rect(monitors: &[MonitorInfo]) -> [i32; 4] {
    monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
        .map(|m| m.work_rect)
        .unwrap_or([0, 0, 1920, 1040])
}

/// Ensures a window restore rect is safely located on the primary work area if it was previously
/// stranded on a Virtual Display monitor (so closing Spatial Desktop always brings it back).
pub fn sanitize_restore_rect(
    rect: [i32; 4],
    parking_target: &ActiveParkingTarget,
    primary_work: [i32; 4],
) -> [i32; 4] {
    let w = (rect[2] - rect[0]).max(160);
    let h = (rect[3] - rect[1]).max(100);
    let [pl, pt, pr, pb] = primary_work;
    let pw = (pr - pl).max(320);
    let ph = (pb - pt).max(240);

    if let ActiveParkingTarget::VirtualDisplay(mon) = parking_target {
        let [ml, mt, mr, mb] = mon.monitor_rect;
        if rect[0] >= ml && rect[0] < mr && rect[1] >= mt && rect[1] < mb {
            let safe_w = w.min((pw - 80).max(320));
            let safe_h = h.min((ph - 80).max(240));
            let left = pl + 60;
            let top = pt + 50;
            return [left, top, left + safe_w, top + safe_h];
        }
    }
    [rect[0], rect[1], rect[0] + w, rect[1] + h]
}

/// Captures a window's current screen geometry and maximized flag before relocating it.
pub fn snapshot_window_record(
    hwnd: isize,
    title: &str,
    parking_target: &ActiveParkingTarget,
    primary_work: [i32; 4],
) -> Result<ParkedWindowRecord, String> {
    let h = HWND(hwnd);
    let mut rect = RECT::default();
    unsafe { GetWindowRect(h, &mut rect) }
        .map_err(|e| format!("GetWindowRect(HWND={hwnd}): {e}"))?;
    let was_maximized = unsafe { IsZoomed(h).as_bool() };
    let sanitized = sanitize_restore_rect(
        [rect.left, rect.top, rect.right, rect.bottom],
        parking_target,
        primary_work,
    );
    Ok(ParkedWindowRecord {
        hwnd,
        orig_left: sanitized[0],
        orig_top: sanitized[1],
        orig_width: (sanitized[2] - sanitized[0]).max(160),
        orig_height: (sanitized[3] - sanitized[1]).max(100),
        was_maximized,
        title: title.to_string(),
    })
}

/// Computes the target `(x, y)` coordinates where slot `slot_index` should be parked.
pub fn compute_parked_origin(
    target: &ActiveParkingTarget,
    slot_index: usize,
    win_w: i32,
    win_h: i32,
) -> Option<(i32, i32)> {
    match target {
        ActiveParkingTarget::Disabled => None,
        ActiveParkingTarget::VirtualDisplay(mon) => {
            let [wl, wt, wr, wb] = mon.work_rect;
            let step = ((slot_index % 6) as i32) * 28;
            let max_x = (wr - win_w).max(wl);
            let max_y = (wb - win_h).max(wt);
            Some(((wl + step).min(max_x), (wt + step).min(max_y)))
        }
        ActiveParkingTarget::OffViewport { origin_x, origin_y } => {
            Some((*origin_x, *origin_y + ((slot_index % 8) as i32) * 24))
        }
    }
}

/// Moves a Win32 window to `target` without activating it (`SWP_NOACTIVATE`), keeping WGC live.
pub fn park_window_hwnd(
    hwnd: isize,
    target: &ActiveParkingTarget,
    slot_index: usize,
    win_size: [u32; 2],
) -> Result<bool, String> {
    let Some((x, y)) = compute_parked_origin(target, slot_index, win_size[0] as i32, win_size[1] as i32) else {
        return Ok(false);
    };
    let h = HWND(hwnd);
    let was_zoomed = unsafe { IsZoomed(h).as_bool() };
    if was_zoomed {
        unsafe {
            let _ = ShowWindow(h, SW_RESTORE);
        }
    }

    let (flags, w, height) = match (was_zoomed, target) {
        (true, ActiveParkingTarget::VirtualDisplay(mon)) => {
            let fit_w = (mon.work_rect[2] - mon.work_rect[0])
                .min(win_size[0] as i32)
                .max(640);
            let fit_h = (mon.work_rect[3] - mon.work_rect[1])
                .min(win_size[1] as i32)
                .max(400);
            (SWP_NOZORDER | SWP_NOACTIVATE, fit_w, fit_h)
        }
        _ => (SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE, 0, 0),
    };

    unsafe {
        SetWindowPos(
            h,
            HWND::default(),
            x,
            y,
            w,
            height,
            flags,
        )
    }
    .map_err(|e| format!("SetWindowPos(park HWND={hwnd}): {e}"))?;
    Ok(true)
}

/// Clamps a requested resize `(width_px, height_px)` and shifts origin `(x, y)` so the window
/// stays strictly inside `work_rect` (`[left, top, right, bottom]`).
pub fn clamp_resize_rect_to_work_area(
    cur_origin: (i32, i32),
    req_size: [u32; 2],
    work_rect: [i32; 4],
) -> (i32, i32, i32, i32) {
    let [wl, wt, wr, wb] = work_rect;
    let work_w = (wr - wl).max(320);
    let work_h = (wb - wt).max(220);
    let w = (req_size[0].clamp(320, 3840) as i32).min(work_w);
    let h = (req_size[1].clamp(220, 2160) as i32).min(work_h);
    let max_x = (wr - w).max(wl);
    let max_y = (wb - h).max(wt);
    let x = cur_origin.0.clamp(wl, max_x);
    let y = cur_origin.1.clamp(wt, max_y);
    (x, y, w, h)
}

/// Resizes an OS window's outer pixel dimensions inside spatial space without disturbing
/// z-order or focus. Keeps maximized windows restorable and bounds resizes inside the Virtual
/// Display work area when hosted on Monitor 2.
pub fn resize_window_hwnd(
    hwnd: isize,
    width_px: u32,
    height_px: u32,
    parking_target: &ActiveParkingTarget,
) -> Result<(), String> {
    let h = HWND(hwnd);
    if unsafe { IsZoomed(h).as_bool() } {
        unsafe {
            let _ = ShowWindow(h, SW_RESTORE);
        }
    }

    if let ActiveParkingTarget::VirtualDisplay(mon) = parking_target {
        let mut rect = RECT::default();
        let cur_origin = if unsafe { GetWindowRect(h, &mut rect).is_ok() } {
            (rect.left, rect.top)
        } else {
            (mon.work_rect[0], mon.work_rect[1])
        };
        let (x, y, w, height) =
            clamp_resize_rect_to_work_area(cur_origin, [width_px, height_px], mon.work_rect);
        unsafe {
            SetWindowPos(
                h,
                HWND::default(),
                x,
                y,
                w,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
        .map_err(|e| format!("SetWindowPos(resize VDD HWND={hwnd}): {e}"))
    } else {
        unsafe {
            SetWindowPos(
                h,
                HWND::default(),
                0,
                0,
                width_px.max(320) as i32,
                height_px.max(220) as i32,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
        .map_err(|e| format!("SetWindowPos(resize HWND={hwnd}): {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(name: &str, left: i32, right: i32, primary: bool) -> MonitorInfo {
        MonitorInfo {
            device_name: name.to_string(),
            monitor_rect: [left, 0, right, 1080],
            work_rect: [left, 0, right, 1040],
            is_primary: primary,
        }
    }

    #[test]
    fn resolve_parking_target_prefers_virtual_display_and_falls_back_cleanly() {
        let single = vec![mon(r"\\.\DISPLAY1", 0, 1920, true)];
        let dual = vec![
            mon(r"\\.\DISPLAY1", 0, 1920, true),
            mon(r"\\.\DISPLAY2", 1920, 4480, false),
        ];

        assert_eq!(
            resolve_parking_target(&dual, ParkingPreference::Auto),
            ActiveParkingTarget::VirtualDisplay(dual[1].clone())
        );
        assert_eq!(
            resolve_parking_target(&single, ParkingPreference::Auto),
            ActiveParkingTarget::OffViewport {
                origin_x: 2000,
                origin_y: 0
            }
        );
        assert_eq!(
            resolve_parking_target(&single, ParkingPreference::VirtualDisplayOnly),
            ActiveParkingTarget::Disabled
        );
        assert_eq!(
            resolve_parking_target(&dual, ParkingPreference::OffViewport),
            ActiveParkingTarget::OffViewport {
                origin_x: 4560,
                origin_y: 0
            }
        );
        assert_eq!(
            resolve_parking_target(&dual, ParkingPreference::Disabled),
            ActiveParkingTarget::Disabled
        );
    }

    #[test]
    fn compute_parked_origin_stays_bounded_within_target() {
        let vdd = ActiveParkingTarget::VirtualDisplay(mon(r"\\.\DISPLAY2", 1920, 3840, false));
        let (x0, y0) = compute_parked_origin(&vdd, 0, 1280, 720).unwrap();
        let (x2, y2) = compute_parked_origin(&vdd, 2, 1280, 720).unwrap();
        assert_eq!((x0, y0), (1920, 0));
        assert_eq!((x2, y2), (1920 + 56, 56));

        let off = ActiveParkingTarget::OffViewport {
            origin_x: 2000,
            origin_y: 0,
        };
        assert_eq!(compute_parked_origin(&off, 1, 1280, 720), Some((2000, 24)));
        assert_eq!(
            compute_parked_origin(&ActiveParkingTarget::Disabled, 0, 1280, 720),
            None
        );
    }

    #[test]
    fn sanitize_restore_origin_pulls_stranded_vdd_window_to_primary() {
        let vdd = ActiveParkingTarget::VirtualDisplay(mon(r"\\.\DISPLAY2", 1920, 3840, false));
        let primary_work = [0, 0, 1920, 1032];

        // Window stranded on Virtual Display -> pulled cleanly inside primary work area.
        let rescued = sanitize_restore_rect([1920, 0, 3200, 720], &vdd, primary_work);
        assert!(rescued[0] >= 0 && rescued[0] < 1920);
        assert!(rescued[1] >= 0 && rescued[1] < 1032);
        assert_eq!(rescued[2] - rescued[0], 1280);

        // Window already on Primary -> preserves original coordinates.
        let preserved = sanitize_restore_rect([120, 80, 1120, 780], &vdd, primary_work);
        assert_eq!(preserved, [120, 80, 1120, 780]);
    }

    #[test]
    fn clamp_resize_rect_keeps_window_inside_virtual_display_work_area() {
        let work = [1920, -1080, 3840, -48]; // 1920x1032 Monitor 2

        // Oversized request is capped to Monitor 2 work area bounds.
        assert_eq!(
            clamp_resize_rect_to_work_area((1920, -1080), [2500, 1400], work),
            (1920, -1080, 1920, 1032)
        );

        // Overflowing right/bottom shifts origin back inside Monitor 2 cleanly.
        assert_eq!(
            clamp_resize_rect_to_work_area((3100, -400), [1200, 700], work),
            (2640, -748, 1200, 700)
        );

        // Undersized request obeys minimum 320x220 safety floor.
        assert_eq!(
            clamp_resize_rect_to_work_area((2000, -900), [80, 50], work),
            (2000, -900, 320, 220)
        );
    }
}
