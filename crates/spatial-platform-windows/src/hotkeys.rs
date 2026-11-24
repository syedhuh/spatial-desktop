//! Global Win32 hotkey & modifier state poller (`P4-03` UX fix).
//!
//! When a hosted app holds native Win32 foreground focus (e.g., via `SetForegroundWindow`
//! for typing/IME/clipboard shortcuts), the `winit` Spatial Desktop window stops receiving
//! `WindowEvent::KeyboardInput` and `ModifiersChanged`. Polling `GetAsyncKeyState` once per
//! frame keeps `Ctrl+Alt` cockpit hotkeys, `Ctrl+Alt+Esc`/`Ctrl+Alt+F12` clean exit, and
//! modifier-assisted mouse gestures working seamlessly regardless of foreground focus.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::IsIconic;

const VK_BACK: i32 = 0x08;
const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;
const VK_ESCAPE: i32 = 0x1B;
const VK_SPACE: i32 = 0x20;
const VK_LEFT: i32 = 0x25;
const VK_UP: i32 = 0x26;
const VK_RIGHT: i32 = 0x27;
const VK_DOWN: i32 = 0x28;
const VK_ADD: i32 = 0x6B;
const VK_SUBTRACT: i32 = 0x6D;
const VK_F11: i32 = 0x7A;
const VK_F12: i32 = 0x7B;
const VK_OEM_PLUS: i32 = 0xBB;
const VK_OEM_MINUS: i32 = 0xBD;
const VK_OEM_4: i32 = 0xDB; // '['
const VK_OEM_6: i32 = 0xDD; // ']'

/// Live OS modifier key state sampled via `GetAsyncKeyState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GlobalModifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// Global Spatial Desktop hotkey actions triggered under `Ctrl + Alt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalHotkey {
    Exit,
    ToggleFullscreen,
    OpenStartMenu,
    ToggleDock,
    ToggleFallbackKeyboard,
    PresetRectilinear,
    PresetBalancedPanini,
    PresetWideCockpit,
    LayoutCockpit,
    LayoutSideBySide,
    LayoutFree3d,
    TiltLeft,
    TiltRight,
    TiltUp,
    TiltDown,
    ResetTilt,
    ResetWindowSize,
    ToggleCas,
    ToggleCurvature,
    CycleAutoReturn,
    FocusPrev,
    FocusNext,
    PopOutToggle,
    ToggleInvertOrbit,
    Recenter,
    FovIncrease,
    FovDecrease,
}

/// Edge-triggered global hotkey event including whether `Shift` was held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalHotkeyEvent {
    pub hotkey: GlobalHotkey,
    pub shift: bool,
}

const HOTKEY_BINDINGS: &[(i32, GlobalHotkey)] = &[
    (VK_ESCAPE, GlobalHotkey::Exit),
    (VK_F12, GlobalHotkey::Exit),
    (0x46, GlobalHotkey::ToggleFullscreen),         // 'F'
    (0x57, GlobalHotkey::OpenStartMenu),            // 'W'
    (0x44, GlobalHotkey::ToggleDock),               // 'D'
    (VK_F11, GlobalHotkey::ToggleFallbackKeyboard),
    (0x31, GlobalHotkey::PresetRectilinear),      // '1'
    (0x32, GlobalHotkey::PresetBalancedPanini),   // '2'
    (0x33, GlobalHotkey::PresetWideCockpit),      // '3'
    (0x50, GlobalHotkey::LayoutCockpit),          // 'P'
    (0x51, GlobalHotkey::LayoutSideBySide),       // 'Q'
    (0x45, GlobalHotkey::LayoutFree3d),           // 'E'
    (VK_LEFT, GlobalHotkey::TiltLeft),
    (VK_RIGHT, GlobalHotkey::TiltRight),
    (VK_UP, GlobalHotkey::TiltUp),
    (VK_DOWN, GlobalHotkey::TiltDown),
    (0x30, GlobalHotkey::ResetTilt),              // '0'
    (VK_BACK, GlobalHotkey::ResetWindowSize),     // Backspace
    (0x43, GlobalHotkey::ToggleCas),              // 'C'
    (0x53, GlobalHotkey::ToggleCurvature),        // 'S'
    (0x4D, GlobalHotkey::CycleAutoReturn),        // 'M'
    (VK_OEM_4, GlobalHotkey::FocusPrev),          // '['
    (VK_OEM_6, GlobalHotkey::FocusNext),          // ']'
    (0x4E, GlobalHotkey::PopOutToggle),           // 'N'
    (0x49, GlobalHotkey::ToggleInvertOrbit),      // 'I'
    (0x52, GlobalHotkey::Recenter),               // 'R'
    (VK_SPACE, GlobalHotkey::Recenter),
    (VK_OEM_PLUS, GlobalHotkey::FovIncrease),     // '=' / '+'
    (VK_ADD, GlobalHotkey::FovIncrease),          // Numpad '+'
    (VK_OEM_MINUS, GlobalHotkey::FovDecrease),    // '-'
    (VK_SUBTRACT, GlobalHotkey::FovDecrease),     // Numpad '-'
];

const HOTKEY_COUNT: usize = HOTKEY_BINDINGS.len();

#[inline]
fn is_vk_down(vk: i32) -> bool {
    unsafe { GetAsyncKeyState(vk) < 0 }
}

/// Edge-triggered Win32 global hotkey & modifier poller.
pub struct GlobalHotkeyPoller {
    prev_active: [bool; HOTKEY_COUNT],
}

impl Default for GlobalHotkeyPoller {
    fn default() -> Self {
        Self::new()
    }
}

impl GlobalHotkeyPoller {
    /// Initializes the poller from live key states so keys held during app launch do not spuriously fire.
    pub fn new() -> Self {
        let ctrl = is_vk_down(VK_CONTROL);
        let alt = is_vk_down(VK_MENU);
        let mut prev_active = [false; HOTKEY_COUNT];
        if ctrl && alt {
            for (i, &(vk, _)) in HOTKEY_BINDINGS.iter().enumerate() {
                prev_active[i] = is_vk_down(vk);
            }
        }
        Self { prev_active }
    }

    /// Creates a clean-slate poller with all edge latches cleared (deterministic for unit tests).
    pub fn new_empty() -> Self {
        Self {
            prev_active: [false; HOTKEY_COUNT],
        }
    }

    /// Samples live OS modifier states and returns any newly pressed `Ctrl + Alt` hotkeys.
    ///
    /// When `spatial_hwnd` is minimized (`IsIconic`), only [`GlobalHotkey::Exit`] remains active.
    pub fn poll(&mut self, spatial_hwnd: Option<isize>) -> (GlobalModifiers, Vec<GlobalHotkeyEvent>) {
        let mods = GlobalModifiers {
            ctrl: is_vk_down(VK_CONTROL),
            alt: is_vk_down(VK_MENU),
            shift: is_vk_down(VK_SHIFT),
        };
        let minimized = spatial_hwnd.is_some_and(|raw| unsafe { IsIconic(HWND(raw)).as_bool() });
        let mut key_states = [false; HOTKEY_COUNT];
        for (i, &(vk, _)) in HOTKEY_BINDINGS.iter().enumerate() {
            key_states[i] = is_vk_down(vk);
        }
        let events = self.poll_from_states(mods, minimized, &key_states);
        (mods, events)
    }

    /// Evaluates rising-edge hotkey triggers against explicit modifier, minimized, and key states.
    pub fn poll_from_states(
        &mut self,
        mods: GlobalModifiers,
        minimized: bool,
        key_states: &[bool; HOTKEY_COUNT],
    ) -> Vec<GlobalHotkeyEvent> {
        let mut events = Vec::new();
        for (i, &(_, hotkey)) in HOTKEY_BINDINGS.iter().enumerate() {
            let allowed = !minimized || hotkey == GlobalHotkey::Exit;
            let active = allowed && mods.ctrl && mods.alt && key_states[i];
            if active && !self.prev_active[i] {
                events.push(GlobalHotkeyEvent {
                    hotkey,
                    shift: mods.shift,
                });
            }
            self.prev_active[i] = active;
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx_for_vk(target_vk: i32) -> usize {
        HOTKEY_BINDINGS
            .iter()
            .position(|&(vk, _)| vk == target_vk)
            .expect("target VK must exist in HOTKEY_BINDINGS")
    }

    #[test]
    fn exit_fires_once_on_rising_edge_for_esc_and_f12_even_when_minimized() {
        let mut poller = GlobalHotkeyPoller::new_empty();
        let ctrl_alt = GlobalModifiers {
            ctrl: true,
            alt: true,
            shift: false,
        };

        // Esc pressed while minimized -> fires once on rising edge.
        let mut keys = [false; HOTKEY_COUNT];
        keys[idx_for_vk(VK_ESCAPE)] = true;
        let ev1 = poller.poll_from_states(ctrl_alt, true, &keys);
        assert_eq!(
            ev1,
            vec![GlobalHotkeyEvent {
                hotkey: GlobalHotkey::Exit,
                shift: false
            }]
        );

        // Held across frames -> does not repeat.
        let ev2 = poller.poll_from_states(ctrl_alt, true, &keys);
        assert!(ev2.is_empty());

        // Release and press F12 while minimized -> fires once.
        let keys_released = [false; HOTKEY_COUNT];
        assert!(poller
            .poll_from_states(ctrl_alt, true, &keys_released)
            .is_empty());

        let mut keys_f12 = [false; HOTKEY_COUNT];
        keys_f12[idx_for_vk(VK_F12)] = true;
        let ev3 = poller.poll_from_states(ctrl_alt, true, &keys_f12);
        assert_eq!(
            ev3,
            vec![GlobalHotkeyEvent {
                hotkey: GlobalHotkey::Exit,
                shift: false
            }]
        );
    }

    #[test]
    fn plain_or_single_modifier_keys_never_trigger_hotkeys() {
        let mut poller = GlobalHotkeyPoller::new_empty();
        let mut keys = [false; HOTKEY_COUNT];
        keys[idx_for_vk(VK_ESCAPE)] = true;
        keys[idx_for_vk(0x50)] = true; // 'P'

        assert!(poller
            .poll_from_states(GlobalModifiers::default(), false, &keys)
            .is_empty());
        assert!(poller
            .poll_from_states(
                GlobalModifiers {
                    ctrl: true,
                    alt: false,
                    shift: false
                },
                false,
                &keys
            )
            .is_empty());
        assert!(poller
            .poll_from_states(
                GlobalModifiers {
                    ctrl: false,
                    alt: true,
                    shift: true
                },
                false,
                &keys
            )
            .is_empty());
    }

    #[test]
    fn non_exit_hotkeys_require_ctrl_alt_and_unminimized_window_and_preserve_shift() {
        let mut poller = GlobalHotkeyPoller::new_empty();
        let ctrl_alt_shift = GlobalModifiers {
            ctrl: true,
            alt: true,
            shift: true,
        };

        let mut keys = [false; HOTKEY_COUNT];
        keys[idx_for_vk(0x4E)] = true; // 'N'

        // Minimized suppresses non-exit hotkeys cleanly without latching prev_active.
        assert!(poller
            .poll_from_states(ctrl_alt_shift, true, &keys)
            .is_empty());

        // Restoring window while held (or next unminimized sample) fires PopOutToggle with shift=true.
        let ev = poller.poll_from_states(ctrl_alt_shift, false, &keys);
        assert_eq!(
            ev,
            vec![GlobalHotkeyEvent {
                hotkey: GlobalHotkey::PopOutToggle,
                shift: true
            }]
        );
    }
}
