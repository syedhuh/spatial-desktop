//! Critically damped second-order spring smoother for zero-overshoot camera motion.

/// Analytical critically damped spring-damper state (`zeta = 1.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CriticallyDampedSpring {
    pub value: f32,
    pub target: f32,
    pub velocity: f32,
}

impl CriticallyDampedSpring {
    /// Creates a stationary spring already converged at `initial`.
    pub const fn new(initial: f32) -> Self {
        Self {
            value: initial,
            target: initial,
            velocity: 0.0,
        }
    }

    /// Snaps both current value and target immediately, clearing velocity.
    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    /// Advances the spring analytically by `dt_secs` with natural angular frequency `omega_rad_s`.
    pub fn step(&mut self, dt_secs: f32, omega_rad_s: f32) {
        if dt_secs <= 0.0 || omega_rad_s <= 0.0 {
            return;
        }
        let delta = self.value - self.target;
        if delta.abs() < 1e-7 && self.velocity.abs() < 1e-7 {
            self.value = self.target;
            self.velocity = 0.0;
            return;
        }
        let exp = (-omega_rad_s * dt_secs).exp();
        let temp = (self.velocity + omega_rad_s * delta) * dt_secs;
        self.velocity = (self.velocity - omega_rad_s * temp) * exp;
        self.value = self.target + (delta + temp) * exp;
    }
}
