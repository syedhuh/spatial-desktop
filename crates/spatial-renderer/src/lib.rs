//! `wgpu` spatial rendering engine with mipmapped 16x anisotropic sampling and perceptual CAS (`P1-03`, `P1-04`, `P3-02`).

mod backend;
#[cfg(windows)]
mod interop;
mod mipmap;
mod uniforms;

use std::collections::HashMap;
use std::sync::Arc;

use glam::Mat4;
use spatial_camera::OrbitCamera;
use spatial_core::{
    ExternalGpuTexture, SpatialWindowPose, WindowSurfaceHit, WindowSurfaceId,
};
use spatial_scene::{
    build_panel_mesh, build_spatial_cursor_ring, build_spatial_horizon_grid, DEFAULT_PANEL_COLS,
    DEFAULT_PANEL_ROWS,
};
use wgpu::util::DeviceExt;
use winit::window::Window;

pub use backend::{backend_attempt_order, select_surface_format, RendererInitError};
pub use mipmap::{
    compute_mip_level_count, downsample_rgba8_box, generate_rgba8_mip_chain, is_srgb_pixel_format,
    to_wgpu_texture_format,
};
pub use spatial_core::GpuBackendPreference;
pub use uniforms::{
    grid_vertex_layout, panel_vertex_layout, CameraUniform, PanelUniform, RenderPanelInput,
};

struct GpuPanelMesh {
    cached_pose: SpatialWindowPose,
    vb: wgpu::Buffer,
    ib: wgpu::Buffer,
    index_count: u32,
}

struct GpuWindowSlot {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    mip_count: u32,
    last_frame_seq: Option<u64>,
    texture: Option<wgpu::Texture>,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

#[cfg(windows)]
struct ImportedWinSlot {
    nt_handle: isize,
    width: u32,
    height: u32,
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

struct GpuInner {
    // Child GPU resources are declared before device/surface/instance so Drop runs safely.
    panel_meshes: HashMap<WindowSurfaceId, GpuPanelMesh>,
    window_slots: HashMap<WindowSurfaceId, GpuWindowSlot>,
    #[cfg(windows)]
    imported_textures: HashMap<WindowSurfaceId, ImportedWinSlot>,
    #[cfg(windows)]
    shared_sync: Option<(isize, interop::SharedGpuSync)>,
    fallback_tex_view: wgpu::TextureView,
    _fallback_tex: wgpu::Texture,
    cursor_vb: Option<(wgpu::Buffer, usize)>,
    grid_vb: wgpu::Buffer,
    grid_vertex_count: u32,
    camera_bg: wgpu::BindGroup,
    camera_buf: wgpu::Buffer,
    panel_bgl: wgpu::BindGroupLayout,
    aniso_16x_sampler: wgpu::Sampler,
    mipmap_shader: wgpu::ShaderModule,
    srgb_blit_shader: wgpu::ShaderModule,
    mipmap_bgl: wgpu::BindGroupLayout,
    mipmap_sampler: wgpu::Sampler,
    mipmap_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    srgb_blit_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    grid_pipeline: wgpu::RenderPipeline,
    panel_pipeline: wgpu::RenderPipeline,
    depth_view: wgpu::TextureView,
    config: wgpu::SurfaceConfiguration,
    active_backend: wgpu::Backend,
    adapter_name: String,
    vendor_id: u32,
    device_id: u32,
    #[cfg(windows)]
    vulkan_ext_sem_enabled: bool,
    queue: wgpu::Queue,
    device: wgpu::Device,
    _adapter: wgpu::Adapter,
    surface: wgpu::Surface<'static>,
    _instance: wgpu::Instance,
}

impl Drop for GpuInner {
    fn drop(&mut self) {
        self.device.poll(wgpu::Maintain::Wait);
        self.panel_meshes.clear();
        self.window_slots.clear();
        #[cfg(windows)]
        {
            self.imported_textures.clear();
            self.shared_sync = None;
        }
        self.mipmap_pipelines.clear();
        self.srgb_blit_pipelines.clear();
        self.cursor_vb = None;
    }
}

/// Hardware-accelerated `wgpu` spatial desktop renderer supporting General Panini projection,
/// 16x anisotropic mipmapped window textures, perceptual screen-space CAS, and 3D cursor rings.
pub struct SpatialRenderer {
    inner: Option<GpuInner>,
}

impl SpatialRenderer {
    /// Initializes the `wgpu` renderer synchronously via `pollster::block_on`, trying backends in
    /// `OQ-01` priority order (`Vulkan` primary with `DX12` fallback).
    pub fn new(
        window: &Arc<Window>,
        preference: GpuBackendPreference,
    ) -> Result<Self, RendererInitError> {
        let init = backend::initialize_gpu_core(window, preference)?;
        let device = init.device;
        let queue = init.queue;
        let config = init.config;
        let is_srgb_surface = config.format.is_srgb();

        let depth_view = create_depth_view(&device, config.width, config.height);

        let initial_camera = CameraUniform {
            view: Mat4::IDENTITY.to_cols_array_2d(),
            proj_params: [1.0, 1.0, config.width as f32 / config.height.max(1) as f32, 1.0],
            depth_params: [0.05, 100.0, if is_srgb_surface { 0.0 } else { 1.0 }, 0.0],
        };
        let camera_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("spatial_camera_uniform"),
            contents: bytemuck::bytes_of(&initial_camera),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let camera_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("spatial_camera_bgl"),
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
            label: Some("spatial_camera_bg"),
            layout: &camera_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buf.as_entire_binding(),
            }],
        });

        let panel_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("spatial_panel_bgl"),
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
            label: Some("spatial_grid_shader"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/grid.wgsl").into(),
            ),
        });
        let panel_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("spatial_panel_shader"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/panel.wgsl").into(),
            ),
        });

        let grid_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("spatial_grid_pipeline_layout"),
            bind_group_layouts: &[&camera_bgl],
            push_constant_ranges: &[],
        });
        let grid_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("spatial_grid_pipeline"),
            layout: Some(&grid_layout),
            vertex: wgpu::VertexState {
                module: &grid_shader,
                entry_point: "vs_main",
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[grid_vertex_layout()],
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
            label: Some("spatial_panel_pipeline_layout"),
            bind_group_layouts: &[&camera_bgl, &panel_bgl],
            push_constant_ranges: &[],
        });
        let panel_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("spatial_panel_pipeline"),
            layout: Some(&panel_layout),
            vertex: wgpu::VertexState {
                module: &panel_shader,
                entry_point: "vs_main",
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[panel_vertex_layout()],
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

        let grid_mesh = build_spatial_horizon_grid(7.5, 1.25, -0.65);
        let grid_vertex_count = grid_mesh.vertices.len() as u32;
        let grid_vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("spatial_horizon_grid_vb"),
            contents: bytemuck::cast_slice(&grid_mesh.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });

        let aniso_16x_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("spatial_aniso_16x_sampler"),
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

        let mipmap_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("spatial_mipmap_blit_shader"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/mipmap_blit.wgsl").into(),
            ),
        });
        let srgb_blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("spatial_srgb_blit_shader"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/srgb_blit.wgsl").into(),
            ),
        });
        let mipmap_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("spatial_mipmap_bgl"),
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
        let mipmap_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("spatial_mipmap_linear_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let fallback_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("spatial_fallback_1x1"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &fallback_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[24, 28, 36, 255],
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let fallback_tex_view = fallback_tex.create_view(&wgpu::TextureViewDescriptor::default());

        Ok(Self {
            inner: Some(GpuInner {
                panel_meshes: HashMap::new(),
                window_slots: HashMap::new(),
                #[cfg(windows)]
                imported_textures: HashMap::new(),
                #[cfg(windows)]
                shared_sync: None,
                fallback_tex_view,
                _fallback_tex: fallback_tex,
                cursor_vb: None,
                grid_vb,
                grid_vertex_count,
                camera_bg,
                camera_buf,
                panel_bgl,
                aniso_16x_sampler,
                mipmap_shader,
                srgb_blit_shader,
                mipmap_bgl,
                mipmap_sampler,
                mipmap_pipelines: HashMap::new(),
                srgb_blit_pipelines: HashMap::new(),
                grid_pipeline,
                panel_pipeline,
                depth_view,
                config,
                active_backend: init.active_backend,
                adapter_name: init.adapter_name,
                vendor_id: init.vendor_id,
                device_id: init.device_id,
                #[cfg(windows)]
                vulkan_ext_sem_enabled: init.vulkan_ext_sem_enabled,
                queue,
                device,
                _adapter: init.adapter,
                surface: init.surface,
                _instance: init.instance,
            }),
        })
    }

    fn gpu(&self) -> &GpuInner {
        self.inner
            .as_ref()
            .expect("SpatialRenderer used after shutdown")
    }

    fn gpu_mut(&mut self) -> &mut GpuInner {
        self.inner
            .as_mut()
            .expect("SpatialRenderer used after shutdown")
    }

    /// Returns the active `wgpu` backend (`Vulkan` or `Dx12`).
    pub fn active_backend(&self) -> wgpu::Backend {
        self.gpu().active_backend
    }

    /// Returns the active GPU adapter display name.
    pub fn adapter_name(&self) -> &str {
        &self.gpu().adapter_name
    }

    /// Returns the PCI vendor ID of the active GPU adapter.
    pub fn adapter_vendor_id(&self) -> u32 {
        self.gpu().vendor_id
    }

    /// Returns the PCI device ID of the active GPU adapter.
    pub fn adapter_device_id(&self) -> u32 {
        self.gpu().device_id
    }

    /// Reconfigures the swapchain and depth target for new surface dimensions.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        let gpu = self.gpu_mut();
        gpu.config.width = width;
        gpu.config.height = height;
        gpu.surface.configure(&gpu.device, &gpu.config);
        gpu.depth_view = create_depth_view(&gpu.device, width, height);
    }

    /// Uploads or updates the mipmapped GPU texture for `id` from `frame`.
    pub fn sync_window_texture(&mut self, id: WindowSurfaceId, frame: &ExternalGpuTexture) {
        let gpu = self.gpu_mut();
        match frame {
            ExternalGpuTexture::MockRgba8 {
                width,
                height,
                pixels,
                format,
                frame_seq,
            } => {
                if *width == 0 || *height == 0 {
                    return;
                }
                let expected = (*width as usize) * (*height as usize) * 4;
                if pixels.len() < expected {
                    return;
                }

                let wgpu_format = to_wgpu_texture_format(*format);
                let mip_count = compute_mip_level_count(*width, *height);

                if let Some(slot) = gpu.window_slots.get(&id) {
                    if slot.last_frame_seq == Some(*frame_seq)
                        && slot.width == *width
                        && slot.height == *height
                        && slot.format == wgpu_format
                    {
                        return;
                    }
                }

                let can_reuse_tex = gpu
                    .window_slots
                    .get(&id)
                    .map_or(false, |slot| {
                        slot.texture.is_some()
                            && slot.width == *width
                            && slot.height == *height
                            && slot.format == wgpu_format
                            && slot.mip_count == mip_count
                    });

                if can_reuse_tex {
                    let slot = gpu.window_slots.get_mut(&id).expect("slot checked");
                    let tex = slot.texture.as_ref().expect("texture checked");
                    upload_mip0(&gpu.queue, tex, *width, *height, &pixels[..expected]);
                    generate_gpu_mipmaps(
                        &gpu.device,
                        &gpu.queue,
                        &gpu.mipmap_shader,
                        &gpu.mipmap_bgl,
                        &gpu.mipmap_sampler,
                        &mut gpu.mipmap_pipelines,
                        tex,
                        wgpu_format,
                        mip_count,
                    );
                    slot.last_frame_seq = Some(*frame_seq);
                    return;
                }

                let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("spatial_window_tex"),
                    size: wgpu::Extent3d {
                        width: *width,
                        height: *height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: mip_count,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu_format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_DST
                        | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                });
                upload_mip0(&gpu.queue, &tex, *width, *height, &pixels[..expected]);
                generate_gpu_mipmaps(
                    &gpu.device,
                    &gpu.queue,
                    &gpu.mipmap_shader,
                    &gpu.mipmap_bgl,
                    &gpu.mipmap_sampler,
                    &mut gpu.mipmap_pipelines,
                    &tex,
                    wgpu_format,
                    mip_count,
                );
                let view = tex.create_view(&wgpu::TextureViewDescriptor::default());

                if let Some(slot) = gpu.window_slots.get_mut(&id) {
                    slot.bind_group = create_panel_bind_group(
                        &gpu.device,
                        &gpu.panel_bgl,
                        &slot.uniform_buf,
                        &view,
                        &gpu.aniso_16x_sampler,
                    );
                    slot.texture = Some(tex);
                    slot.width = *width;
                    slot.height = *height;
                    slot.format = wgpu_format;
                    slot.mip_count = mip_count;
                    slot.last_frame_seq = Some(*frame_seq);
                } else {
                    let uniform_buf = create_panel_uniform_buf(&gpu.device);
                    let bind_group = create_panel_bind_group(
                        &gpu.device,
                        &gpu.panel_bgl,
                        &uniform_buf,
                        &view,
                        &gpu.aniso_16x_sampler,
                    );
                    gpu.window_slots.insert(
                        id,
                        GpuWindowSlot {
                            width: *width,
                            height: *height,
                            format: wgpu_format,
                            mip_count,
                            last_frame_seq: Some(*frame_seq),
                            texture: Some(tex),
                            uniform_buf,
                            bind_group,
                        },
                    );
                }
            }
            ExternalGpuTexture::WindowsDxgiShared {
                nt_handle,
                fence_nt_handle,
                fence_value,
                width,
                height,
                format: _,
                resized,
                frame_seq,
            } => {
                #[cfg(not(windows))]
                {
                    let _ = (nt_handle, fence_nt_handle, fence_value, width, height, resized, frame_seq);
                    return;
                }
                #[cfg(windows)]
                {
                    if *nt_handle == 0 || *width == 0 || *height == 0 {
                        return;
                    }
                    if let Some(slot) = gpu.window_slots.get(&id) {
                        if slot.last_frame_seq == Some(*frame_seq)
                            && !*resized
                            && slot.width == *width
                            && slot.height == *height
                        {
                            return;
                        }
                    }

                    // 1. Lazily initialize GPU cross-API fence and queue-wait before sampling imported texture.
                    let need_sync_init = gpu
                        .shared_sync
                        .as_ref()
                        .map_or(true, |(h, _)| *h != *fence_nt_handle);
                    if need_sync_init {
                        let sync = interop::SharedGpuSync::init(
                            &gpu.device,
                            gpu.active_backend,
                            gpu.vulkan_ext_sem_enabled,
                            *fence_nt_handle,
                        );
                        gpu.shared_sync = Some((*fence_nt_handle, sync));
                    }
                    if let Some((_, sync)) = &gpu.shared_sync {
                        if let Err(err) = sync.wait_before_blit(&gpu.device, *fence_value) {
                            eprintln!("[spatial-renderer] fence sync warning: {err}");
                        }
                    }

                    // 2. Import (or re-import on resize/handle rotation) the shared DXGI NT handle zero-copy.
                    let need_reimport = gpu.imported_textures.get(&id).map_or(true, |imp| {
                        *resized
                            || imp.nt_handle != *nt_handle
                            || imp.width != *width
                            || imp.height != *height
                    });
                    if need_reimport {
                        if gpu.imported_textures.contains_key(&id) {
                            gpu.device.poll(wgpu::Maintain::Wait);
                            gpu.imported_textures.remove(&id);
                        }
                        let imported_tex = match interop::import_shared_texture(
                            &gpu.device,
                            gpu.active_backend,
                            *nt_handle,
                            *width,
                            *height,
                        ) {
                            Ok(tex) => tex,
                            Err(err) => {
                                eprintln!(
                                    "[spatial-renderer] shared handle import error ({id:?}): {err}"
                                );
                                return;
                            }
                        };
                        let view = imported_tex.create_view(&wgpu::TextureViewDescriptor::default());
                        gpu.imported_textures.insert(
                            id,
                            ImportedWinSlot {
                                nt_handle: *nt_handle,
                                width: *width,
                                height: *height,
                                _texture: imported_tex,
                                view,
                            },
                        );
                    }

                    // 3. Ensure renderer-owned mipmapped Bgra8UnormSrgb target slot exists for crisp 16x aniso + CAS.
                    let target_format = wgpu::TextureFormat::Bgra8UnormSrgb;
                    let mip_count = compute_mip_level_count(*width, *height);
                    let need_slot_tex = gpu.window_slots.get(&id).map_or(true, |slot| {
                        slot.texture.is_none()
                            || slot.width != *width
                            || slot.height != *height
                            || slot.format != target_format
                            || slot.mip_count != mip_count
                    });

                    if need_slot_tex {
                        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
                            label: Some("spatial_wgc_mipmapped_srgb_tex"),
                            size: wgpu::Extent3d {
                                width: *width,
                                height: *height,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: mip_count,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: target_format,
                            usage: wgpu::TextureUsages::TEXTURE_BINDING
                                | wgpu::TextureUsages::RENDER_ATTACHMENT,
                            view_formats: &[],
                        });
                        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                        if let Some(slot) = gpu.window_slots.get_mut(&id) {
                            slot.bind_group = create_panel_bind_group(
                                &gpu.device,
                                &gpu.panel_bgl,
                                &slot.uniform_buf,
                                &view,
                                &gpu.aniso_16x_sampler,
                            );
                            slot.texture = Some(tex);
                            slot.width = *width;
                            slot.height = *height;
                            slot.format = target_format;
                            slot.mip_count = mip_count;
                        } else {
                            let uniform_buf = create_panel_uniform_buf(&gpu.device);
                            let bind_group = create_panel_bind_group(
                                &gpu.device,
                                &gpu.panel_bgl,
                                &uniform_buf,
                                &view,
                                &gpu.aniso_16x_sampler,
                            );
                            gpu.window_slots.insert(
                                id,
                                GpuWindowSlot {
                                    width: *width,
                                    height: *height,
                                    format: target_format,
                                    mip_count,
                                    last_frame_seq: None,
                                    texture: Some(tex),
                                    uniform_buf,
                                    bind_group,
                                },
                            );
                        }
                    }

                    // 4. Blit imported Bgra8Unorm -> Bgra8UnormSrgb mip 0 (exact gamma), then generate GPU mip chain.
                    let imported_view = &gpu.imported_textures.get(&id).expect("imported checked").view;
                    let slot = gpu.window_slots.get_mut(&id).expect("slot ensured");
                    let target_tex = slot.texture.as_ref().expect("slot texture ensured");
                    blit_srgb_and_mipmaps(
                        &gpu.device,
                        &gpu.queue,
                        &gpu.srgb_blit_shader,
                        &gpu.mipmap_shader,
                        &gpu.mipmap_bgl,
                        &gpu.mipmap_sampler,
                        &mut gpu.srgb_blit_pipelines,
                        &mut gpu.mipmap_pipelines,
                        imported_view,
                        target_tex,
                        target_format,
                        mip_count,
                    );
                    slot.last_frame_seq = Some(*frame_seq);
                }
            }
        }
    }

    /// Releases cached GPU texture and mesh resources associated with `id`.
    pub fn remove_window_texture(&mut self, id: WindowSurfaceId) {
        let gpu = self.gpu_mut();
        gpu.window_slots.remove(&id);
        gpu.panel_meshes.remove(&id);
        #[cfg(windows)]
        {
            if gpu.imported_textures.contains_key(&id) {
                gpu.device.poll(wgpu::Maintain::Wait);
                gpu.imported_textures.remove(&id);
            }
        }
    }

    /// Renders the horizon grid, all visible 3D window panels, and the optional 3D cursor ring.
    pub fn render_frame(
        &mut self,
        camera: &OrbitCamera,
        panels: &[RenderPanelInput<'_>],
        cursor_hit: Option<&WindowSurfaceHit>,
        cursor_pose: Option<&SpatialWindowPose>,
        show_cas: bool,
    ) -> Result<(), wgpu::SurfaceError> {
        let gpu = self.gpu_mut();
        let aspect = gpu.config.width as f32 / gpu.config.height.max(1) as f32;
        let params = camera.projection_params(aspect);
        let view_mat: Mat4 = params.view;

        let cam_uniform = CameraUniform {
            view: view_mat.to_cols_array_2d(),
            proj_params: [
                params.panini_d,
                params.u_max(),
                params.aspect,
                if show_cas { 1.0 } else { 0.0 },
            ],
            depth_params: [
                params.near,
                params.far,
                if gpu.config.format.is_srgb() { 0.0 } else { 1.0 },
                0.0,
            ],
        };
        gpu.queue
            .write_buffer(&gpu.camera_buf, 0, bytemuck::bytes_of(&cam_uniform));

        // Sort visible panels back-to-front by radial distance for clean rounded-edge alpha blending.
        let mut visible_indices: Vec<usize> = panels
            .iter()
            .enumerate()
            .filter(|(_, p)| p.focus_tier.is_rendered_in_3d())
            .map(|(i, _)| i)
            .collect();
        visible_indices.sort_by(|&a, &b| {
            panels[b]
                .pose
                .radius_m
                .partial_cmp(&panels[a].pose.radius_m)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        for &idx in &visible_indices {
            let panel = &panels[idx];

            // Ensure slot exists (using 1x1 fallback texture until sync_window_texture is called).
            if !gpu.window_slots.contains_key(&panel.id) {
                let uniform_buf = create_panel_uniform_buf(&gpu.device);
                let bind_group = create_panel_bind_group(
                    &gpu.device,
                    &gpu.panel_bgl,
                    &uniform_buf,
                    &gpu.fallback_tex_view,
                    &gpu.aniso_16x_sampler,
                );
                gpu.window_slots.insert(
                    panel.id,
                    GpuWindowSlot {
                        width: 1,
                        height: 1,
                        format: wgpu::TextureFormat::Rgba8UnormSrgb,
                        mip_count: 1,
                        last_frame_seq: None,
                        texture: None,
                        uniform_buf,
                        bind_group,
                    },
                );
            }

            let slot = gpu.window_slots.get(&panel.id).expect("slot ensured");
            let (hover_u, hover_v, hover_active) = match cursor_hit {
                Some(hit) if hit.window_id == panel.id => (hit.u, hit.v, 1.0),
                _ => (0.0, 0.0, 0.0),
            };
            let panel_aspect = panel.pose.size_m[0] / panel.pose.size_m[1].max(0.05);
            let panel_uniform = PanelUniform {
                hover_state: [
                    hover_u,
                    hover_v,
                    hover_active,
                    panel.focus_tier.brightness_gain(),
                ],
                style_state: [
                    if panel.focused { 1.0 } else { 0.0 },
                    if panel.hovered { 1.0 } else { 0.0 },
                    panel.cas_strength.clamp(0.0, 1.0),
                    panel_aspect,
                ],
                metrics: [slot.width as f32, slot.height as f32, 0.016, 0.005],
            };
            gpu.queue
                .write_buffer(&slot.uniform_buf, 0, bytemuck::bytes_of(&panel_uniform));

            let needs_rebuild = gpu
                .panel_meshes
                .get(&panel.id)
                .map_or(true, |m| m.cached_pose != *panel.pose);

            if needs_rebuild {
                let mesh = build_panel_mesh(panel.pose, DEFAULT_PANEL_COLS, DEFAULT_PANEL_ROWS);
                if let Some(existing) = gpu.panel_meshes.get_mut(&panel.id) {
                    gpu.queue
                        .write_buffer(&existing.vb, 0, bytemuck::cast_slice(&mesh.vertices));
                    existing.cached_pose = *panel.pose;
                } else {
                    let vb = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("spatial_panel_vb"),
                        contents: bytemuck::cast_slice(&mesh.vertices),
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    });
                    let ib = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("spatial_panel_ib"),
                        contents: bytemuck::cast_slice(&mesh.indices),
                        usage: wgpu::BufferUsages::INDEX,
                    });
                    gpu.panel_meshes.insert(
                        panel.id,
                        GpuPanelMesh {
                            cached_pose: *panel.pose,
                            vb,
                            ib,
                            index_count: mesh.indices.len() as u32,
                        },
                    );
                }
            }
        }

        // Build optional 3D depth-adaptive cursor ring vertex buffer.
        let cursor_vertex_count = if let (Some(hit), Some(pose)) = (cursor_hit, cursor_pose) {
            let ring_radius_m = 0.012 * pose.radius_m;
            let ring_mesh = build_spatial_cursor_ring(pose, hit.u, hit.v, ring_radius_m);
            let byte_len = std::mem::size_of_val(ring_mesh.vertices.as_slice());
            let recreate = gpu
                .cursor_vb
                .as_ref()
                .map_or(true, |(_, cap)| *cap < byte_len);
            if recreate {
                let vb = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("spatial_cursor_ring_vb"),
                    contents: bytemuck::cast_slice(&ring_mesh.vertices),
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                });
                gpu.cursor_vb = Some((vb, byte_len));
            } else if let Some((vb, _)) = &gpu.cursor_vb {
                gpu.queue
                    .write_buffer(vb, 0, bytemuck::cast_slice(&ring_mesh.vertices));
            }
            ring_mesh.vertices.len() as u32
        } else {
            0
        };

        let frame = match gpu.surface.get_current_texture() {
            Ok(f) => f,
            Err(err @ (wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost)) => {
                gpu.surface.configure(&gpu.device, &gpu.config);
                return Err(err);
            }
            Err(err) => return Err(err),
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("spatial_frame_encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("spatial_main_pass"),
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
                    view: &gpu.depth_view,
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
            pass.set_pipeline(&gpu.grid_pipeline);
            pass.set_bind_group(0, &gpu.camera_bg, &[]);
            pass.set_vertex_buffer(0, gpu.grid_vb.slice(..));
            pass.draw(0..gpu.grid_vertex_count, 0..1);

            // 2. Floating 3D window panels.
            pass.set_pipeline(&gpu.panel_pipeline);
            pass.set_bind_group(0, &gpu.camera_bg, &[]);
            for &idx in &visible_indices {
                let id = panels[idx].id;
                let slot = gpu.window_slots.get(&id).expect("slot present");
                let mesh = gpu.panel_meshes.get(&id).expect("mesh present");
                pass.set_bind_group(1, &slot.bind_group, &[]);
                pass.set_vertex_buffer(0, mesh.vb.slice(..));
                pass.set_index_buffer(mesh.ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..mesh.index_count, 0, 0..1);
            }

            // 3. Depth-adaptive 3D spatial cursor ring.
            if cursor_vertex_count > 0 {
                if let Some((cursor_vb, _)) = &gpu.cursor_vb {
                    pass.set_pipeline(&gpu.grid_pipeline);
                    pass.set_bind_group(0, &gpu.camera_bg, &[]);
                    pass.set_vertex_buffer(0, cursor_vb.slice(..));
                    pass.draw(0..cursor_vertex_count, 0..1);
                }
            }
        }

        gpu.queue.submit(std::iter::once(encoder.finish()));
        frame.present();
        Ok(())
    }

    /// Explicitly shuts down GPU resources in safe reverse dependency order before dropping the surface/instance.
    pub fn shutdown(mut self) {
        if let Some(inner) = self.inner.take() {
            drop(inner);
        }
    }
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("spatial_depth_tex"),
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

fn create_panel_uniform_buf(device: &wgpu::Device) -> wgpu::Buffer {
    let initial = PanelUniform {
        hover_state: [0.0, 0.0, 0.0, 1.0],
        style_state: [0.0, 0.0, 0.55, 16.0 / 9.0],
        metrics: [1.0, 1.0, 0.016, 0.005],
    };
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("spatial_panel_uniform"),
        contents: bytemuck::bytes_of(&initial),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    })
}

fn create_panel_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform_buf: &wgpu::Buffer,
    tex_view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("spatial_panel_bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(tex_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn upload_mip0(queue: &wgpu::Queue, tex: &wgpu::Texture, width: u32, height: u32, bytes: &[u8]) {
    queue.write_texture(
        wgpu::ImageCopyTexture {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytes,
        wgpu::ImageDataLayout {
            offset: 0,
            bytes_per_row: Some(4 * width),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

fn get_or_create_blit_pipeline<'a>(
    device: &wgpu::Device,
    label: &str,
    shader: &wgpu::ShaderModule,
    bgl: &wgpu::BindGroupLayout,
    pipelines: &'a mut HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    format: wgpu::TextureFormat,
) -> &'a wgpu::RenderPipeline {
    pipelines.entry(format).or_insert_with(|| {
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[bgl],
            push_constant_ranges: &[],
        });
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: "vs_main",
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: "fs_main",
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        })
    })
}

fn encode_fullscreen_blit(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    src_view: &wgpu::TextureView,
    dst_view: &wgpu::TextureView,
) {
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("spatial_blit_bg"),
        layout: bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(src_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("spatial_blit_pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: dst_view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.draw(0..3, 0..1);
}

#[allow(clippy::too_many_arguments)]
fn generate_gpu_mipmaps(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mipmap_shader: &wgpu::ShaderModule,
    mipmap_bgl: &wgpu::BindGroupLayout,
    mipmap_sampler: &wgpu::Sampler,
    pipelines: &mut HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    tex: &wgpu::Texture,
    format: wgpu::TextureFormat,
    mip_count: u32,
) {
    if mip_count <= 1 {
        return;
    }

    let pipeline = get_or_create_blit_pipeline(
        device,
        "spatial_mipmap_pipeline",
        mipmap_shader,
        mipmap_bgl,
        pipelines,
        format,
    );

    let views: Vec<wgpu::TextureView> = (0..mip_count)
        .map(|mip| {
            tex.create_view(&wgpu::TextureViewDescriptor {
                label: Some("spatial_mipmap_view"),
                format: None,
                dimension: None,
                aspect: wgpu::TextureAspect::All,
                base_mip_level: mip,
                mip_level_count: Some(1),
                base_array_layer: 0,
                array_layer_count: None,
            })
        })
        .collect();

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("spatial_mipmap_encoder"),
    });

    for dst_mip in 1..mip_count as usize {
        encode_fullscreen_blit(
            device,
            &mut encoder,
            pipeline,
            mipmap_bgl,
            mipmap_sampler,
            &views[dst_mip - 1],
            &views[dst_mip],
        );
    }

    queue.submit(std::iter::once(encoder.finish()));
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn blit_srgb_and_mipmaps(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    srgb_blit_shader: &wgpu::ShaderModule,
    mipmap_shader: &wgpu::ShaderModule,
    bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    srgb_pipelines: &mut HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    mipmap_pipelines: &mut HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    src_imported_view: &wgpu::TextureView,
    dst_tex: &wgpu::Texture,
    dst_format: wgpu::TextureFormat,
    mip_count: u32,
) {
    let srgb_pipeline = get_or_create_blit_pipeline(
        device,
        "spatial_srgb_blit_pipeline",
        srgb_blit_shader,
        bgl,
        srgb_pipelines,
        dst_format,
    );
    let mipmap_pipeline = get_or_create_blit_pipeline(
        device,
        "spatial_mipmap_pipeline",
        mipmap_shader,
        bgl,
        mipmap_pipelines,
        dst_format,
    );

    let views: Vec<wgpu::TextureView> = (0..mip_count)
        .map(|mip| {
            dst_tex.create_view(&wgpu::TextureViewDescriptor {
                label: Some("spatial_wgc_mip_view"),
                format: None,
                dimension: None,
                aspect: wgpu::TextureAspect::All,
                base_mip_level: mip,
                mip_level_count: Some(1),
                base_array_layer: 0,
                array_layer_count: None,
            })
        })
        .collect();

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("spatial_wgc_srgb_mip_encoder"),
    });

    encode_fullscreen_blit(
        device,
        &mut encoder,
        srgb_pipeline,
        bgl,
        sampler,
        src_imported_view,
        &views[0],
    );

    for dst_mip in 1..mip_count as usize {
        encode_fullscreen_blit(
            device,
            &mut encoder,
            mipmap_pipeline,
            bgl,
            sampler,
            &views[dst_mip - 1],
            &views[dst_mip],
        );
    }

    queue.submit(std::iter::once(encoder.finish()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use spatial_core::TexturePixelFormat;
    use spatial_scene::{GridVertex, PanelVertex};

    #[test]
    fn uniform_and_vertex_layouts_are_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<CameraUniform>(), 96);
        assert_eq!(std::mem::size_of::<CameraUniform>() % 16, 0);
        assert_eq!(std::mem::size_of::<PanelUniform>(), 48);
        assert_eq!(std::mem::size_of::<PanelUniform>() % 16, 0);

        let panel_layout = panel_vertex_layout();
        assert_eq!(
            panel_layout.array_stride,
            std::mem::size_of::<PanelVertex>() as u64
        );
        assert_eq!(panel_layout.attributes.len(), 3);

        let grid_layout = grid_vertex_layout();
        assert_eq!(
            grid_layout.array_stride,
            std::mem::size_of::<GridVertex>() as u64
        );
        assert_eq!(grid_layout.attributes.len(), 2);
    }

    #[test]
    fn mip_chain_helpers_produce_complete_downsampled_levels() {
        assert_eq!(compute_mip_level_count(1920, 1080), 11);
        assert_eq!(compute_mip_level_count(8, 4), 4);
        assert_eq!(compute_mip_level_count(1, 1), 1);

        // 4x4 checkerboard sRGB texture -> 4x4, 2x2, 1x1 levels.
        let mut mip0 = Vec::with_capacity(4 * 4 * 4);
        for y in 0..4 {
            for x in 0..4 {
                let v = if (x + y) % 2 == 0 { 255u8 } else { 0u8 };
                mip0.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let chain = generate_rgba8_mip_chain(4, 4, &mip0, true);
        assert_eq!(chain.len(), 3);
        assert_eq!((chain[0].0, chain[0].1), (4, 4));
        assert_eq!((chain[1].0, chain[1].1), (2, 2));
        assert_eq!((chain[2].0, chain[2].1), (1, 1));

        // Linear-average of 50% white and 50% black in sRGB is ~188 (~0.5 linear -> 0.735 sRGB).
        let avg_gray = chain[2].2[0];
        assert!(
            (180..=195).contains(&avg_gray),
            "Expected gamma-correct mip average ~188, got {avg_gray}"
        );

        assert_eq!(
            to_wgpu_texture_format(TexturePixelFormat::Bgra8UnormSrgb),
            wgpu::TextureFormat::Bgra8UnormSrgb
        );
        assert!(is_srgb_pixel_format(TexturePixelFormat::Rgba8UnormSrgb));
        assert!(!is_srgb_pixel_format(TexturePixelFormat::Rgba8Unorm));
    }

    #[test]
    fn backend_selection_follows_oq01_priority() {
        assert_eq!(
            backend_attempt_order(GpuBackendPreference::VulkanPrimaryWithDx12Fallback),
            &[wgpu::Backends::VULKAN, wgpu::Backends::DX12]
        );
        assert_eq!(
            backend_attempt_order(GpuBackendPreference::VulkanOnly),
            &[wgpu::Backends::VULKAN]
        );
        assert_eq!(
            backend_attempt_order(GpuBackendPreference::Dx12Only),
            &[wgpu::Backends::DX12]
        );

        let formats = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Bgra8UnormSrgb,
        ];
        assert_eq!(
            select_surface_format(&formats),
            Some(wgpu::TextureFormat::Bgra8UnormSrgb)
        );
        assert_eq!(
            select_surface_format(&[wgpu::TextureFormat::Rgba8Unorm]),
            Some(wgpu::TextureFormat::Rgba8Unorm)
        );
        assert_eq!(select_surface_format(&[]), None);
    }

    #[test]
    fn wgsl_shaders_validate_against_wgpu_when_adapter_present() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::DX12,
            ..Default::default()
        });
        let Some(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        })) else {
            return;
        };
        let Ok((device, _queue)) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("wgsl_validation_device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::default(),
            },
            None,
        )) else {
            return;
        };

        let _grid = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test_grid_shader"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/grid.wgsl").into(),
            ),
        });
        let _panel = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test_panel_shader"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/panel.wgsl").into(),
            ),
        });
        let _mipmap = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test_mipmap_shader"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/mipmap_blit.wgsl").into(),
            ),
        });
        let _srgb_blit = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test_srgb_blit_shader"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/srgb_blit.wgsl").into(),
            ),
        });
        device.poll(wgpu::Maintain::Wait);
    }
}
