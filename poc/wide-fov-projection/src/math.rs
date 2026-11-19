use glam::{Mat4, Quat, Vec3};

/// Projection & camera state for the stationary spatial desktop viewport.
#[derive(Debug, Clone)]
pub struct CameraState {
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub target_yaw_rad: f32,
    pub target_pitch_rad: f32,
    /// Simultaneous horizontal FOV in degrees (75..=155).
    pub fov_deg: f32,
    pub target_fov_deg: f32,
    /// General Panini parameter d in [0.0, 1.0].
    /// 0.0 = pure rectilinear perspective; 1.0 = cylindrical-stereographic Panini.
    pub panini_d: f32,
    pub target_panini_d: f32,
    /// Viewport width / height aspect ratio.
    pub aspect: f32,
}

impl Default for CameraState {
    fn default() -> Self {
        Self {
            yaw_rad: 0.0,
            pitch_rad: 0.0,
            target_yaw_rad: 0.0,
            target_pitch_rad: 0.0,
            fov_deg: 105.0,
            target_fov_deg: 105.0,
            panini_d: 0.60,
            target_panini_d: 0.60,
            aspect: 16.0 / 10.0,
        }
    }
}

impl CameraState {
    pub const Z_NEAR: f32 = 0.05;
    pub const Z_FAR: f32 = 100.0;

    /// Smoothly converges camera angles, FOV, and Panini parameter toward targets.
    pub fn update(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        // Exponential smoothing (~22 Hz convergence) feels responsive without jitter.
        let alpha = 1.0 - (-22.0 * dt).exp();
        self.yaw_rad += (self.target_yaw_rad - self.yaw_rad) * alpha;
        self.pitch_rad += (self.target_pitch_rad - self.pitch_rad) * alpha;
        self.fov_deg += (self.target_fov_deg - self.fov_deg) * alpha;
        self.panini_d += (self.target_panini_d - self.panini_d) * alpha;
    }

    pub fn add_orbit_delta(&mut self, dx_px: f32, dy_px: f32, sensitivity: f32) {
        let max_yaw = 95.0_f32.to_radians();
        let max_pitch = 48.0_f32.to_radians();
        self.target_yaw_rad = (self.target_yaw_rad + dx_px * sensitivity).clamp(-max_yaw, max_yaw);
        self.target_pitch_rad =
            (self.target_pitch_rad - dy_px * sensitivity).clamp(-max_pitch, max_pitch);
    }

    pub fn adjust_fov(&mut self, delta_deg: f32) {
        self.target_fov_deg = (self.target_fov_deg + delta_deg).clamp(75.0, 155.0);
    }

    pub fn adjust_panini_d(&mut self, delta: f32) {
        self.target_panini_d = (self.target_panini_d + delta).clamp(0.0, 1.0);
    }

    pub fn reset_view(&mut self) {
        self.target_yaw_rad = 0.0;
        self.target_pitch_rad = 0.0;
    }

    pub fn apply_preset(&mut self, fov_deg: f32, panini_d: f32) {
        self.target_fov_deg = fov_deg.clamp(75.0, 155.0);
        self.target_panini_d = panini_d.clamp(0.0, 1.0);
    }

    /// World-space rotation of the stationary camera.
    /// Positive yaw rotates right (+X); positive pitch tilts upward (+Y).
    pub fn cam_rot(&self) -> Quat {
        Quat::from_rotation_y(-self.yaw_rad) * Quat::from_rotation_x(self.pitch_rad)
    }

    /// View matrix transforming world space into camera view space (-Z forward).
    pub fn view_matrix(&self) -> Mat4 {
        Mat4::from_quat(self.cam_rot().conjugate())
    }

    /// Normalized Panini half-width corresponding to `fov_deg / 2`.
    pub fn u_max(&self) -> f32 {
        let half_fov = 0.5 * self.fov_deg.to_radians();
        let d = self.panini_d;
        ((d + 1.0) / (d + half_fov.cos())) * half_fov.sin()
    }

    /// Forward General Panini projection from 3D world position to NDC (x_ndc, y_ndc, view_dist).
    /// Matches the vertex shaders in `panel.wgsl` and `grid.wgsl` byte-for-byte.
    pub fn project_world_to_ndc(&self, world_pos: Vec3) -> Option<Vec3> {
        let p_v = self.view_matrix().transform_point3(world_pos);
        let r_xz = (p_v.x * p_v.x + p_v.z * p_v.z).sqrt();
        let d = self.panini_d;
        let clip_w = (d * r_xz - p_v.z) / (d + 1.0);
        if clip_w <= Self::Z_NEAR {
            return None;
        }
        let u_max = self.u_max();
        let x_ndc = (p_v.x / u_max) / clip_w;
        let y_ndc = (p_v.y * self.aspect / u_max) / clip_w;
        Some(Vec3::new(x_ndc, y_ndc, p_v.length()))
    }

    /// Exact closed-form analytical inverse of General Panini projection.
    /// Converts a viewport pixel coordinate `(px, py)` into a unit 3D world-space ray direction.
    pub fn unproject_pixel_to_world_ray(
        &self,
        px: f32,
        py: f32,
        viewport_w: f32,
        viewport_h: f32,
    ) -> Vec3 {
        let x_ndc = (2.0 * px / viewport_w.max(1.0)) - 1.0;
        let y_ndc = 1.0 - (2.0 * py / viewport_h.max(1.0));

        let u_max = self.u_max();
        let u_p = x_ndc * u_max;
        let v_p = y_ndc * u_max / self.aspect.max(1e-4);

        let d = self.panini_d;
        let k = u_p / (d + 1.0);
        let k2 = k * k;
        let disc = (1.0 + k2 * (1.0 - d * d)).max(0.0);
        let cos_theta = (-k2 * d + disc.sqrt()) / (1.0 + k2);
        let sin_theta = k * (d + cos_theta);
        let s = (d + 1.0) / (d + cos_theta);
        let tan_phi = v_p / s;

        let r_view = Vec3::new(sin_theta, tan_phi, -cos_theta).normalize();
        (self.cam_rot() * r_view).normalize()
    }
}

/// Geometry and texture specification for a floating spatial desktop panel.
#[derive(Debug, Clone)]
pub struct PanelSpec {
    pub name: &'static str,
    pub azimuth_deg: f32,
    pub elevation_deg: f32,
    pub radius_m: f32,
    pub width_m: f32,
    pub height_m: f32,
    pub tex_width: u32,
    pub tex_height: u32,
}

/// Result of raycasting against a panel surface.
#[derive(Debug, Clone, Copy)]
pub struct PanelHit {
    pub distance: f32,
    pub u: f32,
    pub v: f32,
    pub pixel_x: f32,
    pub pixel_y: f32,
}

impl PanelSpec {
    pub fn panel_rot(&self) -> Quat {
        Quat::from_rotation_y(-self.azimuth_deg.to_radians())
            * Quat::from_rotation_x(self.elevation_deg.to_radians())
    }

    /// Evaluates the exact 3D world position for normalized panel UV `(u, v)`.
    /// Supports UV slightly outside `[0, 1]` for rendering the outer frosted-glass bezel.
    pub fn surface_point_world(&self, u: f32, v: f32, curvature: f32) -> Vec3 {
        let s = (u - 0.5) * self.width_m;
        let t = (0.5 - v) * self.height_m;
        let curvature = curvature.clamp(0.0, 1.0);

        let p_loc = if curvature < 1e-4 {
            Vec3::new(s, t, -self.radius_m)
        } else {
            let r_cyl = self.radius_m / curvature;
            let c_z = r_cyl - self.radius_m;
            let alpha = s / r_cyl;
            Vec3::new(r_cyl * alpha.sin(), t, c_z - r_cyl * alpha.cos())
        };

        self.panel_rot() * p_loc
    }

    /// Exact ray-panel intersection for both flat quads and curved cylindrical patches.
    pub fn intersect_ray(&self, world_ray_dir: Vec3, curvature: f32) -> Option<PanelHit> {
        let r_loc = self.panel_rot().conjugate() * world_ray_dir.normalize();
        let curvature = curvature.clamp(0.0, 1.0);

        let (t_hit, u, v) = if curvature < 1e-4 {
            if r_loc.z >= -1e-6 {
                return None;
            }
            let t_hit = -self.radius_m / r_loc.z;
            let hit = r_loc * t_hit;
            let u = hit.x / self.width_m + 0.5;
            let v = 0.5 - hit.y / self.height_m;
            (t_hit, u, v)
        } else {
            let r_cyl = self.radius_m / curvature;
            let c_z = r_cyl - self.radius_m;
            let a = r_loc.x * r_loc.x + r_loc.z * r_loc.z;
            if a <= 1e-8 {
                return None;
            }
            let b = -2.0 * c_z * r_loc.z;
            let c = c_z * c_z - r_cyl * r_cyl;
            let disc = b * b - 4.0 * a * c;
            if disc < 0.0 {
                return None;
            }
            let t_hit = (-b + disc.sqrt()) / (2.0 * a);
            if t_hit <= 0.0 {
                return None;
            }
            let hit = r_loc * t_hit;
            let alpha = hit.x.atan2(c_z - hit.z);
            let s = alpha * r_cyl;
            let u = s / self.width_m + 0.5;
            let v = 0.5 - hit.y / self.height_m;
            (t_hit, u, v)
        };

        if t_hit > 0.0 && (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
            Some(PanelHit {
                distance: t_hit,
                u,
                v,
                pixel_x: u * self.tex_width as f32,
                pixel_y: v * self.tex_height as f32,
            })
        } else {
            None
        }
    }
}

/// Returns the default 5-panel ~160-degree spatial cockpit workspace layout.
pub fn default_cockpit_panels() -> Vec<PanelSpec> {
    vec![
        PanelSpec {
            name: "VS Code (Center)",
            azimuth_deg: 0.0,
            elevation_deg: 0.0,
            radius_m: 1.25,
            width_m: 0.96,
            height_m: 0.54,
            tex_width: 1920,
            tex_height: 1080,
        },
        PanelSpec {
            name: "Blueprint Docs (Left)",
            azimuth_deg: -46.0,
            elevation_deg: 0.0,
            radius_m: 1.25,
            width_m: 0.92,
            height_m: 0.5175,
            tex_width: 1920,
            tex_height: 1080,
        },
        PanelSpec {
            name: "Cargo Terminal (Right)",
            azimuth_deg: 46.0,
            elevation_deg: 0.0,
            radius_m: 1.25,
            width_m: 0.92,
            height_m: 0.5175,
            tex_width: 1920,
            tex_height: 1080,
        },
        PanelSpec {
            name: "Notes (Far Left)",
            azimuth_deg: -76.0,
            elevation_deg: 2.0,
            radius_m: 1.32,
            width_m: 0.64,
            height_m: 0.54,
            tex_width: 1280,
            tex_height: 1080,
        },
        PanelSpec {
            name: "System Monitor (Far Right)",
            azimuth_deg: 76.0,
            elevation_deg: 2.0,
            radius_m: 1.32,
            width_m: 0.64,
            height_m: 0.54,
            tex_width: 1280,
            tex_height: 1080,
        },
    ]
}

#[derive(Debug, Clone)]
pub struct BenchmarkReport {
    pub samples_tested: usize,
    pub max_error_px: f32,
    pub mean_error_px: f32,
}

/// Evaluates analytical inverse-Panini picking accuracy across a grid of points on all visible panels.
pub fn run_accuracy_benchmark(
    cam: &CameraState,
    panels: &[PanelSpec],
    curvature: f32,
    viewport_w: f32,
    viewport_h: f32,
) -> BenchmarkReport {
    let mut samples_tested = 0usize;
    let mut max_error_px = 0.0_f32;
    let mut sum_error_px = 0.0_f32;

    for panel in panels {
        for iy in 0..5 {
            let v = 0.1 + 0.2 * (iy as f32);
            for ix in 0..5 {
                let u = 0.1 + 0.2 * (ix as f32);
                let world_pt = panel.surface_point_world(u, v, curvature);
                let Some(ndc) = cam.project_world_to_ndc(world_pt) else {
                    continue;
                };
                if ndc.x.abs() > 0.98 || ndc.y.abs() > 0.98 {
                    continue;
                }

                let screen_x = (ndc.x + 1.0) * 0.5 * viewport_w;
                let screen_y = (1.0 - ndc.y) * 0.5 * viewport_h;
                let ray = cam.unproject_pixel_to_world_ray(screen_x, screen_y, viewport_w, viewport_h);

                if let Some(hit) = panel.intersect_ray(ray, curvature) {
                    let expected_x = u * panel.tex_width as f32;
                    let expected_y = v * panel.tex_height as f32;
                    let err_px =
                        ((hit.pixel_x - expected_x).powi(2) + (hit.pixel_y - expected_y).powi(2)).sqrt();
                    max_error_px = max_error_px.max(err_px);
                    sum_error_px += err_px;
                    samples_tested += 1;
                }
            }
        }
    }

    let mean_error_px = if samples_tested > 0 {
        sum_error_px / samples_tested as f32
    } else {
        0.0
    };

    BenchmarkReport {
        samples_tested,
        max_error_px,
        mean_error_px,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analytical_inverse_panini_matches_forward_projection() {
        let mut cam = CameraState::default();
        let panels = default_cockpit_panels();

        for &fov in &[85.0_f32, 105.0, 125.0, 145.0, 155.0] {
            for &d in &[0.0_f32, 0.4, 0.75, 1.0] {
                for &curvature in &[0.0_f32, 0.6, 1.0] {
                    cam.fov_deg = fov;
                    cam.panini_d = d;
                    cam.yaw_rad = 0.25;
                    cam.pitch_rad = -0.10;
                    cam.aspect = 1920.0 / 1080.0;

                    let report = run_accuracy_benchmark(&cam, &panels, curvature, 1920.0, 1080.0);
                    assert!(
                        report.samples_tested > 10,
                        "Expected visible panel samples for fov={fov}, d={d}"
                    );
                    assert!(
                        report.max_error_px < 0.1,
                        "Expected < 0.1 px error, got {} px (fov={fov}, d={d}, curv={curvature})",
                        report.max_error_px
                    );
                }
            }
        }
    }

    #[test]
    fn camera_smoothing_converges_and_resets() {
        let mut cam = CameraState::default();
        cam.add_orbit_delta(150.0, -40.0, 0.0025);
        for _ in 0..120 {
            cam.update(1.0 / 60.0);
        }
        assert!((cam.yaw_rad - cam.target_yaw_rad).abs() < 1e-4);
        assert!((cam.pitch_rad - cam.target_pitch_rad).abs() < 1e-4);

        cam.reset_view();
        for _ in 0..120 {
            cam.update(1.0 / 60.0);
        }
        assert!(cam.yaw_rad.abs() < 1e-4);
        assert!(cam.pitch_rad.abs() < 1e-4);
    }
}
