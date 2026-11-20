use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;
use winit::dpi::PhysicalSize;

use crate::interop::WgpuContext;

const BEZEL_U: f32 = 0.015;
const BEZEL_V: f32 = 0.025;

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct QuadVertex {
    position: [f32; 3],
    uv: [f32; 2],
}

impl QuadVertex {
    fn layout() -> wgpu::VertexBufferLayout<'static> {
        const ATTRIBS: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
            0 => Float32x3,
            1 => Float32x2
        ];
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<QuadVertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &ATTRIBS,
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct QuadUniform {
    mvp: [[f32; 4]; 4],
    /// [gamma_encode, panel_aspect, bezel_u, bezel_v]
    params: [f32; 4],
}

/// Renders the zero-copy imported WGC texture onto a gently rotating 3D quad.
pub struct Renderer {
    depth_view: wgpu::TextureView,
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    uniform_bg: wgpu::BindGroup,
    tex_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    vb: wgpu::Buffer,
    ib: wgpu::Buffer,
    captured_texture: Option<wgpu::Texture>,
    captured_bg: Option<wgpu::BindGroup>,
}

impl Renderer {
    pub fn new(ctx: &WgpuContext) -> Self {
        let depth_view = create_depth_view(&ctx.device, ctx.config.width, ctx.config.height);

        let uniform_data = QuadUniform {
            mvp: Mat4::IDENTITY.to_cols_array_2d(),
            params: [
                if ctx.config.format.is_srgb() { 1.0 } else { 0.0 },
                16.0 / 9.0,
                BEZEL_U,
                BEZEL_V,
            ],
        };
        let uniform_buf = ctx.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("poc01_quad_uniform"),
            contents: bytemuck::bytes_of(&uniform_data),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let uniform_bgl = ctx.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("poc01_uniform_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let uniform_bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("poc01_uniform_bg"),
            layout: &uniform_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });

        let tex_bgl = ctx.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("poc01_tex_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let shader = ctx.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("poc01_quad_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/quad.wgsl").into()),
        });

        let pipeline_layout = ctx.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("poc01_pipeline_layout"),
            bind_group_layouts: &[&uniform_bgl, &tex_bgl],
            push_constant_ranges: &[],
        });

        let pipeline = ctx.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("poc01_quad_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_main",
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[QuadVertex::layout()],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_main",
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: ctx.config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });

        let sampler = ctx.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("poc01_linear_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            lod_min_clamp: 0.0,
            lod_max_clamp: 1.0,
            compare: None,
            anisotropy_clamp: 1,
            border_color: None,
        });

        let (verts, indices) = build_quad_geometry(16.0 / 9.0);
        let vb = ctx.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("poc01_quad_vb"),
            contents: bytemuck::cast_slice(&verts),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });
        let ib = ctx.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("poc01_quad_ib"),
            contents: bytemuck::cast_slice(&indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        Self {
            depth_view,
            pipeline,
            uniform_buf,
            uniform_bg,
            tex_bgl,
            sampler,
            vb,
            ib,
            captured_texture: None,
            captured_bg: None,
        }
    }

    pub fn resize(&mut self, ctx: &mut WgpuContext, new_size: PhysicalSize<u32>) {
        if new_size.width == 0 || new_size.height == 0 {
            return;
        }
        ctx.config.width = new_size.width;
        ctx.config.height = new_size.height;
        ctx.surface.configure(&ctx.device, &ctx.config);
        self.depth_view = create_depth_view(&ctx.device, new_size.width, new_size.height);
    }

    pub fn set_captured_texture(&mut self, ctx: &WgpuContext, texture: wgpu::Texture, tex_aspect: f32) {
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("poc01_captured_bg"),
            layout: &self.tex_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });

        let (verts, _) = build_quad_geometry(tex_aspect);
        ctx.queue.write_buffer(&self.vb, 0, bytemuck::cast_slice(&verts));

        self.captured_bg = Some(bg);
        self.captured_texture = Some(texture);
    }

    pub fn release_captured_texture(&mut self) {
        self.captured_bg = None;
        self.captured_texture = None;
    }

    /// Renders a frame and returns GPU submit (+ optional GPU completion wait) duration in microseconds.
    pub fn render_frame(
        &mut self,
        ctx: &mut WgpuContext,
        angle_rad: f32,
        tex_aspect: f32,
        wait_for_gpu: bool,
    ) -> Result<f64, String> {
        let vp_aspect = (ctx.config.width as f32) / (ctx.config.height.max(1) as f32);
        let yaw = (angle_rad * 0.9).sin() * 18.0_f32.to_radians();
        let pitch = (angle_rad * 0.55).cos() * 4.0_f32.to_radians();

        let model = Mat4::from_rotation_y(yaw) * Mat4::from_rotation_x(pitch);
        let view = Mat4::look_at_rh(Vec3::new(0.0, 0.0, 2.05), Vec3::ZERO, Vec3::Y);
        let proj = Mat4::perspective_rh(46.0_f32.to_radians(), vp_aspect, 0.1, 20.0);
        let mvp = proj * view * model;

        let uniform_data = QuadUniform {
            mvp: mvp.to_cols_array_2d(),
            params: [
                if ctx.config.format.is_srgb() { 1.0 } else { 0.0 },
                tex_aspect,
                BEZEL_U,
                BEZEL_V,
            ],
        };
        ctx.queue
            .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&uniform_data));

        let frame = match ctx.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Outdated) | Err(wgpu::SurfaceError::Lost) => {
                ctx.surface.configure(&ctx.device, &ctx.config);
                return Ok(0.0);
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(0.0),
            Err(e) => return Err(format!("Surface error: {e:?}")),
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let t0 = Instant::now();
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("poc01_encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("poc01_main_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.008,
                            g: 0.012,
                            b: 0.022,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            if let Some(tex_bg) = &self.captured_bg {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.uniform_bg, &[]);
                pass.set_bind_group(1, tex_bg, &[]);
                pass.set_vertex_buffer(0, self.vb.slice(..));
                pass.set_index_buffer(self.ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..6, 0, 0..1);
            }
        }

        ctx.queue.submit(std::iter::once(encoder.finish()));
        if wait_for_gpu {
            ctx.device.poll(wgpu::Maintain::Wait);
        }
        let render_us = t0.elapsed().as_secs_f64() * 1_000_000.0;

        frame.present();
        Ok(render_us)
    }
}

fn build_quad_geometry(aspect: f32) -> ([QuadVertex; 4], [u32; 6]) {
    let half_h = 0.62_f32;
    let half_w = half_h * aspect.clamp(0.4, 3.0);

    let x0 = -half_w * (1.0 + 2.0 * BEZEL_U);
    let x1 = half_w * (1.0 + 2.0 * BEZEL_U);
    let y0 = -half_h * (1.0 + 2.0 * BEZEL_V);
    let y1 = half_h * (1.0 + 2.0 * BEZEL_V);

    let u0 = -BEZEL_U;
    let u1 = 1.0 + BEZEL_U;
    let v0 = -BEZEL_V;
    let v1 = 1.0 + BEZEL_V;

    let verts = [
        QuadVertex {
            position: [x0, y1, 0.0],
            uv: [u0, v0],
        },
        QuadVertex {
            position: [x1, y1, 0.0],
            uv: [u1, v0],
        },
        QuadVertex {
            position: [x1, y0, 0.0],
            uv: [u1, v1],
        },
        QuadVertex {
            position: [x0, y0, 0.0],
            uv: [u0, v1],
        },
    ];
    let indices = [0, 2, 1, 0, 3, 2];
    (verts, indices)
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("poc01_depth_tex"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    depth_tex.create_view(&wgpu::TextureViewDescriptor::default())
}
