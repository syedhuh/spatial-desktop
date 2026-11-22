//! 3D spatial environment, horizon grids, curved panel mesh generators, and spatial cursor geometry (`P1-04`).

use bytemuck::{Pod, Zeroable};
use glam::{Quat, Vec3};
use spatial_core::SpatialWindowPose;

pub use spatial_core::{DEFAULT_CURVATURE, GENTLE_ARC_CURVATURE};

/// Default horizontal tessellation subdivisions for curved spatial window panels (`OQ-02`).
pub const DEFAULT_PANEL_COLS: u32 = 64;
/// Default vertical tessellation subdivisions for curved spatial window panels (`OQ-02`).
pub const DEFAULT_PANEL_ROWS: u32 = 36;

/// GPU vertex format for flat and cylindrically curved window panel meshes.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct PanelVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

/// GPU vertex format for `LineList` spatial environment grids and 3D cursor rings.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct GridVertex {
    pub position: [f32; 3],
    pub color: [f32; 4],
}

/// Indexed triangle mesh representing a spatial window panel.
#[derive(Debug, Clone)]
pub struct PanelMesh {
    pub vertices: Vec<PanelVertex>,
    pub indices: Vec<u32>,
}

/// Non-indexed `LineList` vertex buffer for horizon grids and 3D cursor geometry.
#[derive(Debug, Clone)]
pub struct LineMesh {
    pub vertices: Vec<GridVertex>,
}

/// Computes the world-space `(center, panel_rot)` frame from `SpatialWindowPose`,
/// matching `spatial-wm` analytical raycasting 1-to-1.
#[inline]
fn panel_frame(pose: &SpatialWindowPose) -> (Vec3, Quat) {
    let base_rot =
        Quat::from_rotation_y(-pose.azimuth_rad) * Quat::from_rotation_x(pose.elevation_rad);
    let center = base_rot * Vec3::new(0.0, 0.0, -pose.radius_m);
    let tilt_rot = Quat::from_rotation_y(-pose.local_yaw_tilt_rad)
        * Quat::from_rotation_x(pose.local_pitch_tilt_rad);
    let panel_rot = base_rot * tilt_rot;
    (center, panel_rot)
}

/// Evaluates the exact world-space `(position, inward_normal)` on a window panel at normalized `(u, v)` in `[0, 1]^2`.
///
/// Matches the canonical `spatial-wm` ray-plane / ray-cylinder intersection contract 1-to-1.
pub fn evaluate_panel_surface_world(pose: &SpatialWindowPose, u: f32, v: f32) -> (Vec3, Vec3) {
    let (center, panel_rot) = panel_frame(pose);
    let s = (u - 0.5) * pose.size_m[0];
    let t = (0.5 - v) * pose.size_m[1];
    let k = pose.curvature.clamp(0.0, 1.0);

    let (local_pos, local_normal) = if k < 1e-4 {
        (Vec3::new(s, t, 0.0), Vec3::Z)
    } else {
        let r_cyl = pose.radius_m / k;
        let alpha = s / r_cyl;
        (
            Vec3::new(r_cyl * alpha.sin(), t, r_cyl * (1.0 - alpha.cos())),
            Vec3::new(-alpha.sin(), 0.0, alpha.cos()),
        )
    };

    let world_pos = center + panel_rot * local_pos;
    let world_normal = (panel_rot * local_normal).normalize();
    (world_pos, world_normal)
}

/// Builds a subdivided `PanelMesh` with `(cols + 1) * (rows + 1)` vertices and `cols * rows * 6`
/// indices, wound counter-clockwise when viewed from the camera origin `(0, 0, 0)` looking `-Z`.
pub fn build_panel_mesh(pose: &SpatialWindowPose, cols: u32, rows: u32) -> PanelMesh {
    let cols = cols.max(1);
    let rows = rows.max(1);
    let stride = cols + 1;

    let mut vertices = Vec::with_capacity(((cols + 1) * (rows + 1)) as usize);
    for iy in 0..=rows {
        let v = iy as f32 / rows as f32;
        for ix in 0..=cols {
            let u = ix as f32 / cols as f32;
            let (position, normal) = evaluate_panel_surface_world(pose, u, v);
            vertices.push(PanelVertex {
                position: position.to_array(),
                normal: normal.to_array(),
                uv: [u, v],
            });
        }
    }

    let mut indices = Vec::with_capacity((cols * rows * 6) as usize);
    for iy in 0..rows {
        for ix in 0..cols {
            let i0 = iy * stride + ix;
            let i1 = i0 + 1;
            let i2 = i0 + stride;
            let i3 = i2 + 1;
            // Counter-clockwise winding facing camera origin.
            indices.extend_from_slice(&[i0, i2, i1, i1, i2, i3]);
        }
    }

    PanelMesh { vertices, indices }
}

/// Builds a minimalist dark-mode 3D spatial horizon grid (`LineList` segments) with concentric
/// floor rings, radial azimuth spokes subdivided for smooth Panini bending, and a subtle horizon ring.
pub fn build_spatial_horizon_grid(radius_m: f32, step_m: f32, y_floor_m: f32) -> LineMesh {
    let max_r = radius_m.max(0.5);
    let step = step_m.max(0.1);
    let mut vertices = Vec::new();

    let push_circle = |verts: &mut Vec<GridVertex>, r: f32, y: f32, segments: usize, color: [f32; 4]| {
        for i in 0..segments {
            let a0 = std::f32::consts::TAU * (i as f32 / segments as f32);
            let a1 = std::f32::consts::TAU * ((i + 1) as f32 / segments as f32);
            verts.push(GridVertex {
                position: [r * a0.sin(), y, -r * a0.cos()],
                color,
            });
            verts.push(GridVertex {
                position: [r * a1.sin(), y, -r * a1.cos()],
                color,
            });
        }
    };

    // Concentric floor circles out to `max_r`.
    let ring_count = (max_r / step).floor().max(1.0) as usize;
    for ring_idx in 1..=ring_count {
        let r = (ring_idx as f32 * step).min(max_r);
        let t = r / max_r;
        let is_cockpit_ring = (r - 1.25).abs() < step * 0.45;
        let color = if is_cockpit_ring {
            [0.16, 0.42, 0.68, 0.55]
        } else {
            let alpha = (0.42 * (1.0 - 0.65 * t)).max(0.10);
            [0.08, 0.16, 0.28, alpha]
        };
        push_circle(&mut vertices, r, y_floor_m, 120, color);
    }

    // Radial azimuth spokes every 15 degrees, subdivided into small segments so Panini bends smoothly.
    let spoke_subdivs = 24usize;
    let r_start = (step * 0.5).min(max_r * 0.25);
    for deg_i in (0..360).step_by(15) {
        let rad = (deg_i as f32).to_radians();
        let dx = rad.sin();
        let dz = -rad.cos();
        let color = if deg_i == 0 {
            [0.24, 0.54, 0.88, 0.55]
        } else if deg_i == 90 || deg_i == 270 {
            [0.16, 0.34, 0.56, 0.38]
        } else {
            [0.08, 0.14, 0.24, 0.28]
        };

        for s in 0..spoke_subdivs {
            let r0 = r_start + (max_r - r_start) * (s as f32 / spoke_subdivs as f32);
            let r1 = r_start + (max_r - r_start) * ((s + 1) as f32 / spoke_subdivs as f32);
            vertices.push(GridVertex {
                position: [dx * r0, y_floor_m, dz * r0],
                color,
            });
            vertices.push(GridVertex {
                position: [dx * r1, y_floor_m, dz * r1],
                color,
            });
        }
    }

    // Subtle eye-level horizon reference circle.
    push_circle(&mut vertices, max_r, 0.0, 144, [0.10, 0.20, 0.34, 0.24]);

    LineMesh { vertices }
}

/// Builds a depth-adaptive 3D cursor ring tangent to the curved or flat panel surface at `(u, v)`.
pub fn build_spatial_cursor_ring(
    pose: &SpatialWindowPose,
    u: f32,
    v: f32,
    ring_radius_m: f32,
) -> LineMesh {
    let (pos, normal) = evaluate_panel_surface_world(pose, u, v);
    let (_, panel_rot) = panel_frame(pose);
    let tangent_v = (panel_rot * Vec3::Y).normalize();
    let tangent_u = tangent_v.cross(normal).normalize();

    let r = ring_radius_m.max(0.002);
    let center = pos + normal * 0.0025;
    let segments = 28usize;
    let ring_color = [0.40, 0.94, 1.0, 0.95];

    let mut vertices = Vec::with_capacity(segments * 2 + 4);
    for i in 0..segments {
        let a0 = std::f32::consts::TAU * (i as f32 / segments as f32);
        let a1 = std::f32::consts::TAU * ((i + 1) as f32 / segments as f32);
        let p0 = center + (tangent_u * a0.cos() + tangent_v * a0.sin()) * r;
        let p1 = center + (tangent_u * a1.cos() + tangent_v * a1.sin()) * r;
        vertices.push(GridVertex {
            position: p0.to_array(),
            color: ring_color,
        });
        vertices.push(GridVertex {
            position: p1.to_array(),
            color: ring_color,
        });
    }

    // Subtle inner center cross lines.
    let cross_r = r * 0.35;
    let cross_color = [1.0, 1.0, 1.0, 0.95];
    vertices.push(GridVertex {
        position: (center - tangent_u * cross_r).to_array(),
        color: cross_color,
    });
    vertices.push(GridVertex {
        position: (center + tangent_u * cross_r).to_array(),
        color: cross_color,
    });
    vertices.push(GridVertex {
        position: (center - tangent_v * cross_r).to_array(),
        color: cross_color,
    });
    vertices.push(GridVertex {
        position: (center + tangent_v * cross_r).to_array(),
        color: cross_color,
    });

    LineMesh { vertices }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluate_surface_flat_and_curved_match_canonical_contract() {
        let flat = SpatialWindowPose {
            azimuth_rad: 0.0,
            elevation_rad: 0.0,
            radius_m: 1.25,
            local_yaw_tilt_rad: 0.0,
            local_pitch_tilt_rad: 0.0,
            size_m: [1.0, 0.5],
            curvature: 0.0,
        };
        let (p_center, n_center) = evaluate_panel_surface_world(&flat, 0.5, 0.5);
        assert!((p_center - Vec3::new(0.0, 0.0, -1.25)).length() < 1e-6);
        assert!((n_center - Vec3::Z).length() < 1e-6);

        let (p_right, _) = evaluate_panel_surface_world(&flat, 1.0, 0.5);
        assert!((p_right - Vec3::new(0.5, 0.0, -1.25)).length() < 1e-6);

        let curved = SpatialWindowPose {
            curvature: 1.0,
            ..flat
        };
        let (pc_edge, nc_edge) = evaluate_panel_surface_world(&curved, 1.0, 0.5);
        // Curved edge bends forward toward origin (z > -1.25) and normal tilts inward (-x).
        assert!(pc_edge.z > -1.25);
        assert!((pc_edge.length() - 1.25).abs() < 1e-5);
        assert!(nc_edge.x < 0.0 && nc_edge.z > 0.0);
        // Normal points directly toward origin when curvature == 1.0 and no local tilt.
        let to_origin = (-pc_edge).normalize();
        assert!((nc_edge - to_origin).length() < 1e-5);
    }

    #[test]
    fn build_panel_mesh_counts_normals_and_ccw_winding() {
        let pose = SpatialWindowPose::cockpit_slot(-35.0, 1.35, 0.96, 0.54);
        let mesh = build_panel_mesh(&pose, 64, 36);

        assert_eq!(mesh.vertices.len(), (64 + 1) * (36 + 1));
        assert_eq!(mesh.indices.len(), 64 * 36 * 6);

        // Verify all vertex normals face toward origin (dot(pos, normal) < 0).
        for v in &mesh.vertices {
            let p = Vec3::from_array(v.position);
            let n = Vec3::from_array(v.normal);
            assert!((n.length() - 1.0).abs() < 1e-4);
            assert!(
                p.dot(n) < 0.0,
                "Expected inward normal toward origin, got pos={p:?}, normal={n:?}"
            );
        }

        // Verify CCW triangle geometric normal agrees with inward vertex normal.
        for tri in mesh.indices.chunks_exact(3) {
            let p0 = Vec3::from_array(mesh.vertices[tri[0] as usize].position);
            let p1 = Vec3::from_array(mesh.vertices[tri[1] as usize].position);
            let p2 = Vec3::from_array(mesh.vertices[tri[2] as usize].position);
            let face_n = (p1 - p0).cross(p2 - p0).normalize();
            let vert_n = Vec3::from_array(mesh.vertices[tri[0] as usize].normal);
            assert!(
                face_n.dot(vert_n) > 0.95,
                "CCW face normal {face_n:?} must align with inward normal {vert_n:?}"
            );
        }
    }

    #[test]
    fn horizon_grid_and_cursor_ring_produce_valid_line_lists() {
        let grid = build_spatial_horizon_grid(6.0, 1.0, -0.65);
        assert!(!grid.vertices.is_empty());
        assert_eq!(grid.vertices.len() % 2, 0);

        let pose = SpatialWindowPose::default();
        let ring = build_spatial_cursor_ring(&pose, 0.5, 0.5, 0.02);
        assert!(!ring.vertices.is_empty());
        assert_eq!(ring.vertices.len() % 2, 0);

        let (center_pos, _) = evaluate_panel_surface_world(&pose, 0.5, 0.5);
        for v in &ring.vertices {
            let d = (Vec3::from_array(v.position) - center_pos).length();
            assert!(d <= 0.025, "Cursor ring vertex too far from surface hit: {d}");
        }
    }
}
