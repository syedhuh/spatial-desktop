//! Stationary orbit camera and General Panini / Rectilinear wide-FOV math (`P1-02`, `P1-03`).

mod spring;

use glam::{Mat4, Quat, Vec3};
use spatial_core::{
    CameraAutoReturnMode, Ray3D, DEFAULT_FOCUSED_FOV_DEG, DEFAULT_OVERVIEW_FOV_DEG,
    DEFAULT_PANINI_D, MAX_FOV_DEG, MIN_FOV_DEG,
};

use self::spring::CriticallyDampedSpring;

pub use spatial_core::{
    DEFAULT_FOCUSED_FOV_DEG as FOCUSED_FOV_DEG, DEFAULT_OVERVIEW_FOV_DEG as OVERVIEW_FOV_DEG,
    DEFAULT_PANINI_D as PANINI_D_DEFAULT, MAX_FOV_DEG as FOV_MAX_DEG, MIN_FOV_DEG as FOV_MIN_DEG,
};

/// Maximum horizontal orbit yaw angle in radians (~95 degrees left/right).
const MAX_YAW_RAD: f32 = 95.0 * std::f32::consts::PI / 180.0;
/// Maximum vertical orbit pitch angle in radians (~48 degrees up/down).
const MAX_PITCH_RAD: f32 = 48.0 * std::f32::consts::PI / 180.0;

/// Natural angular frequency (rad/s) for interactive mouse orbit smoothing.
const ORBIT_OMEGA_RAD_S: f32 = 30.0;
/// Natural angular frequency (rad/s) for auto-return tether/timeout pull-back.
const AUTO_RETURN_OMEGA_RAD_S: f32 = 12.0;
/// Natural angular frequency (rad/s) for FOV and Panini parameter transitions.
const LENS_OMEGA_RAD_S: f32 = 22.0;

/// Default near clipping distance in virtual meters.
pub const DEFAULT_NEAR_M: f32 = 0.05;
/// Default far clipping distance in virtual meters.
pub const DEFAULT_FAR_M: f32 = 100.0;

/// Pre-tuned projection presets covering focused coding, balanced cockpit, and wide overview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectionPreset {
    /// Pure rectilinear perspective (`d = 0.0`) at focused reading FOV (`68 deg`).
    Rectilinear,
    /// Moderate General Panini (`d = 0.75`) at `110 deg` FOV.
    #[default]
    BalancedPanini,
    /// Full cylindrical-stereographic Panini (`d = 1.0`) at `150 deg` wrap-around FOV (`OQ-02`).
    WideCockpitPanini,
}

/// Immutable snapshot of camera view and General Panini projection parameters for a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaniniParams {
    /// View matrix transforming world coordinates into camera view space (`+X` right, `+Y` up, `-Z` forward).
    pub view: Mat4,
    /// Camera right unit vector in world space.
    pub view_basis_right: Vec3,
    /// Camera up unit vector in world space.
    pub view_basis_up: Vec3,
    /// Camera forward unit vector in world space (`-Z` rotated by camera orientation).
    pub view_basis_forward: Vec3,
    /// Effective vertical field of view in radians at the horizontal center meridian.
    pub vfov_rad: f32,
    /// Configured horizontal field of view in radians.
    pub hfov_rad: f32,
    /// General Panini compression factor `d` in `[0.0, 1.0]`.
    pub panini_d: f32,
    /// Viewport width / height aspect ratio.
    pub aspect: f32,
    /// Near clipping plane distance (meters).
    pub near: f32,
    /// Far clipping plane distance (meters).
    pub far: f32,
}

impl PaniniParams {
    /// Normalized Panini horizontal half-extent corresponding to `hfov_rad * 0.5`.
    pub fn u_max(&self) -> f32 {
        panini_u_max(self.hfov_rad, self.panini_d)
    }
}

/// Computes the normalized Panini half-width `u_max` for `hfov_rad` and `panini_d`.
#[inline]
fn panini_u_max(hfov_rad: f32, panini_d: f32) -> f32 {
    let half_fov = 0.5 * hfov_rad;
    let d = panini_d.clamp(0.0, 1.0);
    ((d + 1.0) / (d + half_fov.cos())) * half_fov.sin()
}

/// Stationary virtual camera fixed at world origin `(0, 0, 0)` with critically damped orbit smoothing
/// and exact forward/inverse General Panini projection.
#[derive(Debug, Clone)]
pub struct OrbitCamera {
    yaw: CriticallyDampedSpring,
    pitch: CriticallyDampedSpring,
    fov_deg: CriticallyDampedSpring,
    panini_d: CriticallyDampedSpring,
    auto_return_mode: CameraAutoReturnMode,
    dragging: bool,
    idle_secs: f32,
    auto_returning: bool,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self::new()
    }
}

impl OrbitCamera {
    /// Creates a new stationary orbit camera at `(yaw=0, pitch=0)` with `OQ-02` wide cockpit defaults.
    pub fn new() -> Self {
        Self {
            yaw: CriticallyDampedSpring::new(0.0),
            pitch: CriticallyDampedSpring::new(0.0),
            fov_deg: CriticallyDampedSpring::new(115.0_f32.clamp(MIN_FOV_DEG, MAX_FOV_DEG)),
            panini_d: CriticallyDampedSpring::new(DEFAULT_PANINI_D),
            auto_return_mode: CameraAutoReturnMode::default(),
            dragging: false,
            idle_secs: 0.0,
            auto_returning: false,
        }
    }

    /// Current smoothed horizontal yaw angle in radians (`+` looks right).
    pub fn yaw_rad(&self) -> f32 {
        self.yaw.value
    }

    /// Current smoothed vertical pitch angle in radians (`+` looks up).
    pub fn pitch_rad(&self) -> f32 {
        self.pitch.value
    }

    /// Current smoothed horizontal field of view in degrees.
    pub fn fov_deg(&self) -> f32 {
        self.fov_deg.value
    }

    /// Current smoothed General Panini compression parameter `d` in `[0.0, 1.0]`.
    pub fn panini_d(&self) -> f32 {
        self.panini_d.value
    }

    /// Active auto-return policy.
    pub fn auto_return_mode(&self) -> CameraAutoReturnMode {
        self.auto_return_mode
    }

    /// Updates the camera auto-return policy and resets the inactivity timer.
    pub fn set_auto_return_mode(&mut self, mode: CameraAutoReturnMode) {
        self.auto_return_mode = mode;
        self.idle_secs = 0.0;
        self.auto_returning = false;
    }

    /// Applies mouse-drag orbit delta in pixels scaled by `sensitivity` (radians/pixel).
    pub fn apply_orbit_delta(&mut self, dx_px: f32, dy_px: f32, sensitivity: f32) {
        self.yaw.target = (self.yaw.target + dx_px * sensitivity).clamp(-MAX_YAW_RAD, MAX_YAW_RAD);
        self.pitch.target =
            (self.pitch.target - dy_px * sensitivity).clamp(-MAX_PITCH_RAD, MAX_PITCH_RAD);
        self.idle_secs = 0.0;
        self.auto_returning = false;
    }

    /// Marks whether the user is currently holding right-click orbit drag.
    pub fn set_dragging(&mut self, dragging: bool) {
        self.dragging = dragging;
        if dragging {
            self.idle_secs = 0.0;
            self.auto_returning = false;
        }
    }

    /// Smoothly adjusts target horizontal FOV in degrees within `[MIN_FOV_DEG, MAX_FOV_DEG]`.
    pub fn adjust_fov_deg(&mut self, delta_deg: f32) {
        self.fov_deg.target = (self.fov_deg.target + delta_deg).clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        self.idle_secs = 0.0;
    }

    /// Sets horizontal FOV immediately in degrees, clamped to `[MIN_FOV_DEG, MAX_FOV_DEG]`.
    pub fn set_fov_deg(&mut self, fov_deg: f32) {
        self.fov_deg.snap(fov_deg.clamp(MIN_FOV_DEG, MAX_FOV_DEG));
        self.idle_secs = 0.0;
    }

    /// Sets General Panini `d` immediately, clamped to `[0.0, 1.0]`.
    pub fn set_panini_d(&mut self, d: f32) {
        self.panini_d.snap(d.clamp(0.0, 1.0));
        self.idle_secs = 0.0;
    }

    /// Transitions smoothly toward the specified projection preset.
    pub fn apply_preset(&mut self, preset: ProjectionPreset) {
        let (fov, d) = match preset {
            ProjectionPreset::Rectilinear => (DEFAULT_FOCUSED_FOV_DEG, 0.0),
            ProjectionPreset::BalancedPanini => (110.0, 0.75),
            ProjectionPreset::WideCockpitPanini => (DEFAULT_OVERVIEW_FOV_DEG, DEFAULT_PANINI_D),
        };
        self.fov_deg.target = fov.clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        self.panini_d.target = d.clamp(0.0, 1.0);
        self.idle_secs = 0.0;
    }

    /// Smoothly returns camera yaw and pitch back to forward center `(0, 0)`.
    pub fn recenter(&mut self) {
        self.yaw.target = 0.0;
        self.pitch.target = 0.0;
        self.idle_secs = 0.0;
        self.auto_returning = true;
    }

    /// Advances camera springs and auto-return state by `dt_secs`.
    pub fn update(&mut self, dt_secs: f32) {
        let dt = dt_secs.clamp(0.0, 0.1);
        if dt <= 0.0 {
            return;
        }

        if !self.dragging {
            match self.auto_return_mode {
                CameraAutoReturnMode::Persistent => {}
                CameraAutoReturnMode::ElasticTether => {
                    self.yaw.target = 0.0;
                    self.pitch.target = 0.0;
                    self.auto_returning = true;
                }
                CameraAutoReturnMode::TimeoutReturn { delay_secs } => {
                    self.idle_secs += dt;
                    if self.idle_secs >= delay_secs.max(0.0) {
                        self.yaw.target = 0.0;
                        self.pitch.target = 0.0;
                        self.auto_returning = true;
                    }
                }
            }
        }

        let orbit_omega = if self.auto_returning {
            AUTO_RETURN_OMEGA_RAD_S
        } else {
            ORBIT_OMEGA_RAD_S
        };
        self.yaw.step(dt, orbit_omega);
        self.pitch.step(dt, orbit_omega);
        self.fov_deg.step(dt, LENS_OMEGA_RAD_S);
        self.panini_d.step(dt, LENS_OMEGA_RAD_S);
    }

    /// World-space rotation quaternion of the stationary camera.
    fn cam_rot(&self) -> Quat {
        Quat::from_rotation_y(-self.yaw.value) * Quat::from_rotation_x(self.pitch.value)
    }

    /// View matrix transforming world space into camera view space (`-Z` forward).
    pub fn view_matrix(&self) -> Mat4 {
        Mat4::from_quat(self.cam_rot().conjugate())
    }

    /// Builds a complete `PaniniParams` snapshot for the given viewport `aspect` (`width / height`).
    pub fn projection_params(&self, aspect: f32) -> PaniniParams {
        let safe_aspect = aspect.max(1e-4);
        let rot = self.cam_rot();
        let hfov_rad = self.fov_deg.value.to_radians();
        let panini_d = self.panini_d.value.clamp(0.0, 1.0);
        let u_max = panini_u_max(hfov_rad, panini_d);
        let vfov_rad = 2.0 * (u_max / safe_aspect).atan();

        PaniniParams {
            view: Mat4::from_quat(rot.conjugate()),
            view_basis_right: rot * Vec3::X,
            view_basis_up: rot * Vec3::Y,
            view_basis_forward: rot * Vec3::NEG_Z,
            vfov_rad,
            hfov_rad,
            panini_d,
            aspect: safe_aspect,
            near: DEFAULT_NEAR_M,
            far: DEFAULT_FAR_M,
        }
    }

    /// Exact General Panini forward projection from `world_pos` to NDC `[x_ndc, y_ndc, z_ndc]`.
    ///
    /// Matches the WGSL vertex transform in `assets/shaders/panel.wgsl` and `grid.wgsl` 1-to-1.
    /// Returns `None` if the point lies at or behind the near projection threshold.
    pub fn project_world_point(&self, world_pos: Vec3, aspect: f32) -> Option<[f32; 3]> {
        let params = self.projection_params(aspect);
        let p_v = params.view.transform_point3(world_pos);
        let r_xz = (p_v.x * p_v.x + p_v.z * p_v.z).sqrt();
        let d = params.panini_d;
        let clip_w = (d * r_xz - p_v.z) / (d + 1.0);
        if clip_w <= params.near {
            return None;
        }
        let u_max = params.u_max();
        let x_ndc = (p_v.x / u_max) / clip_w;
        let y_ndc = (p_v.y * params.aspect / u_max) / clip_w;
        let z_ndc = ((params.far / (params.far - params.near)) * (clip_w - params.near)) / clip_w;
        Some([x_ndc, y_ndc, z_ndc])
    }

    /// Exact analytical inverse of `project_world_point` converting viewport pixel `(cursor_x, cursor_y)`
    /// into a unit-direction world-space `Ray3D` originating at `(0, 0, 0)`.
    pub fn screen_to_ray(
        &self,
        cursor_x: f32,
        cursor_y: f32,
        viewport_w: f32,
        viewport_h: f32,
    ) -> Ray3D {
        let safe_w = viewport_w.max(1.0);
        let safe_h = viewport_h.max(1.0);
        let aspect = safe_w / safe_h;
        let params = self.projection_params(aspect);

        let x_ndc = (2.0 * cursor_x / safe_w) - 1.0;
        let y_ndc = 1.0 - (2.0 * cursor_y / safe_h);

        let u_max = params.u_max();
        let u_p = x_ndc * u_max;
        let v_p = y_ndc * u_max / params.aspect;

        let d = params.panini_d;
        let k = u_p / (d + 1.0);
        let k2 = k * k;
        let disc = (1.0 + k2 * (1.0 - d * d)).max(0.0);
        let cos_theta = (-k2 * d + disc.sqrt()) / (1.0 + k2);
        let sin_theta = k * (d + cos_theta);
        let s = (d + 1.0) / (d + cos_theta);
        let tan_phi = v_p / s;

        let r_view = Vec3::new(sin_theta, tan_phi, -cos_theta).normalize();
        let world_dir = (self.cam_rot() * r_view).normalize();
        Ray3D {
            origin: [0.0, 0.0, 0.0],
            direction: world_dir.to_array(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_inverse_panini_roundtrip_is_sub_1e4_rad() {
        let mut cam = OrbitCamera::new();
        let w = 1920.0_f32;
        let h = 1080.0_f32;
        let aspect = w / h;

        let fovs = [55.0_f32, 68.0, 90.0, 115.0, 140.0, 160.0];
        let ds = [0.0_f32, 0.5, 1.0];
        let poses = [(0.0_f32, 0.0_f32), (0.45, -0.18), (-0.70, 0.22)];

        let mut tested = 0usize;
        let mut worst_err_rad = 0.0_f32;

        for &(yaw_target, pitch_target) in &poses {
            // Converge camera to target pose.
            cam.recenter();
            cam.apply_orbit_delta(yaw_target / 0.01, -pitch_target / 0.01, 0.01);
            for _ in 0..120 {
                cam.update(1.0 / 60.0);
            }

            for &fov in &fovs {
                for &d in &ds {
                    cam.set_fov_deg(fov);
                    cam.set_panini_d(d);

                    // Sample azimuths within the displayed FOV and vertical elevations.
                    let half_az = (fov * 0.42).to_radians();
                    for ix in -3..=3 {
                        let az = half_az * (ix as f32 / 3.0);
                        for iy in -2..=2 {
                            let el = 0.22 * (iy as f32 / 2.0);
                            let dir = (cam.cam_rot()
                                * Vec3::new(az.sin(), el.tan(), -az.cos()).normalize())
                            .normalize();
                            let world_pt = dir * 1.25;

                            let Some([x_ndc, y_ndc, z_ndc]) =
                                cam.project_world_point(world_pt, aspect)
                            else {
                                continue;
                            };
                            assert!((0.0..=1.0).contains(&z_ndc));
                            if x_ndc.abs() > 0.99 || y_ndc.abs() > 0.99 {
                                continue;
                            }

                            let cx = (x_ndc + 1.0) * 0.5 * w;
                            let cy = (1.0 - y_ndc) * 0.5 * h;
                            let ray = cam.screen_to_ray(cx, cy, w, h);
                            let recovered = Vec3::from_array(ray.direction).normalize();

                            // Use chord-length half-angle formula to avoid f32 acos(1 - ULP) cancellation.
                            let chord = (dir - recovered).length();
                            let angle_err = 2.0 * (chord * 0.5).clamp(0.0, 1.0).asin();
                            worst_err_rad = worst_err_rad.max(angle_err);
                            assert!(
                                angle_err < 1e-4,
                                "Round-trip error {angle_err} rad >= 1e-4 (fov={fov}, d={d}, az={az}, el={el})"
                            );
                            tested += 1;
                        }
                    }
                }
            }
        }

        assert!(tested > 100, "Expected > 100 tested samples, got {tested}");
        assert!(worst_err_rad < 1e-4);
    }

    #[test]
    fn clamping_enforces_fov_panini_and_orbit_bounds() {
        let mut cam = OrbitCamera::new();
        cam.set_fov_deg(10.0);
        assert!((cam.fov_deg() - MIN_FOV_DEG).abs() < 1e-6);
        cam.set_fov_deg(240.0);
        assert!((cam.fov_deg() - MAX_FOV_DEG).abs() < 1e-6);

        cam.adjust_fov_deg(500.0);
        for _ in 0..120 {
            cam.update(1.0 / 60.0);
        }
        assert!((cam.fov_deg() - MAX_FOV_DEG).abs() < 1e-3);

        cam.set_panini_d(-2.0);
        assert!((cam.panini_d() - 0.0).abs() < 1e-6);
        cam.set_panini_d(3.5);
        assert!((cam.panini_d() - 1.0).abs() < 1e-6);

        cam.apply_orbit_delta(100_000.0, -100_000.0, 0.01);
        for _ in 0..120 {
            cam.update(1.0 / 60.0);
        }
        assert!((cam.yaw_rad() - MAX_YAW_RAD).abs() < 1e-3);
        assert!((cam.pitch_rad() - MAX_PITCH_RAD).abs() < 1e-3);
    }

    #[test]
    fn auto_return_modes_behave_as_specified() {
        // 1. Persistent keeps camera angle indefinitely.
        let mut cam = OrbitCamera::new();
        cam.set_auto_return_mode(CameraAutoReturnMode::Persistent);
        cam.apply_orbit_delta(200.0, -100.0, 0.002);
        for _ in 0..180 {
            cam.update(1.0 / 60.0);
        }
        assert!(cam.yaw_rad() > 0.3);
        assert!(cam.pitch_rad() > 0.15);

        // 2. ElasticTether stays while dragging, returns to center after release.
        cam.set_auto_return_mode(CameraAutoReturnMode::ElasticTether);
        cam.set_dragging(true);
        cam.apply_orbit_delta(50.0, 0.0, 0.002);
        for _ in 0..30 {
            cam.update(1.0 / 60.0);
        }
        assert!(cam.yaw_rad() > 0.35);

        cam.set_dragging(false);
        for _ in 0..120 {
            cam.update(1.0 / 60.0);
        }
        assert!(cam.yaw_rad().abs() < 1e-3);
        assert!(cam.pitch_rad().abs() < 1e-3);

        // 3. TimeoutReturn waits for delay_secs before returning.
        cam.set_auto_return_mode(CameraAutoReturnMode::TimeoutReturn { delay_secs: 0.5 });
        cam.apply_orbit_delta(200.0, 0.0, 0.002);
        for _ in 0..15 {
            // 0.25s < 0.5s delay: should still be near 0.4 rad.
            cam.update(1.0 / 60.0);
        }
        assert!(cam.yaw_rad() > 0.3);

        for _ in 0..120 {
            // Past 0.5s delay + spring convergence.
            cam.update(1.0 / 60.0);
        }
        assert!(cam.yaw_rad().abs() < 1e-3);
    }

    #[test]
    fn projection_presets_and_recenter_converge() {
        let mut cam = OrbitCamera::new();
        cam.apply_preset(ProjectionPreset::Rectilinear);
        for _ in 0..120 {
            cam.update(1.0 / 60.0);
        }
        assert!((cam.fov_deg() - DEFAULT_FOCUSED_FOV_DEG).abs() < 1e-2);
        assert!(cam.panini_d().abs() < 1e-3);

        cam.apply_preset(ProjectionPreset::WideCockpitPanini);
        for _ in 0..120 {
            cam.update(1.0 / 60.0);
        }
        assert!((cam.fov_deg() - DEFAULT_OVERVIEW_FOV_DEG).abs() < 1e-2);
        assert!((cam.panini_d() - DEFAULT_PANINI_D).abs() < 1e-3);

        let params = cam.projection_params(16.0 / 9.0);
        assert!((params.view_basis_right.dot(Vec3::X) - 1.0).abs() < 1e-5);
        assert!((params.view_basis_forward.dot(Vec3::NEG_Z) - 1.0).abs() < 1e-5);
    }
}
