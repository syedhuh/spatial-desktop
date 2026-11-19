use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;
use winit::dpi::PhysicalSize;
use winit::window::Window;

use crate::math::{CameraState, PanelSpec};
use crate::mesh::{build_panel_mesh, build_spatial_grid, BEZEL_MARGIN_U, BEZEL_MARGIN_V};
use crate::mockup::build_panel_textures;

const PANEL_SEG_X: u32 = 32;
const PANEL_SEG_Y: u32 = 18;

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct CameraUniform {
    pub view: [[f32; 4]; 4],
    /// [panini_d, u_max, aspect, cas_strength]
    pub proj_params: [f32; 4],
    /// [z_near, z_far, gamma_encode, _pad]
    pub depth_params: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct PanelUniform {
    /// [hover_u, hover_v, hover_active, is_focused]
    pub hover_state: [f32; 4],
    /// [click_u, click_v, click_active, bezel_u]
    pub click_state: [f32; 4],
    /// [bezel_v, tex_w, tex_h, _pad]
    pub metrics: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct PanelRuntimeState {
    pub hover_uv: Option<[f32; 2]>,
    pub click_uv: Option<[f32; 2]>,
    pub is_focused: bool,
}

struct GpuPanel {
    vb: wgpu::Buffer,
    ib: wgpu::Buffer,
    index_count: u32,
    uniform_buf: wgpu::Buffer,
    bg_aniso: wgpu::BindGroup,
    bg_basic: wgpu::BindGroup,
}

pub struct Renderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    depth_view: wgpu::TextureView,
    is_srgb_surface: bool,
    camera_buf: wgpu::Buffer,
    camera_bg: wgpu::BindGroup,
    grid_pipeline: wgpu::RenderPipeline,
    grid_vb: wgpu::Buffer,
    grid_vertex_count: u32,
    panel_pipeline: wgpu::RenderPipeline,
    gpu_panels: Vec<GpuPanel>,
    pub backend_name: String,
    pub adapter_name: String,
}

impl Renderer {
    pub fn new(window: Arc<Window>, panels: &[PanelSpec], initial_curvature: f32) -> Self {
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        let (surface, adapter, device, queue, config, backend_name, adapter_name) =
            pollster::block_on(async {
                let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                    backends: wgpu::Backends::PRIMARY,
                    ..Default::default()
                });
                let surface = instance
                    .create_surface(window.clone())
                    .expect("Failed to create wgpu surface");

                let adapter = instance
                    .request_adapter(&wgpu::RequestAdapterOptions {
                        power_preference: wgpu::PowerPreference::HighPerformance,
                        compatible_surface: Some(&surface),
                        force_fallback_adapter: false,
                    })
                    .await
                    .expect("Failed to find compatible GPU adapter");

                let info = adapter.get_info();
                let backend_name = format!("{:?}", info.backend);
                let adapter_name = info.name.clone();

                let (device, queue) = adapter
                    .request_device(
                        &wgpu::DeviceDescriptor {
                            label: Some("poc02_device"),
                            required_features: wgpu::Features::empty(),
                            required_limits: wgpu::Limits::default(),
                            memory_hints: wgpu::MemoryHints::default(),
                        },
                        None,
                    )
                    .await
                    .expect("Failed to create wgpu device");

                let caps = surface.get_capabilities(&adapter);
                let format = caps
                    .formats
                    .iter()
                    .copied()
                    .find(|f| f.is_srgb())
                    .unwrap_or(caps.formats[0]);
                let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
                    wgpu::PresentMode::Fifo
                } else {
                    caps.present_modes[0]
                };

                let config = wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    format,
                    width,
                    height,
                    present_mode,
                    alpha_mode: caps.alpha_modes[0],
                    desired_maximum_frame_latency: 2,
                    view_formats: vec![],
                };
                surface.configure(&device, &config);

                (
                    surface,
                    adapter,
                    device,
                    queue,
                    config,
                    backend_name,
                    adapter_name,
                )
            });

        let _ = adapter;
        let is_srgb_surface = config.format.is_srgb();
        let depth_view = create_depth_view(&device, config.width, config.height);

        let camera_uniform = CameraUniform {
            view: glam::Mat4::IDENTITY.to_cols_array_2d(),
            proj_params: [0.6, 1.0, config.width as f32 / config.height as f32, 0.55],
            depth_params: [
                CameraState::Z_NEAR,
                CameraState::Z_FAR,
                if is_srgb_surface { 0.0 } else { 1.0 },
                0.0,
            ],
        };
        let camera_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("camera_uniform_buf"),
            contents: bytemuck::bytes_of(&camera_uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let camera_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("camera_bgl"),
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

        let camera_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera_bg"),
            layout: &camera_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buf.as_entire_binding(),
            }],
        });

        let panel_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("panel_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let grid_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("grid_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/grid.wgsl").into()),
        });
        let panel_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("panel_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/panel.wgsl").into()),
        });

        let grid_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("grid_pipeline_layout"),
            bind_group_layouts: &[&camera_bgl],
            push_constant_ranges: &[],
        });
        let grid_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("grid_pipeline"),
            layout: Some(&grid_layout),
            vertex: wgpu::VertexState {
                module: &grid_shader,
                entry_point: "vs_main",
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[crate::mesh::GridVertex::layout()],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &grid_shader,
                entry_point: "fs_main",
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });

        let panel_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("panel_pipeline_layout"),
            bind_group_layouts: &[&camera_bgl, &panel_bgl],
            push_constant_ranges: &[],
        });
        let panel_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("panel_pipeline"),
            layout: Some(&panel_layout),
            vertex: wgpu::VertexState {
                module: &panel_shader,
                entry_point: "vs_main",
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[crate::mesh::PanelVertex::layout()],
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
                module: &panel_shader,
                entry_point: "fs_main",
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });

        let grid_verts = build_spatial_grid();
        let grid_vertex_count = grid_verts.len() as u32;
        let grid_vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("grid_vb"),
            contents: bytemuck::cast_slice(&grid_verts),
            usage: wgpu::BufferUsages::VERTEX,
        });

        let aniso_16x_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("aniso_16x_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            lod_min_clamp: 0.0,
            lod_max_clamp: 16.0,
            compare: None,
            anisotropy_clamp: 16,
            border_color: None,
        });

        let basic_bilinear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("basic_bilinear_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            lod_min_clamp: 0.0,
            lod_max_clamp: 0.0,
            compare: None,
            anisotropy_clamp: 1,
            border_color: None,
        });

        let mock_textures = build_panel_textures(panels);
        let mut gpu_panels = Vec::with_capacity(panels.len());

        for (spec, mock) in panels.iter().zip(mock_textures.iter()) {
            let (verts, indices) =
                build_panel_mesh(spec, initial_curvature, PANEL_SEG_X, PANEL_SEG_Y);
            let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("panel_vb"),
                contents: bytemuck::cast_slice(&verts),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            });
            let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("panel_ib"),
                contents: bytemuck::cast_slice(&indices),
                usage: wgpu::BufferUsages::INDEX,
            });

            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(spec.name),
                size: wgpu::Extent3d {
                    width: mock.width,
                    height: mock.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: mock.mips.len() as u32,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });

            for (level, (mw, mh, bytes)) in mock.mips.iter().enumerate() {
                queue.write_texture(
                    wgpu::ImageCopyTexture {
                        texture: &tex,
                        mip_level: level as u32,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    bytes,
                    wgpu::ImageDataLayout {
                        offset: 0,
                        bytes_per_row: Some(4 * *mw),
                        rows_per_image: Some(*mh),
                    },
                    wgpu::Extent3d {
                        width: *mw,
                        height: *mh,
                        depth_or_array_layers: 1,
                    },
                );
            }

            let tex_view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            let initial_u = PanelUniform {
                hover_state: [0.0, 0.0, 0.0, 0.0],
                click_state: [0.0, 0.0, 0.0, BEZEL_MARGIN_U],
                metrics: [
                    BEZEL_MARGIN_V,
                    spec.tex_width as f32,
                    spec.tex_height as f32,
                    0.0,
                ],
            };
            let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("panel_uniform_buf"),
                contents: bytemuck::bytes_of(&initial_u),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });

            let bg_aniso = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("panel_bg_aniso"),
                layout: &panel_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&tex_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&aniso_16x_sampler),
                    },
                ],
            });

            let bg_basic = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("panel_bg_basic"),
                layout: &panel_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&tex_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&basic_bilinear_sampler),
                    },
                ],
            });

            gpu_panels.push(GpuPanel {
                vb,
                ib,
                index_count: indices.len() as u32,
                uniform_buf,
                bg_aniso,
                bg_basic,
            });
        }

        Self {
            surface,
            device,
            queue,
            config,
            depth_view,
            is_srgb_surface,
            camera_buf,
            camera_bg,
            grid_pipeline,
            grid_vb,
            grid_vertex_count,
            panel_pipeline,
            gpu_panels,
            backend_name,
            adapter_name,
        }
    }

    pub fn resize(&mut self, new_size: PhysicalSize<u32>) {
        if new_size.width == 0 || new_size.height == 0 {
            return;
        }
        self.config.width = new_size.width;
        self.config.height = new_size.height;
        self.surface.configure(&self.device, &self.config);
        self.depth_view = create_depth_view(&self.device, new_size.width, new_size.height);
    }

    pub fn viewport_size(&self) -> (f32, f32) {
        (self.config.width as f32, self.config.height as f32)
    }

    pub fn rebuild_panel_meshes(&self, panels: &[PanelSpec], curvature: f32) {
        for (spec, gpu) in panels.iter().zip(self.gpu_panels.iter()) {
            let (verts, _) = build_panel_mesh(spec, curvature, PANEL_SEG_X, PANEL_SEG_Y);
            self.queue
                .write_buffer(&gpu.vb, 0, bytemuck::cast_slice(&verts));
        }
    }

    pub fn render(
        &mut self,
        cam: &CameraState,
        cas_strength: f32,
        use_aniso_mips: bool,
        panels: &[PanelSpec],
        panel_states: &[PanelRuntimeState],
    ) {
        let cam_uniform = CameraUniform {
            view: cam.view_matrix().to_cols_array_2d(),
            proj_params: [cam.panini_d, cam.u_max(), cam.aspect, cas_strength],
            depth_params: [
                CameraState::Z_NEAR,
                CameraState::Z_FAR,
                if self.is_srgb_surface { 0.0 } else { 1.0 },
                0.0,
            ],
        };
        self.queue
            .write_buffer(&self.camera_buf, 0, bytemuck::bytes_of(&cam_uniform));

        for ((spec, state), gpu) in panels
            .iter()
            .zip(panel_states.iter())
            .zip(self.gpu_panels.iter())
        {
            let (hu, hv, ha) = match state.hover_uv {
                Some([u, v]) => (u, v, 1.0),
                None => (0.0, 0.0, 0.0),
            };
            let (cu, cv, ca) = match state.click_uv {
                Some([u, v]) => (u, v, 1.0),
                None => (0.0, 0.0, 0.0),
            };
            let u = PanelUniform {
                hover_state: [hu, hv, ha, if state.is_focused { 1.0 } else { 0.0 }],
                click_state: [cu, cv, ca, BEZEL_MARGIN_U],
                metrics: [
                    BEZEL_MARGIN_V,
                    spec.tex_width as f32,
                    spec.tex_height as f32,
                    0.0,
                ],
            };
            self.queue
                .write_buffer(&gpu.uniform_buf, 0, bytemuck::bytes_of(&u));
        }

        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Outdated) | Err(wgpu::SurfaceError::Lost) => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            Err(wgpu::SurfaceError::Timeout) => return,
            Err(e) => {
                eprintln!("[POC-02] Surface error: {e:?}");
                return;
            }
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("poc02_encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("poc02_main_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.005,
                            g: 0.008,
                            b: 0.015,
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

            // 1. Minimalist spatial horizon grid.
            pass.set_pipeline(&self.grid_pipeline);
            pass.set_bind_group(0, &self.camera_bg, &[]);
            pass.set_vertex_buffer(0, self.grid_vb.slice(..));
            pass.draw(0..self.grid_vertex_count, 0..1);

            // 2. Floating spatial desktop panels.
            pass.set_pipeline(&self.panel_pipeline);
            pass.set_bind_group(0, &self.camera_bg, &[]);
            for gpu in &self.gpu_panels {
                let bg = if use_aniso_mips {
                    &gpu.bg_aniso
                } else {
                    &gpu.bg_basic
                };
                pass.set_bind_group(1, bg, &[]);
                pass.set_vertex_buffer(0, gpu.vb.slice(..));
                pass.set_index_buffer(gpu.ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..gpu.index_count, 0, 0..1);
            }
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        frame.present();
    }
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("poc02_depth_tex"),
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
