//! Coordinate-mapped Win32 native pointer and keyboard input routing (`P4-03`).

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use spatial_core::{MouseButton, WindowSurfaceHit};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
    MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, MOUSE_EVENT_FLAGS, VK_CONTROL, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ChildWindowFromPointEx, GetAncestor, GetClassNameW, GetCursorPos, GetDesktopWindow,
    GetForegroundWindow, GetSystemMetrics, GetWindowRect, PostMessageW, SetCursorPos,
    SetForegroundWindow, SetWindowPos, WindowFromPoint, CWP_SKIPDISABLED, CWP_SKIPINVISIBLE,
    CWP_SKIPTRANSPARENT, GA_ROOT, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, SM_CXSCREEN,
    SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSCOMMAND, WM_XBUTTONDOWN, WM_XBUTTONUP,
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

/// Raises `top_hwnd` to the top of its monitor z-order without stealing OS foreground lock.
#[inline]
pub fn raise_window_to_top(top_hwnd: isize) {
    if top_hwnd == 0 {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            HWND(top_hwnd),
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Temporarily promotes `top_hwnd` to `HWND_TOPMOST` (`SWP_NOACTIVATE`) so sibling parked
/// windows (even a foreground window like Antigravity on Monitor 2) never occlude a synthetic click.
#[inline]
pub fn promote_window_topmost_temp(top_hwnd: isize) {
    if top_hwnd == 0 {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            HWND(top_hwnd),
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Clears `HWND_TOPMOST` after a synthetic click/scroll while leaving `top_hwnd` cleanly at the top
/// of its monitor z-order.
#[inline]
pub fn restore_window_notopmost(top_hwnd: isize) {
    if top_hwnd == 0 {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            HWND(top_hwnd),
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Filters out cursor coordinates that still lie on the Virtual Display Monitor so a
/// rapid click/scroll return never saves and bounces back onto Monitor 2.
#[inline]
pub fn select_safe_return_cursor(
    current: (i32, i32),
    last_safe: Option<(i32, i32)>,
    parking_target: &ActiveParkingTarget,
) -> Option<(i32, i32)> {
    if let ActiveParkingTarget::VirtualDisplay(mon) = parking_target {
        if is_point_in_rect(current.0, current.1, mon.monitor_rect) {
            return last_safe;
        }
    }
    Some(current)
}

/// Opens the native Windows Start Menu over borderless fullscreen using `WM_SYSCOMMAND (SC_TASKLIST)`.
/// Using `WM_SYSCOMMAND` avoids modifier-key collisions while `Ctrl + Alt` are physically held.
pub fn open_windows_start_menu(spatial_hwnd: Option<isize>) {
    const SC_TASKLIST: usize = 0xF130;
    let target = spatial_hwnd
        .filter(|&raw| raw != 0)
        .map(HWND)
        .unwrap_or_else(|| unsafe { GetDesktopWindow() });
    unsafe {
        let _ = PostMessageW(target, WM_SYSCOMMAND, WPARAM(SC_TASKLIST), LPARAM(0));
    }
}

/// Ensures the OS mouse cursor returns to the primary monitor center if stranded on the Virtual Display.
pub fn ensure_cursor_on_primary_monitor(parking_target: &ActiveParkingTarget) {
    let ActiveParkingTarget::VirtualDisplay(mon) = parking_target else {
        return;
    };
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt).is_ok() }
        && is_point_in_rect(pt.x, pt.y, mon.monitor_rect)
    {
        let cx = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(2) / 2;
        let cy = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(2) / 2;
        unsafe {
            let _ = SetCursorPos(cx, cy);
        }
    }
}

/// Returns `true` when pointer travel exceeds click jitter tolerance (`> 5 px`), requiring drag interpolation.
#[inline]
pub fn is_vdd_drag(start: (i32, i32), end: (i32, i32)) -> bool {
    (end.0 - start.0).abs() > 5 || (end.1 - start.1).abs() > 5
}

#[inline]
fn button_mouse_input(dw_flags: MOUSE_EVENT_FLAGS, mouse_data: u32) -> MOUSEINPUT {
    MOUSEINPUT {
        dx: 0,
        dy: 0,
        mouseData: mouse_data,
        dwFlags: dw_flags,
        time: 0,
        dwExtraInfo: 0,
    }
}

/// Gives OS keyboard focus to `top_hwnd` when `allow_os_foreground` is `true` (window is safely parked).
pub fn focus_target_window(top_hwnd: isize, allow_os_foreground: bool) -> bool {
    if !allow_os_foreground || top_hwnd == 0 {
        return false;
    }
    raise_window_to_top(top_hwnd);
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

struct PendingVddPress {
    top_hwnd: isize,
    button: MouseButton,
    start_sx: i32,
    start_sy: i32,
    last_sx: i32,
    last_sy: i32,
}

const CLICK_DEFERRED_RETURN_MS: u64 = 45;
const SCROLL_DEFERRED_RETURN_MS: u64 = 35;

enum VddDispatchCmd {
    Click {
        top_hwnd: isize,
        bounds: [i32; 4],
        start_sx: i32,
        start_sy: i32,
        end_sx: i32,
        end_sy: i32,
        button: MouseButton,
        return_pt: Option<(i32, i32)>,
        debug: bool,
    },
    Scroll {
        top_hwnd: isize,
        sx: i32,
        sy: i32,
        dx_ticks: i32,
        dy_ticks: i32,
        return_pt: Option<(i32, i32)>,
        debug: bool,
    },
    FlushReturnNow,
    Shutdown,
}

fn window_class_name(hwnd: HWND) -> String {
    if hwnd.0 == 0 {
        return String::new();
    }
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

/// Computes 4 evenly spaced linear interpolation points ending at `end` for VDD drag strokes.
#[inline]
pub fn drag_interpolation_points(start: (i32, i32), end: (i32, i32)) -> [(i32, i32); 4] {
    let mut pts = [(0, 0); 4];
    for (i, slot) in pts.iter_mut().enumerate() {
        let t = (i + 1) as f32 / 4.0;
        let x = start.0 as f32 + (end.0 - start.0) as f32 * t;
        let y = start.1 as f32 + (end.1 - start.1) as f32 * t;
        *slot = (x.round() as i32, y.round() as i32);
    }
    pts[3] = end;
    pts
}

struct VddWorkerState {
    active_topmost: Option<isize>,
    pending_return_pt: Option<(i32, i32)>,
    return_deadline: Option<Instant>,
    last_scroll_pos: Option<(isize, i32, i32)>,
}

impl VddWorkerState {
    fn new() -> Self {
        Self {
            active_topmost: None,
            pending_return_pt: None,
            return_deadline: None,
            last_scroll_pos: None,
        }
    }

    fn flush_return(&mut self) {
        if let Some(hwnd) = self.active_topmost.take() {
            restore_window_notopmost(hwnd);
        }
        if let Some((rx, ry)) = self.pending_return_pt.take() {
            unsafe {
                let _ = SetCursorPos(rx, ry);
            }
        }
        self.return_deadline = None;
        self.last_scroll_pos = None;
    }

    fn switch_active_topmost(&mut self, top_hwnd: isize) {
        if let Some(prev) = self.active_topmost {
            if prev != top_hwnd {
                restore_window_notopmost(prev);
                promote_window_topmost_temp(top_hwnd);
                self.active_topmost = Some(top_hwnd);
            }
        } else {
            promote_window_topmost_temp(top_hwnd);
            self.active_topmost = Some(top_hwnd);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_click(
        &mut self,
        top_hwnd: isize,
        bounds: [i32; 4],
        start_sx: i32,
        start_sy: i32,
        end_sx: i32,
        end_sy: i32,
        button: MouseButton,
        return_pt: Option<(i32, i32)>,
        debug: bool,
    ) {
        self.switch_active_topmost(top_hwnd);
        if self.pending_return_pt.is_none() {
            self.pending_return_pt = return_pt;
        }
        self.last_scroll_pos = None;

        let (down_flag, up_flag, mouse_data) = match button {
            MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
            MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
            MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
            MouseButton::Back => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON1_VAL as u32),
            MouseButton::Forward => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON2_VAL as u32),
        };

        // Land cursor on target, emit an isolated 1-px relative MOVE so raw-input / Chromium CEF
        // pointer trackers wake up cleanly, then settle on exact pixel before LEFTDOWN.
        unsafe {
            let _ = SetCursorPos(start_sx, start_sy);
        }
        let _ = send_virtual_desktop_mouse_events(&[MOUSEINPUT {
            dx: 1,
            dy: 0,
            mouseData: 0,
            dwFlags: MOUSEEVENTF_MOVE,
            time: 0,
            dwExtraInfo: 0,
        }]);
        thread::sleep(Duration::from_millis(4));
        unsafe {
            let _ = SetCursorPos(start_sx, start_sy);
        }
        thread::sleep(Duration::from_millis(8));

        let mut debug_probe = None;
        if debug {
            let mut cur_pt = POINT::default();
            let actual_cursor = if unsafe { GetCursorPos(&mut cur_pt).is_ok() } {
                (cur_pt.x, cur_pt.y)
            } else {
                (i32::MIN, i32::MIN)
            };
            let hit_hwnd = unsafe {
                WindowFromPoint(POINT {
                    x: start_sx,
                    y: start_sy,
                })
            };
            let child_class = window_class_name(hit_hwnd);
            let hit_root = if hit_hwnd.0 != 0 {
                unsafe { GetAncestor(hit_hwnd, GA_ROOT) }
            } else {
                HWND::default()
            };
            debug_probe = Some((actual_cursor, hit_hwnd, child_class, hit_root));
        }

        if let Err(err) =
            send_virtual_desktop_mouse_events(&[button_mouse_input(down_flag, mouse_data)])
        {
            if debug {
                eprintln!("[Input] VDD down SendInput error: {err}");
            }
        }
        // Hold > 1 full 60Hz frame so Chromium/CEF Renderer commits pointerdown before UP arrives.
        thread::sleep(Duration::from_millis(20));

        if is_vdd_drag((start_sx, start_sy), (end_sx, end_sy)) {
            for (ix, iy) in drag_interpolation_points((start_sx, start_sy), (end_sx, end_sy)) {
                unsafe {
                    let _ = SetCursorPos(ix, iy);
                }
                thread::sleep(Duration::from_millis(4));
            }
        }

        if let Err(err) =
            send_virtual_desktop_mouse_events(&[button_mouse_input(up_flag, mouse_data)])
        {
            if debug {
                eprintln!("[Input] VDD up SendInput error: {err}");
            }
        }

        if let Some((actual_cursor, hit_hwnd, child_class, hit_root)) = debug_probe {
            let fg_after = unsafe { GetForegroundWindow() };
            println!(
                "[Input] VDD click target=0x{:x} bounds={:?} pt=({},{}) cursor={:?} child=0x{:x}({}) hit_root=0x{:x} match={} fg_after=0x{:x}",
                top_hwnd,
                bounds,
                start_sx,
                start_sy,
                actual_cursor,
                hit_hwnd.0,
                child_class,
                hit_root.0,
                hit_root.0 == top_hwnd,
                fg_after.0
            );
        }

        // Defer cursor snap-back so Spotify CEF finishes async Mojo hit-test / React click dispatch
        // without premature WM_MOUSELEAVE, and double-clicks stay seamless on Monitor 2.
        self.return_deadline = Some(Instant::now() + Duration::from_millis(CLICK_DEFERRED_RETURN_MS));
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_scroll(
        &mut self,
        top_hwnd: isize,
        sx: i32,
        sy: i32,
        dx_ticks: i32,
        dy_ticks: i32,
        return_pt: Option<(i32, i32)>,
        debug: bool,
    ) {
        self.switch_active_topmost(top_hwnd);
        if self.pending_return_pt.is_none() {
            self.pending_return_pt = return_pt;
        }

        if self.last_scroll_pos != Some((top_hwnd, sx, sy)) {
            unsafe {
                let _ = SetCursorPos(sx, sy);
            }
            thread::sleep(Duration::from_millis(1));
            self.last_scroll_pos = Some((top_hwnd, sx, sy));
        }

        let mut events = Vec::with_capacity(2);
        if dy_ticks != 0 {
            events.push(button_mouse_input(MOUSEEVENTF_WHEEL, dy_ticks as u32));
        }
        if dx_ticks != 0 {
            events.push(button_mouse_input(MOUSEEVENTF_HWHEEL, dx_ticks as u32));
        }
        if let Err(err) = send_virtual_desktop_mouse_events(&events) {
            if debug {
                eprintln!("[Input] VDD scroll SendInput error: {err}");
            }
        }
        self.return_deadline = Some(Instant::now() + Duration::from_millis(SCROLL_DEFERRED_RETURN_MS));
    }
}

struct VddInputWorker {
    tx: Sender<VddDispatchCmd>,
    handle: Option<JoinHandle<()>>,
}

impl VddInputWorker {
    fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<VddDispatchCmd>();
        let handle = thread::Builder::new()
            .name("spatial-vdd-input".to_string())
            .spawn(move || {
                let mut state = VddWorkerState::new();
                loop {
                    let cmd = match state.return_deadline {
                        Some(deadline) => {
                            let now = Instant::now();
                            if now >= deadline {
                                state.flush_return();
                                continue;
                            }
                            match rx.recv_timeout(deadline - now) {
                                Ok(cmd) => cmd,
                                Err(RecvTimeoutError::Timeout) => {
                                    state.flush_return();
                                    continue;
                                }
                                Err(RecvTimeoutError::Disconnected) => break,
                            }
                        }
                        None => match rx.recv() {
                            Ok(cmd) => cmd,
                            Err(_) => break,
                        },
                    };

                    match cmd {
                        VddDispatchCmd::Click {
                            top_hwnd,
                            bounds,
                            start_sx,
                            start_sy,
                            end_sx,
                            end_sy,
                            button,
                            return_pt,
                            debug,
                        } => state.handle_click(
                            top_hwnd, bounds, start_sx, start_sy, end_sx, end_sy, button,
                            return_pt, debug,
                        ),
                        VddDispatchCmd::Scroll {
                            top_hwnd,
                            sx,
                            sy,
                            dx_ticks,
                            dy_ticks,
                            return_pt,
                            debug,
                        } => state.handle_scroll(
                            top_hwnd, sx, sy, dx_ticks, dy_ticks, return_pt, debug,
                        ),
                        VddDispatchCmd::FlushReturnNow => state.flush_return(),
                        VddDispatchCmd::Shutdown => {
                            state.flush_return();
                            break;
                        }
                    }
                }
                state.flush_return();
            })
            .ok();
        Self { tx, handle }
    }

    fn send(&self, cmd: VddDispatchCmd) {
        let _ = self.tx.send(cmd);
    }
}

impl Drop for VddInputWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(VddDispatchCmd::Shutdown);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Stateful hybrid Win32 input forwarder supporting both Virtual Display (`SendInput`)
/// and Off-Viewport (`ChildWindowFromPointEx` + `PostMessageW`).
pub struct NativeInputRouter {
    preference: InputRoutingPreference,
    debug_input: bool,
    button_mask: usize,
    last_hover: Option<(isize, i32, i32)>,
    pending_vdd_press: Option<PendingVddPress>,
    last_safe_cursor: Option<(i32, i32)>,
    worker: VddInputWorker,
}

impl NativeInputRouter {
    pub fn new(preference: InputRoutingPreference, debug_input: bool) -> Self {
        Self {
            preference,
            debug_input,
            button_mask: 0,
            last_hover: None,
            pending_vdd_press: None,
            last_safe_cursor: None,
            worker: VddInputWorker::spawn(),
        }
    }

    pub fn preference(&self) -> InputRoutingPreference {
        self.preference
    }

    /// Immediately cancels deferred cursor hold on Monitor 2 and returns the OS pointer to Monitor 1.
    pub fn flush_cursor_return(&self) {
        self.worker.send(VddDispatchCmd::FlushReturnNow);
    }

    fn capture_safe_return_cursor(
        &mut self,
        parking_target: &ActiveParkingTarget,
    ) -> Option<(i32, i32)> {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt).is_ok() } {
            let cur = (pt.x, pt.y);
            let safe = select_safe_return_cursor(cur, self.last_safe_cursor, parking_target);
            if safe == Some(cur) {
                self.last_safe_cursor = Some(cur);
            }
            safe
        } else {
            self.last_safe_cursor
        }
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

        if should_use_send_input(self.preference, parking_target, sx, sy, vscreen) {
            let _ = self.capture_safe_return_cursor(parking_target);
            if let Some(ref mut pending) = self.pending_vdd_press {
                if pending.top_hwnd == top_hwnd {
                    pending.last_sx = sx;
                    pending.last_sy = sy;
                    return Ok(());
                }
            }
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
            raise_window_to_top(top_hwnd);

            // Physical button presses on Monitor 1 leave VK_LBUTTON/RBUTTON already down (1) while
            // pressed, which causes win32k to drop synthetic DOWN events until hardware release (0).
            if pressed {
                let _ = self.capture_safe_return_cursor(parking_target);
                self.pending_vdd_press = Some(PendingVddPress {
                    top_hwnd,
                    button,
                    start_sx: sx,
                    start_sy: sy,
                    last_sx: sx,
                    last_sy: sy,
                });
                return Ok(());
            }

            let (start_sx, start_sy, end_sx, end_sy) = match self.pending_vdd_press.take() {
                Some(p) if p.top_hwnd == top_hwnd && p.button == button => {
                    (p.start_sx, p.start_sy, sx, sy)
                }
                _ => (sx, sy, sx, sy),
            };

            let return_pt = self.capture_safe_return_cursor(parking_target);
            self.worker.send(VddDispatchCmd::Click {
                top_hwnd,
                bounds,
                start_sx,
                start_sy,
                end_sx,
                end_sy,
                button,
                return_pt,
                debug: self.debug_input,
            });
            return Ok(());
        }

        let (child, cx, cy) = resolve_target_child_hwnd(HWND(top_hwnd), sx, sy);
        self.last_hover = Some((child.0, cx, cy));

        if !pressed && self.debug_input {
            println!(
                "[Input] PostMessage click target=0x{:x} child=0x{:x} bounds={:?} local=({},{})",
                top_hwnd, child.0, bounds, cx, cy
            );
        }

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
            let return_pt = self.capture_safe_return_cursor(parking_target);
            self.worker.send(VddDispatchCmd::Scroll {
                top_hwnd,
                sx,
                sy,
                dx_ticks,
                dy_ticks,
                return_pt,
                debug: self.debug_input,
            });
            return Ok(());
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

    #[test]
    fn safe_return_cursor_filters_vdd_coordinates_and_preserves_last_primary() {
        let vdd = ActiveParkingTarget::VirtualDisplay(MonitorInfo {
            device_name: r"\\.\DISPLAY21".into(),
            monitor_rect: [1920, -1080, 3840, 0],
            work_rect: [1920, -1080, 3840, -48],
            is_primary: false,
        });

        // Cursor on primary monitor -> keep live coordinate.
        assert_eq!(
            select_safe_return_cursor((900, 500), Some((100, 100)), &vdd),
            Some((900, 500))
        );
        // Cursor transiently on VDD -> fall back to last_safe instead of bouncing back to VDD.
        assert_eq!(
            select_safe_return_cursor((2400, -500), Some((900, 500)), &vdd),
            Some((900, 500))
        );
        // Cursor on VDD with no prior primary sample -> None.
        assert_eq!(select_safe_return_cursor((2400, -500), None, &vdd), None);
    }

    #[test]
    fn vdd_drag_threshold_distinguishes_click_from_drag() {
        assert!(!is_vdd_drag((100, 100), (103, 98)));
        assert!(is_vdd_drag((100, 100), (112, 100)));
        assert!(is_vdd_drag((100, 100), (100, 90)));
    }

    #[test]
    fn drag_interpolation_and_router_lifecycle_work_cleanly() {
        let pts = drag_interpolation_points((100, 200), (200, 400));
        assert_eq!(pts[0], (125, 250));
        assert_eq!(pts[1], (150, 300));
        assert_eq!(pts[2], (175, 350));
        assert_eq!(pts[3], (200, 400));

        let router = NativeInputRouter::new(InputRoutingPreference::Auto, false);
        assert_eq!(router.preference(), InputRoutingPreference::Auto);
        router.flush_cursor_return();
        drop(router);
    }
}
