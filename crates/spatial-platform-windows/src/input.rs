//! Coordinate-mapped Win32 native pointer and keyboard input routing (`P4-03`).

use spatial_core::{MouseButton, WindowSurfaceHit};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, VK_CONTROL, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ChildWindowFromPointEx, GetCursorPos, GetSystemMetrics, GetWindowRect, PostMessageW,
    SetCursorPos, SetForegroundWindow, CWP_SKIPDISABLED, CWP_SKIPINVISIBLE, CWP_SKIPTRANSPARENT,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WM_CHAR,
    WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN,
    WM_XBUTTONUP,
};

use crate::parking::ActiveParkingTarget;

const MK_LBUTTON: usize = 0x0001;
const MK_RBUTTON: usize = 0x0002;
const MK_SHIFT: usize = 0x0004;
const MK_CONTROL: usize = 0x0008;
const MK_MBUTTON: usize = 0x0010;
const MK_XBUTTON1: usize = 0x0020;
const MK_XBUTTON2: usize = 0x0040;
const XBUTTON1_VAL: u16 = 0x0001;
const XBUTTON2_VAL: u16 = 0x0002;
const WHEEL_DELTA: i32 = 120;

/// Policy selecting how OS pointer events are injected into hosted Win32 windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputRoutingPreference {
    /// Use hardware `SendInput` when the window resides on an attached Virtual/Secondary display,
    /// and `ChildWindowFromPointEx` + `PostMessageW` when parked off-viewport.
    #[default]
    Auto,
    /// Always route via `PostMessageW` to the hit child HWND without touching the OS cursor.
    PostMessageOnly,
    /// Force `SendInput` whenever the mapped coordinate lies inside the Win32 virtual screen.
    SendInputOnly,
}

impl InputRoutingPreference {
    /// Human-readable label for startup banner logging.
    pub fn describe(&self) -> &'static str {
        match self {
            Self::Auto => "Auto (SendInput on VDD / Child-HWND PostMessage off-viewport)",
            Self::PostMessageOnly => "PostMessageOnly (child-HWND coordinates, cursor untouched)",
            Self::SendInputOnly => "SendInputOnly (virtual desktop cursor injection)",
        }
    }
}

/// Queries visual DWM frame bounds (matching WGC capture texture dimensions), falling back to `GetWindowRect`.
pub fn query_visual_window_bounds(hwnd: isize) -> Result<[i32; 4], String> {
    let h = HWND(hwnd);
    let mut rect = RECT::default();
    let dwm_res = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if dwm_res.is_ok() && rect.right > rect.left && rect.bottom > rect.top {
        return Ok([rect.left, rect.top, rect.right, rect.bottom]);
    }
    unsafe { GetWindowRect(h, &mut rect) }
        .map_err(|e| format!("GetWindowRect(HWND={hwnd}): {e}"))?;
    Ok([rect.left, rect.top, rect.right, rect.bottom])
}

/// Maps normalized `(u, v)` in `[0, 1]^2` onto Win32 screen coordinates inside `[left, top, right, bottom]`.
#[inline]
pub fn map_uv_to_screen_coords(bounds: [i32; 4], u: f32, v: f32) -> (i32, i32) {
    let w = (bounds[2] - bounds[0]).max(1) as f32;
    let h = (bounds[3] - bounds[1]).max(1) as f32;
    let sx = bounds[0] + (u.clamp(0.0, 1.0) * (w - 1.0)).round() as i32;
    let sy = bounds[1] + (v.clamp(0.0, 1.0) * (h - 1.0)).round() as i32;
    (sx, sy)
}

/// Returns the combined Win32 virtual desktop bounds `[left, top, right, bottom]`.
pub fn query_virtual_screen_rect() -> [i32; 4] {
    let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let w = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let h = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);
    [left, top, left + w, top + h]
}

/// Returns `true` if `(x, y)` lies strictly inside `[left, top, right, bottom)`.
#[inline]
pub fn is_point_in_rect(x: i32, y: i32, rect: [i32; 4]) -> bool {
    x >= rect[0] && x < rect[2] && y >= rect[1] && y < rect[3]
}

/// Converts virtual screen pixels `(x, y)` into `[0..=65535]` `MOUSEEVENTF_VIRTUALDESK` coordinates.
#[inline]
pub fn normalize_virtual_desktop_coords(x: i32, y: i32, vscreen: [i32; 4]) -> (i32, i32) {
    let vw = (vscreen[2] - vscreen[0]).max(1) as f64;
    let vh = (vscreen[3] - vscreen[1]).max(1) as f64;
    let nx = (((x - vscreen[0]) as f64 + 0.5) * 65535.0 / vw)
        .round()
        .clamp(0.0, 65535.0) as i32;
    let ny = (((y - vscreen[1]) as f64 + 0.5) * 65535.0 / vh)
        .round()
        .clamp(0.0, 65535.0) as i32;
    (nx, ny)
}

/// Packs signed 16-bit `(x, y)` coordinates into a Win32 `LPARAM` (`LOWORD=x, HIWORD=y`).
#[inline]
pub fn pack_coords_lparam(x: i32, y: i32) -> LPARAM {
    let lx = (x.clamp(i16::MIN as i32, i16::MAX as i32) as i16) as u16 as usize;
    let ly = (y.clamp(i16::MIN as i32, i16::MAX as i32) as i16) as u16 as usize;
    LPARAM(((ly << 16) | lx) as isize)
}

/// Decides whether hardware `SendInput` should be used instead of child-HWND `PostMessageW`.
#[inline]
pub fn should_use_send_input(
    preference: InputRoutingPreference,
    parking_target: &ActiveParkingTarget,
    screen_x: i32,
    screen_y: i32,
    vscreen: [i32; 4],
) -> bool {
    if !is_point_in_rect(screen_x, screen_y, vscreen) {
        return false;
    }
    match preference {
        InputRoutingPreference::PostMessageOnly => false,
        InputRoutingPreference::SendInputOnly => true,
        InputRoutingPreference::Auto => {
            matches!(parking_target, ActiveParkingTarget::VirtualDisplay(_))
        }
    }
}

fn current_modifier_mk_flags() -> usize {
    let mut flags = 0usize;
    unsafe {
        if (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 {
            flags |= MK_SHIFT;
        }
        if (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
            flags |= MK_CONTROL;
        }
    }
    flags
}

/// Walks nested child HWNDs at `(screen_x, screen_y)` to locate the deepest interactive widget
/// (e.g. `Chrome_RenderWidgetHostHWND`) and its local client coordinates.
fn resolve_target_child_hwnd(top_hwnd: HWND, screen_x: i32, screen_y: i32) -> (HWND, i32, i32) {
    let mut current = top_hwnd;
    let flags = CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT;

    for _ in 0..16 {
        let mut pt = POINT {
            x: screen_x,
            y: screen_y,
        };
        if unsafe { !ScreenToClient(current, &mut pt).as_bool() } {
            break;
        }
        let child = unsafe { ChildWindowFromPointEx(current, pt, flags) };
        if child.0 == 0 || child == current {
            return (current, pt.x, pt.y);
        }
        current = child;
    }

    let mut pt = POINT {
        x: screen_x,
        y: screen_y,
    };
    unsafe {
        let _ = ScreenToClient(current, &mut pt);
    }
    (current, pt.x, pt.y)
}

fn button_mk_flag(button: MouseButton) -> usize {
    match button {
        MouseButton::Left => MK_LBUTTON,
        MouseButton::Right => MK_RBUTTON,
        MouseButton::Middle => MK_MBUTTON,
        MouseButton::Back => MK_XBUTTON1,
        MouseButton::Forward => MK_XBUTTON2,
    }
}

fn send_virtual_desktop_mouse_events(events: &[MOUSEINPUT]) -> Result<(), String> {
    if events.is_empty() {
        return Ok(());
    }
    let inputs: Vec<INPUT> = events
        .iter()
        .map(|&mi| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 { mi },
        })
        .collect();

    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent == 0 {
        return Err("SendInput dispatched 0 events (blocked by UIPI/session isolation?)".into());
    }
    Ok(())
}

/// Gives OS keyboard focus to `top_hwnd` when `allow_os_foreground` is `true` (window is safely parked).
pub fn focus_target_window(top_hwnd: isize, allow_os_foreground: bool) -> bool {
    if !allow_os_foreground || top_hwnd == 0 {
        return false;
    }
    unsafe { SetForegroundWindow(HWND(top_hwnd)).as_bool() }
}

/// Routes a fallback `WM_KEYDOWN`/`WM_KEYUP`/`WM_CHAR` message when foreground activation is disabled (`--parking none`).
pub fn forward_fallback_key(
    top_hwnd: isize,
    vk: u16,
    scancode: u16,
    pressed: bool,
    text: Option<&str>,
) {
    if top_hwnd == 0 {
        return;
    }
    let target = HWND(top_hwnd);
    let mut lparam: usize = 1 | (((scancode as usize) & 0xFF) << 16);
    if !pressed {
        lparam |= (1 << 30) | (1 << 31);
    }

    let msg = if pressed { WM_KEYDOWN } else { WM_KEYUP };
    unsafe {
        let _ = PostMessageW(target, msg, WPARAM(vk as usize), LPARAM(lparam as isize));
    }

    if pressed {
        if let Some(txt) = text {
            for unit in txt.encode_utf16() {
                if unit >= 0x20 {
                    unsafe {
                        let _ = PostMessageW(target, WM_CHAR, WPARAM(unit as usize), LPARAM(1));
                    }
                }
            }
        }
    }
}

/// Stateful hybrid Win32 input forwarder supporting both Virtual Display (`SendInput`)
/// and Off-Viewport (`ChildWindowFromPointEx` + `PostMessageW`).
pub struct NativeInputRouter {
    preference: InputRoutingPreference,
    button_mask: usize,
    last_hover: Option<(isize, i32, i32)>,
}

impl NativeInputRouter {
    pub fn new(preference: InputRoutingPreference) -> Self {
        Self {
            preference,
            button_mask: 0,
            last_hover: None,
        }
    }

    pub fn preference(&self) -> InputRoutingPreference {
        self.preference
    }

    /// Routes 3D panel hover/drag motion into the hosted Win32 window.
    pub fn route_move(
        &mut self,
        top_hwnd: isize,
        hit: WindowSurfaceHit,
        parking_target: &ActiveParkingTarget,
    ) -> Result<(), String> {
        let bounds = query_visual_window_bounds(top_hwnd)?;
        let (sx, sy) = map_uv_to_screen_coords(bounds, hit.u, hit.v);
        let vscreen = query_virtual_screen_rect();

        if self.button_mask != 0 && should_use_send_input(self.preference, parking_target, sx, sy, vscreen)
        {
            let mut saved = POINT::default();
            let has_saved = unsafe { GetCursorPos(&mut saved).is_ok() };
            let (nx, ny) = normalize_virtual_desktop_coords(sx, sy, vscreen);
            let mi = MOUSEINPUT {
                dx: nx,
                dy: ny,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: 0,
            };
            let res = send_virtual_desktop_mouse_events(&[mi]);
            if has_saved {
                unsafe {
                    let _ = SetCursorPos(saved.x, saved.y);
                }
            }
            return res;
        }

        let (child, cx, cy) = resolve_target_child_hwnd(HWND(top_hwnd), sx, sy);
        if self.last_hover == Some((child.0, cx, cy)) {
            return Ok(());
        }
        self.last_hover = Some((child.0, cx, cy));

        let wparam = WPARAM(self.button_mask | current_modifier_mk_flags());
        unsafe { PostMessageW(child, WM_MOUSEMOVE, wparam, pack_coords_lparam(cx, cy)) }
            .map_err(|e| format!("PostMessageW(WM_MOUSEMOVE): {e}"))
    }

    /// Routes a mouse button press/release at the mapped 3D panel coordinate.
    pub fn route_button(
        &mut self,
        top_hwnd: isize,
        hit: WindowSurfaceHit,
        button: MouseButton,
        pressed: bool,
        parking_target: &ActiveParkingTarget,
    ) -> Result<(), String> {
        let bit = button_mk_flag(button);
        if pressed {
            self.button_mask |= bit;
        } else {
            self.button_mask &= !bit;
        }

        let bounds = query_visual_window_bounds(top_hwnd)?;
        let (sx, sy) = map_uv_to_screen_coords(bounds, hit.u, hit.v);
        let vscreen = query_virtual_screen_rect();

        if should_use_send_input(self.preference, parking_target, sx, sy, vscreen) {
            let mut saved = POINT::default();
            let has_saved = unsafe { GetCursorPos(&mut saved).is_ok() };
            let (nx, ny) = normalize_virtual_desktop_coords(sx, sy, vscreen);
            let (btn_flag, mouse_data) = match (button, pressed) {
                (MouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
                (MouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
                (MouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
                (MouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
                (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
                (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
                (MouseButton::Back, true) => (MOUSEEVENTF_XDOWN, XBUTTON1_VAL as u32),
                (MouseButton::Back, false) => (MOUSEEVENTF_XUP, XBUTTON1_VAL as u32),
                (MouseButton::Forward, true) => (MOUSEEVENTF_XDOWN, XBUTTON2_VAL as u32),
                (MouseButton::Forward, false) => (MOUSEEVENTF_XUP, XBUTTON2_VAL as u32),
            };

            let events = [
                MOUSEINPUT {
                    dx: nx,
                    dy: ny,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    time: 0,
                    dwExtraInfo: 0,
                },
                MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: mouse_data,
                    dwFlags: btn_flag,
                    time: 0,
                    dwExtraInfo: 0,
                },
            ];
            let res = send_virtual_desktop_mouse_events(&events);
            if has_saved {
                unsafe {
                    let _ = SetCursorPos(saved.x, saved.y);
                }
            }
            return res;
        }

        let (child, cx, cy) = resolve_target_child_hwnd(HWND(top_hwnd), sx, sy);
        self.last_hover = Some((child.0, cx, cy));

        let mods = self.button_mask | current_modifier_mk_flags();
        let (msg, extra_hi) = match (button, pressed) {
            (MouseButton::Left, true) => (WM_LBUTTONDOWN, 0usize),
            (MouseButton::Left, false) => (WM_LBUTTONUP, 0usize),
            (MouseButton::Right, true) => (WM_RBUTTONDOWN, 0usize),
            (MouseButton::Right, false) => (WM_RBUTTONUP, 0usize),
            (MouseButton::Middle, true) => (WM_MBUTTONDOWN, 0usize),
            (MouseButton::Middle, false) => (WM_MBUTTONUP, 0usize),
            (MouseButton::Back, true) => (WM_XBUTTONDOWN, (XBUTTON1_VAL as usize) << 16),
            (MouseButton::Back, false) => (WM_XBUTTONUP, (XBUTTON1_VAL as usize) << 16),
            (MouseButton::Forward, true) => (WM_XBUTTONDOWN, (XBUTTON2_VAL as usize) << 16),
            (MouseButton::Forward, false) => (WM_XBUTTONUP, (XBUTTON2_VAL as usize) << 16),
        };

        let wparam = WPARAM(mods | extra_hi);
        unsafe { PostMessageW(child, msg, wparam, pack_coords_lparam(cx, cy)) }
            .map_err(|e| format!("PostMessageW(button {button:?}): {e}"))
    }

    /// Routes smooth vertical/horizontal wheel deltas at the mapped 3D panel coordinate.
    pub fn route_scroll(
        &mut self,
        top_hwnd: isize,
        hit: WindowSurfaceHit,
        delta_x: f32,
        delta_y: f32,
        parking_target: &ActiveParkingTarget,
    ) -> Result<(), String> {
        let bounds = query_visual_window_bounds(top_hwnd)?;
        let (sx, sy) = map_uv_to_screen_coords(bounds, hit.u, hit.v);
        let vscreen = query_virtual_screen_rect();

        let dy_ticks = (delta_y * WHEEL_DELTA as f32).round() as i32;
        let dx_ticks = (delta_x * WHEEL_DELTA as f32).round() as i32;
        if dy_ticks == 0 && dx_ticks == 0 {
            return Ok(());
        }

        if should_use_send_input(self.preference, parking_target, sx, sy, vscreen) {
            let mut saved = POINT::default();
            let has_saved = unsafe { GetCursorPos(&mut saved).is_ok() };
            let (nx, ny) = normalize_virtual_desktop_coords(sx, sy, vscreen);

            let mut events = vec![MOUSEINPUT {
                dx: nx,
                dy: ny,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: 0,
            }];
            if dy_ticks != 0 {
                events.push(MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: dy_ticks as u32,
                    dwFlags: MOUSEEVENTF_WHEEL,
                    time: 0,
                    dwExtraInfo: 0,
                });
            }
            if dx_ticks != 0 {
                events.push(MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: dx_ticks as u32,
                    dwFlags: MOUSEEVENTF_HWHEEL,
                    time: 0,
                    dwExtraInfo: 0,
                });
            }
            let res = send_virtual_desktop_mouse_events(&events);
            if has_saved {
                unsafe {
                    let _ = SetCursorPos(saved.x, saved.y);
                }
            }
            return res;
        }

        let (child, _, _) = resolve_target_child_hwnd(HWND(top_hwnd), sx, sy);
        let mods = self.button_mask | current_modifier_mk_flags();
        // Per Win32 docs, WM_MOUSEWHEEL and WM_MOUSEHWHEEL carry SCREEN coordinates in lParam.
        let screen_lp = pack_coords_lparam(sx, sy);

        if dy_ticks != 0 {
            let wheel_hi = ((dy_ticks as i16) as u16 as usize) << 16;
            unsafe { PostMessageW(child, WM_MOUSEWHEEL, WPARAM(wheel_hi | mods), screen_lp) }
                .map_err(|e| format!("PostMessageW(WM_MOUSEWHEEL): {e}"))?;
        }
        if dx_ticks != 0 {
            let hwheel_hi = ((dx_ticks as i16) as u16 as usize) << 16;
            unsafe { PostMessageW(child, WM_MOUSEHWHEEL, WPARAM(hwheel_hi | mods), screen_lp) }
                .map_err(|e| format!("PostMessageW(WM_MOUSEHWHEEL): {e}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parking::MonitorInfo;

    #[test]
    fn map_uv_to_screen_coords_covers_corners_center_and_clamps() {
        let bounds = [1920, 40, 3200, 760]; // 1280 x 720
        assert_eq!(map_uv_to_screen_coords(bounds, 0.0, 0.0), (1920, 40));
        assert_eq!(map_uv_to_screen_coords(bounds, 1.0, 1.0), (3199, 759));
        assert_eq!(map_uv_to_screen_coords(bounds, -0.5, 2.0), (1920, 759));
        let (cx, cy) = map_uv_to_screen_coords(bounds, 0.5, 0.5);
        assert!((cx - 2560).abs() <= 1);
        assert!((cy - 400).abs() <= 1);
    }

    #[test]
    fn normalize_virtual_desktop_coords_handles_negative_origins() {
        let vscreen = [-1920, 0, 1920, 1080]; // width 3840 across two monitors
        let (left_x, top_y) = normalize_virtual_desktop_coords(-1920, 0, vscreen);
        assert!(left_x <= 32 && top_y <= 64);

        let (mid_x, mid_y) = normalize_virtual_desktop_coords(0, 540, vscreen);
        assert!((mid_x - 32768).abs() <= 64);
        assert!((mid_y - 32768).abs() <= 64);

        let (right_x, bot_y) = normalize_virtual_desktop_coords(1919, 1079, vscreen);
        assert!(right_x >= 65500);
        assert!(bot_y >= 65450);
    }

    #[test]
    fn pack_coords_lparam_roundtrips_signed_i16_halves() {
        let lp = pack_coords_lparam(-24, 512);
        let raw = lp.0 as usize;
        let lx = (raw & 0xFFFF) as u16 as i16;
        let ly = ((raw >> 16) & 0xFFFF) as u16 as i16;
        assert_eq!(lx, -24);
        assert_eq!(ly, 512);
    }

    #[test]
    fn send_input_policy_switches_between_vdd_and_off_viewport() {
        let vscreen = [0, 0, 3840, 1080];
        let vdd = ActiveParkingTarget::VirtualDisplay(MonitorInfo {
            device_name: r"\\.\DISPLAY2".into(),
            monitor_rect: [1920, 0, 3840, 1080],
            work_rect: [1920, 0, 3840, 1040],
            is_primary: false,
        });
        let off = ActiveParkingTarget::OffViewport {
            origin_x: 2000,
            origin_y: 0,
        };

        assert!(should_use_send_input(
            InputRoutingPreference::Auto,
            &vdd,
            2400,
            500,
            vscreen
        ));
        assert!(!should_use_send_input(
            InputRoutingPreference::Auto,
            &off,
            4000,
            500,
            [0, 0, 1920, 1080]
        ));
        assert!(!should_use_send_input(
            InputRoutingPreference::PostMessageOnly,
            &vdd,
            2400,
            500,
            vscreen
        ));
        assert!(should_use_send_input(
            InputRoutingPreference::SendInputOnly,
            &ActiveParkingTarget::Disabled,
            960,
            540,
            [0, 0, 1920, 1080]
        ));
    }
}
