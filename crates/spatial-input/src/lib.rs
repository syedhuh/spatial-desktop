//! Right-click vs. right-click-drag gesture disambiguation, spatial interaction
//! state machine, and pointer/scroll routing (`P2-01`).

pub use spatial_core::{MouseButton, OsInputRouter};

/// Configuration thresholds for pointer gesture disambiguation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GestureConfig {
    /// Euclidean movement in pixels required to transition a held right-click into camera orbit.
    pub drag_threshold_px: f32,
}

impl Default for GestureConfig {
    fn default() -> Self {
        Self {
            drag_threshold_px: 4.0,
        }
    }
}

/// Snapshot of keyboard modifier keys affecting scroll and interaction shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModifiersState {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
}

/// High-level spatial or OS-passthrough actions emitted by [`InputDisambiguator`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerAction {
    None,
    OpenQuickMenu { cursor: [f32; 2] },
    BeginOrbit,
    UpdateOrbit { dx_px: f32, dy_px: f32 },
    EndOrbit,
    PassMove,
    PassButton { button: MouseButton, pressed: bool },
    PassScroll { delta_x: f32, delta_y: f32 },
    AdjustDepth { delta_steps: f32 },
    AdjustCurvature { delta_steps: f32 },
    AdjustFov { delta_steps: f32 },
    AdjustWindowSize { delta_steps: f32 },
    BeginWindowGrab,
    UpdateWindowGrab { dx_px: f32, dy_px: f32 },
    EndWindowGrab,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum RightButtonState {
    Idle,
    PendingRightClick {
        start_pos: [f32; 2],
        suppress_menu: bool,
    },
    Orbiting,
}

/// Stateful disambiguator separating right-click quick menu from right-drag camera orbit,
/// window grab-bar drags, modifier scroll gestures, and OS pointer passthrough.
#[derive(Debug, Clone)]
pub struct InputDisambiguator {
    config: GestureConfig,
    modifiers: ModifiersState,
    cursor_pos: [f32; 2],
    right_state: RightButtonState,
    grabbing_window: bool,
}

impl Default for InputDisambiguator {
    fn default() -> Self {
        Self::new(GestureConfig::default())
    }
}

impl InputDisambiguator {
    /// Creates a new disambiguator with the given gesture thresholds.
    pub fn new(config: GestureConfig) -> Self {
        Self {
            config,
            modifiers: ModifiersState::default(),
            cursor_pos: [0.0, 0.0],
            right_state: RightButtonState::Idle,
            grabbing_window: false,
        }
    }

    /// Updates the current keyboard modifier state.
    pub fn set_modifiers(&mut self, mods: ModifiersState) {
        self.modifiers = mods;
    }

    /// Returns the last recorded keyboard modifier state.
    pub fn modifiers(&self) -> ModifiersState {
        self.modifiers
    }

    /// Returns `true` while right-click-drag camera orbit is actively latched.
    pub fn is_orbiting(&self) -> bool {
        matches!(self.right_state, RightButtonState::Orbiting)
    }

    /// Returns `true` while dragging a spatial window via its grab bar.
    pub fn is_grabbing_window(&self) -> bool {
        self.grabbing_window
    }

    /// Returns the most recently observed viewport cursor coordinates in pixels.
    pub fn cursor_pos(&self) -> [f32; 2] {
        self.cursor_pos
    }

    /// Processes pointer motion and emits orbit, window-grab, or passthrough actions.
    pub fn on_pointer_move(&mut self, pos: [f32; 2]) -> Vec<PointerAction> {
        let dx = pos[0] - self.cursor_pos[0];
        let dy = pos[1] - self.cursor_pos[1];
        self.cursor_pos = pos;

        match self.right_state {
            RightButtonState::PendingRightClick { start_pos, .. } => {
                let dist = (pos[0] - start_pos[0]).hypot(pos[1] - start_pos[1]);
                if dist > self.config.drag_threshold_px {
                    self.right_state = RightButtonState::Orbiting;
                    // Include movement accumulated since initial press so no initial delta is lost.
                    vec![
                        PointerAction::BeginOrbit,
                        PointerAction::UpdateOrbit {
                            dx_px: pos[0] - start_pos[0],
                            dy_px: pos[1] - start_pos[1],
                        },
                    ]
                } else {
                    Vec::new()
                }
            }
            RightButtonState::Orbiting => {
                vec![PointerAction::UpdateOrbit {
                    dx_px: dx,
                    dy_px: dy,
                }]
            }
            RightButtonState::Idle => {
                if self.grabbing_window {
                    vec![PointerAction::UpdateWindowGrab {
                        dx_px: dx,
                        dy_px: dy,
                    }]
                } else {
                    vec![PointerAction::PassMove]
                }
            }
        }
    }

    /// Processes right mouse button press/release for orbit vs. quick-menu disambiguation.
    pub fn on_right_button(&mut self, pressed: bool, pos: [f32; 2]) -> Vec<PointerAction> {
        self.cursor_pos = pos;

        if pressed {
            if self.grabbing_window {
                return Vec::new();
            }
            if self.right_state == RightButtonState::Idle {
                self.right_state = RightButtonState::PendingRightClick {
                    start_pos: pos,
                    suppress_menu: false,
                };
            }
            Vec::new()
        } else {
            match self.right_state {
                RightButtonState::PendingRightClick { suppress_menu, .. } => {
                    self.right_state = RightButtonState::Idle;
                    if suppress_menu {
                        Vec::new()
                    } else {
                        vec![PointerAction::OpenQuickMenu { cursor: pos }]
                    }
                }
                RightButtonState::Orbiting => {
                    self.right_state = RightButtonState::Idle;
                    vec![PointerAction::EndOrbit]
                }
                RightButtonState::Idle => Vec::new(),
            }
        }
    }

    /// Processes left mouse button press/release, starting a window grab when `can_start_grab` is true.
    pub fn on_left_button(
        &mut self,
        pressed: bool,
        can_start_grab: bool,
        pos: [f32; 2],
    ) -> Vec<PointerAction> {
        self.cursor_pos = pos;

        if self.is_orbiting() {
            return Vec::new();
        }

        if pressed {
            if can_start_grab {
                self.grabbing_window = true;
                vec![PointerAction::BeginWindowGrab]
            } else {
                vec![PointerAction::PassButton {
                    button: MouseButton::Left,
                    pressed: true,
                }]
            }
        } else if self.grabbing_window {
            self.grabbing_window = false;
            vec![PointerAction::EndWindowGrab]
        } else {
            vec![PointerAction::PassButton {
                button: MouseButton::Left,
                pressed: false,
            }]
        }
    }

    /// Processes middle or side mouse buttons when neither orbiting nor grabbing a window.
    pub fn on_middle_or_side_button(
        &mut self,
        button: MouseButton,
        pressed: bool,
    ) -> Vec<PointerAction> {
        if self.is_orbiting() || self.is_grabbing_window() {
            return Vec::new();
        }
        vec![PointerAction::PassButton { button, pressed }]
    }

    /// Routes scroll wheel deltas to FOV zoom (`Right-Hold` or `Ctrl+Shift`), depth (`Alt`),
    /// curvature (`Ctrl`), or OS passthrough.
    pub fn on_scroll(&mut self, delta_x: f32, delta_y: f32) -> PointerAction {
        if self.is_grabbing_window() {
            return PointerAction::None;
        }
        match &mut self.right_state {
            RightButtonState::PendingRightClick { suppress_menu, .. } => {
                *suppress_menu = true;
                return PointerAction::AdjustFov {
                    delta_steps: delta_y,
                };
            }
            RightButtonState::Orbiting => {
                return PointerAction::AdjustFov {
                    delta_steps: delta_y,
                };
            }
            RightButtonState::Idle => {}
        }

        if self.modifiers.ctrl && self.modifiers.shift {
            PointerAction::AdjustFov {
                delta_steps: delta_y,
            }
        } else if self.modifiers.alt && self.modifiers.shift {
            PointerAction::AdjustWindowSize {
                delta_steps: delta_y,
            }
        } else if self.modifiers.alt {
            PointerAction::AdjustDepth {
                delta_steps: delta_y,
            }
        } else if self.modifiers.ctrl {
            PointerAction::AdjustCurvature {
                delta_steps: delta_y,
            }
        } else {
            PointerAction::PassScroll { delta_x, delta_y }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_click_within_threshold_opens_quick_menu() {
        let mut input = InputDisambiguator::new(GestureConfig::default());
        assert!((input.config.drag_threshold_px - 4.0).abs() < 1e-6);

        // Press enters pending state without orbiting.
        assert!(input.on_right_button(true, [200.0, 150.0]).is_empty());
        assert!(!input.is_orbiting());

        // Move exactly 4.0 px (<= threshold): still pending, no orbit.
        assert!(input.on_pointer_move([204.0, 150.0]).is_empty());
        assert!(!input.is_orbiting());

        // Move to diagonal distance sqrt(3^2 + 2^2) ~= 3.61 <= 4.0: still pending.
        assert!(input.on_pointer_move([203.0, 152.0]).is_empty());
        assert!(!input.is_orbiting());

        // Release emits OpenQuickMenu at final cursor position.
        let actions = input.on_right_button(false, [203.0, 152.0]);
        assert_eq!(
            actions,
            vec![PointerAction::OpenQuickMenu {
                cursor: [203.0, 152.0]
            }]
        );
        assert!(!input.is_orbiting());
    }

    #[test]
    fn right_drag_latches_orbit_even_when_returning_to_origin() {
        let mut input = InputDisambiguator::new(GestureConfig::default());

        assert!(input.on_right_button(true, [100.0, 100.0]).is_empty());

        // Small jitter within threshold stays pending.
        assert!(input.on_pointer_move([102.0, 100.0]).is_empty());
        assert!(!input.is_orbiting());

        // Crosses 4px threshold: emits BeginOrbit + UpdateOrbit with total delta from start_pos.
        let start_drag = input.on_pointer_move([105.0, 100.0]);
        assert_eq!(
            start_drag,
            vec![
                PointerAction::BeginOrbit,
                PointerAction::UpdateOrbit {
                    dx_px: 5.0,
                    dy_px: 0.0
                }
            ]
        );
        assert!(input.is_orbiting());

        // Loop back all the way to start_pos: stays latched in orbit!
        let back_to_origin = input.on_pointer_move([100.0, 100.0]);
        assert_eq!(
            back_to_origin,
            vec![PointerAction::UpdateOrbit {
                dx_px: -5.0,
                dy_px: 0.0
            }]
        );
        assert!(input.is_orbiting());

        // Release emits EndOrbit, NEVER OpenQuickMenu.
        let release = input.on_right_button(false, [100.0, 100.0]);
        assert_eq!(release, vec![PointerAction::EndOrbit]);
        assert!(!input.is_orbiting());
    }

    #[test]
    fn scroll_modifiers_and_orbit_guard() {
        let mut input = InputDisambiguator::default();

        // Plain scroll passes through.
        assert_eq!(
            input.on_scroll(1.5, -3.0),
            PointerAction::PassScroll {
                delta_x: 1.5,
                delta_y: -3.0
            }
        );

        // Alt + Scroll adjusts depth.
        input.set_modifiers(ModifiersState {
            alt: true,
            ctrl: false,
            shift: false,
        });
        assert_eq!(
            input.on_scroll(0.0, 2.0),
            PointerAction::AdjustDepth { delta_steps: 2.0 }
        );

        // Ctrl + Scroll adjusts curvature.
        input.set_modifiers(ModifiersState {
            alt: false,
            ctrl: true,
            shift: false,
        });
        assert_eq!(
            input.on_scroll(0.0, -1.0),
            PointerAction::AdjustCurvature { delta_steps: -1.0 }
        );

        // Ctrl + Shift + Scroll adjusts camera FOV.
        input.set_modifiers(ModifiersState {
            alt: false,
            ctrl: true,
            shift: true,
        });
        assert_eq!(
            input.on_scroll(0.0, 1.5),
            PointerAction::AdjustFov { delta_steps: 1.5 }
        );

        // Alt + Shift + Scroll uniformly scales the target window.
        input.set_modifiers(ModifiersState {
            alt: true,
            ctrl: false,
            shift: true,
        });
        assert_eq!(
            input.on_scroll(0.0, 2.0),
            PointerAction::AdjustWindowSize { delta_steps: 2.0 }
        );

        // While orbiting with Right-Hold, scroll also adjusts camera FOV.
        input.set_modifiers(ModifiersState::default());
        input.on_right_button(true, [0.0, 0.0]);
        input.on_pointer_move([10.0, 0.0]);
        assert!(input.is_orbiting());
        assert_eq!(
            input.on_scroll(0.0, 1.0),
            PointerAction::AdjustFov { delta_steps: 1.0 }
        );
    }

    #[test]
    fn right_hold_scroll_adjusts_fov_and_suppresses_quick_menu() {
        let mut input = InputDisambiguator::default();

        // Stationary Right-Hold + Scroll -> adjusts FOV and suppresses QuickMenu on release.
        assert!(input.on_right_button(true, [150.0, 150.0]).is_empty());
        assert_eq!(
            input.on_scroll(0.0, 2.0),
            PointerAction::AdjustFov { delta_steps: 2.0 }
        );
        assert!(input.on_right_button(false, [150.0, 150.0]).is_empty());

        // Right-Hold + Scroll followed by >4px drag still seamlessly transitions into orbit.
        assert!(input.on_right_button(true, [100.0, 100.0]).is_empty());
        assert_eq!(
            input.on_scroll(0.0, -1.0),
            PointerAction::AdjustFov { delta_steps: -1.0 }
        );
        let drag = input.on_pointer_move([110.0, 100.0]);
        assert!(drag.contains(&PointerAction::BeginOrbit));
        assert!(input.is_orbiting());
        assert_eq!(
            input.on_right_button(false, [110.0, 100.0]),
            vec![PointerAction::EndOrbit]
        );
    }

    #[test]
    fn left_click_grab_vs_passthrough_and_side_buttons() {
        let mut input = InputDisambiguator::default();

        // Passthrough when not on a grab bar.
        assert_eq!(
            input.on_left_button(true, false, [50.0, 60.0]),
            vec![PointerAction::PassButton {
                button: MouseButton::Left,
                pressed: true
            }]
        );
        assert!(!input.is_grabbing_window());
        assert_eq!(input.on_pointer_move([55.0, 62.0]), vec![PointerAction::PassMove]);
        assert_eq!(
            input.on_left_button(false, false, [55.0, 62.0]),
            vec![PointerAction::PassButton {
                button: MouseButton::Left,
                pressed: false
            }]
        );

        // Grab bar drag when can_start_grab = true.
        assert_eq!(
            input.on_left_button(true, true, [300.0, 20.0]),
            vec![PointerAction::BeginWindowGrab]
        );
        assert!(input.is_grabbing_window());
        assert_eq!(input.cursor_pos(), [300.0, 20.0]);

        assert_eq!(
            input.on_pointer_move([320.0, 35.0]),
            vec![PointerAction::UpdateWindowGrab {
                dx_px: 20.0,
                dy_px: 15.0
            }]
        );
        // Scroll and side buttons are suppressed during grab.
        assert_eq!(input.on_scroll(0.0, 1.0), PointerAction::None);
        assert!(input.on_middle_or_side_button(MouseButton::Back, true).is_empty());

        assert_eq!(
            input.on_left_button(false, false, [320.0, 35.0]),
            vec![PointerAction::EndWindowGrab]
        );
        assert!(!input.is_grabbing_window());

        // Side button passes through once idle.
        assert_eq!(
            input.on_middle_or_side_button(MouseButton::Forward, true),
            vec![PointerAction::PassButton {
                button: MouseButton::Forward,
                pressed: true
            }]
        );
    }
}
