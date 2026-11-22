//! GPU uniform structs and vertex buffer layouts shared with `assets/shaders/{panel,grid}.wgsl`.

use bytemuck::{Pod, Zeroable};
use spatial_core::{SpatialWindowPose, WindowFocusTier, WindowSurfaceId};
use spatial_scene::{GridVertex, PanelVertex};

/// Per-panel render descriptor supplied to [`crate::SpatialRenderer::render_frame`].
#[derive(Debug, Clone, Copy)]
pub struct RenderPanelInput<'a> {
    pub id: WindowSurfaceId,
    pub pose: &'a SpatialWindowPose,
    pub focus_tier: WindowFocusTier,
    pub hovered: bool,
    pub focused: bool,
    pub cas_strength: f32,
}

/// Camera and General Panini projection uniforms bound at `@group(0) @binding(0)`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct CameraUniform {
    pub view: [[f32; 4]; 4],
    /// `[panini_d, u_max, aspect, show_cas]`
    pub proj_params: [f32; 4],
    /// `[z_near, z_far, gamma_encode, _pad]`
    pub depth_params: [f32; 4],
}

/// Per-panel style, focus, and CAS uniforms bound at `@group(1) @binding(0)`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct PanelUniform {
    /// `[hover_u, hover_v, hover_active, brightness_gain]`
    pub hover_state: [f32; 4],
    /// `[is_focused, is_hovered, cas_strength, panel_aspect]`
    pub style_state: [f32; 4],
    /// `[tex_w, tex_h, corner_radius, border_width]`
    pub metrics: [f32; 4],
}

/// Returns the `wgpu::VertexBufferLayout` matching [`PanelVertex`] (`position`, `normal`, `uv`).
pub fn panel_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRIBS: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x3,
        2 => Float32x2
    ];
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<PanelVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRIBS,
    }
}

/// Returns the `wgpu::VertexBufferLayout` matching [`GridVertex`] (`position`, `color`).
pub fn grid_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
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
