use glam::{Quat, Vec3};
use spatial_core::{Ray3D, SpatialWindowPose, WindowSurfaceHit, WindowSurfaceId};

/// Sub-region of a spatial window panel hit by a 3D ray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelHitRegion {
    ClientArea,
    GrabBar,
    CloseButton,
    ResizeEdge,
}

/// Detailed raycast result combining normalized surface hit coordinates and panel UI region.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetailedPanelHit {
    pub surface_hit: WindowSurfaceHit,
    pub region: PanelHitRegion,
}

const UV_EPS: f32 = 1e-5;

/// Computes the world-space rotation and center of a panel matching `spatial-scene` 1-to-1.
#[inline]
pub fn panel_frame(pose: &SpatialWindowPose) -> (Vec3, Quat) {
    let base_rot =
        Quat::from_rotation_y(-pose.azimuth_rad) * Quat::from_rotation_x(pose.elevation_rad);
    let center = base_rot * Vec3::new(0.0, 0.0, -pose.radius_m);
    let tilt_rot = Quat::from_rotation_y(-pose.local_yaw_tilt_rad)
        * Quat::from_rotation_x(pose.local_pitch_tilt_rad);
    let panel_rot = base_rot * tilt_rot;
    (center, panel_rot)
}

/// Evaluates the exact world-space 3D point on a panel for normalized `(u, v)` in `[0, 1]^2`.
pub fn panel_surface_point(pose: &SpatialWindowPose, u: f32, v: f32) -> Vec3 {
    let (center, panel_rot) = panel_frame(pose);
    let s = (u - 0.5) * pose.size_m[0];
    let t = (0.5 - v) * pose.size_m[1];
    let k = pose.curvature.clamp(0.0, 1.0);

    let local = if k < 1e-4 {
        Vec3::new(s, t, 0.0)
    } else {
        let r_cyl = pose.radius_m / k;
        let alpha = s / r_cyl;
        Vec3::new(r_cyl * alpha.sin(), t, r_cyl * (1.0 - alpha.cos()))
    };

    center + panel_rot * local
}

/// Classifies normalized `(u, v)` coordinates in `[0, 1]^2` into panel interaction regions.
pub fn classify_panel_region(u: f32, v: f32) -> PanelHitRegion {
    if u >= 0.94 && v <= 0.055 {
        PanelHitRegion::CloseButton
    } else if v <= 0.055 && u >= 0.02 && u < 0.94 {
        PanelHitRegion::GrabBar
    } else if u <= 0.015 || u >= 0.985 || v >= 0.98 {
        PanelHitRegion::ResizeEdge
    } else {
        PanelHitRegion::ClientArea
    }
}

/// Exact analytical ray-plane / ray-cylinder intersection against a single spatial window panel.
pub(crate) fn intersect_panel(
    id: WindowSurfaceId,
    pose: &SpatialWindowPose,
    pixel_size: [u32; 2],
    ray: Ray3D,
) -> Option<(f32, DetailedPanelHit)> {
    let ray_origin = Vec3::from_array(ray.origin);
    let ray_dir = Vec3::from_array(ray.direction).try_normalize()?;

    let (center, panel_rot) = panel_frame(pose);
    let inv_rot = panel_rot.conjugate();
    let o = inv_rot * (ray_origin - center);
    let d = inv_rot * ray_dir;

    let width = pose.size_m[0];
    let height = pose.size_m[1];
    let k = pose.curvature.clamp(0.0, 1.0);

    let hit = if k < 1e-4 {
        if d.z.abs() < 1e-6 {
            return None;
        }
        let t = -o.z / d.z;
        if t <= 1e-5 {
            return None;
        }
        let p = o + d * t;
        let u = p.x / width + 0.5;
        let v = 0.5 - p.y / height;
        if (-UV_EPS..=1.0 + UV_EPS).contains(&u) && (-UV_EPS..=1.0 + UV_EPS).contains(&v) {
            Some((t, u, v))
        } else {
            None
        }
    } else {
        let r_cyl = pose.radius_m / k;
        let a = d.x * d.x + d.z * d.z;
        if a <= 1e-8 {
            return None;
        }
        let cz = o.z - r_cyl;
        let b = 2.0 * (o.x * d.x + cz * d.z);
        let c = o.x * o.x + cz * cz - r_cyl * r_cyl;
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            return None;
        }

        let sqrt_disc = disc.sqrt();
        let inv_2a = 0.5 / a;
        let roots = [(-b - sqrt_disc) * inv_2a, (-b + sqrt_disc) * inv_2a];

        roots.into_iter().find_map(|t| {
            if t <= 1e-5 {
                return None;
            }
            let p = o + d * t;
            let alpha = p.x.atan2(r_cyl - p.z);
            let s = r_cyl * alpha;
            let u = s / width + 0.5;
            let v = 0.5 - p.y / height;
            if (-UV_EPS..=1.0 + UV_EPS).contains(&u) && (-UV_EPS..=1.0 + UV_EPS).contains(&v) {
                Some((t, u, v))
            } else {
                None
            }
        })
    }?;

    let (t, u, v) = hit;
    let surface_hit = WindowSurfaceHit::from_uv(id, u, v, pixel_size, t);
    let region = classify_panel_region(surface_hit.u, surface_hit.v);
    Some((
        t,
        DetailedPanelHit {
            surface_hit,
            region,
        },
    ))
}
