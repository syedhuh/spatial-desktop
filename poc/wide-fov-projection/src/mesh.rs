use bytemuck::{Pod, Zeroable};

use crate::math::PanelSpec;

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct PanelVertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
}

impl PanelVertex {
    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        const ATTRIBS: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
            0 => Float32x3,
            1 => Float32x2
        ];
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<PanelVertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &ATTRIBS,
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct GridVertex {
    pub position: [f32; 3],
    pub color: [f32; 4],
}

impl GridVertex {
    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        const ATTRIBS: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
            0 => Float32x3,
            1 => Float32x4
        ];
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GridVertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &ATTRIBS,
        }
    }
}

/// Margin outside `[0, 1]` UV content area reserved for the translucent glass bezel & grab pill.
pub const BEZEL_MARGIN_U: f32 = 0.018;
pub const BEZEL_MARGIN_V: f32 = 0.036;

/// Builds a subdivided 3D mesh for a floating panel (flat or cylindrical),
/// extending slightly outside `[0, 1]` UV for the surrounding glass frame.
pub fn build_panel_mesh(
    panel: &PanelSpec,
    curvature: f32,
    seg_x: u32,
    seg_y: u32,
) -> (Vec<PanelVertex>, Vec<u32>) {
    let cols = seg_x.max(1);
    let rows = seg_y.max(1);
    let stride = cols + 1;

    let u_min = -BEZEL_MARGIN_U;
    let u_max = 1.0 + BEZEL_MARGIN_U;
    let v_min = -BEZEL_MARGIN_V;
    let v_max = 1.0 + BEZEL_MARGIN_V;

    let mut vertices = Vec::with_capacity(((cols + 1) * (rows + 1)) as usize);
    for iy in 0..=rows {
        let fy = iy as f32 / rows as f32;
        let v = v_min + (v_max - v_min) * fy;
        for ix in 0..=cols {
            let fx = ix as f32 / cols as f32;
            let u = u_min + (u_max - u_min) * fx;
            let pos = panel.surface_point_world(u, v, curvature);
            vertices.push(PanelVertex {
                position: pos.to_array(),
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
            // Counter-clockwise winding facing the stationary camera.
            indices.extend_from_slice(&[i0, i2, i1, i1, i2, i3]);
        }
    }

    (vertices, indices)
}

/// Builds a minimalist spatial reference grid (concentric cockpit floor arcs, radial angle ticks,
/// and subtle horizon ring). Subdivided into small segments so Panini bends lines smoothly.
pub fn build_spatial_grid() -> Vec<GridVertex> {
    let mut verts = Vec::new();
    let floor_y = -0.62_f32;

    let push_arc = |verts: &mut Vec<GridVertex>,
                    radius: f32,
                    y: f32,
                    deg_start: f32,
                    deg_end: f32,
                    steps: usize,
                    color: [f32; 4]| {
        for i in 0..steps {
            let a0 = (deg_start + (deg_end - deg_start) * (i as f32 / steps as f32)).to_radians();
            let a1 =
                (deg_start + (deg_end - deg_start) * ((i + 1) as f32 / steps as f32)).to_radians();
            verts.push(GridVertex {
                position: [radius * a0.sin(), y, -radius * a0.cos()],
                color,
            });
            verts.push(GridVertex {
                position: [radius * a1.sin(), y, -radius * a1.cos()],
                color,
            });
        }
    };

    // Floor concentric arcs around the user's cockpit radius.
    let arc_specs = [
        (1.25_f32, [0.14, 0.34, 0.56, 0.55]),
        (2.00_f32, [0.09, 0.17, 0.28, 0.45]),
        (3.50_f32, [0.07, 0.12, 0.20, 0.35]),
        (5.50_f32, [0.05, 0.09, 0.15, 0.25]),
    ];
    for &(r, color) in &arc_specs {
        push_arc(&mut verts, r, floor_y, -105.0, 105.0, 84, color);
    }

    // Subtle radial angle ticks every 15 degrees (highlighting 0 and +-80 workspace boundary).
    for deg_i in (-105_i32..=105).step_by(15) {
        let deg = deg_i as f32;
        let rad = deg.to_radians();
        let (dx, dz) = (rad.sin(), -rad.cos());
        let color = if deg_i == 0 {
            [0.24, 0.52, 0.85, 0.55]
        } else if deg_i.abs() == 75 || deg_i.abs() == 90 {
            [0.20, 0.38, 0.60, 0.40]
        } else {
            [0.08, 0.14, 0.24, 0.32]
        };

        let r_start = 0.70_f32;
        let r_end = 5.50_f32;
        let segments = 24;
        for s in 0..segments {
            let r0 = r_start + (r_end - r_start) * (s as f32 / segments as f32);
            let r1 = r_start + (r_end - r_start) * ((s + 1) as f32 / segments as f32);
            verts.push(GridVertex {
                position: [dx * r0, floor_y, dz * r0],
                color,
            });
            verts.push(GridVertex {
                position: [dx * r1, floor_y, dz * r1],
                color,
            });
        }
    }

    // Subtle eye-level horizon arc at r = 8.0m.
    push_arc(
        &mut verts,
        8.0,
        0.0,
        -110.0,
        110.0,
        96,
        [0.10, 0.18, 0.30, 0.28],
    );

    verts
}
