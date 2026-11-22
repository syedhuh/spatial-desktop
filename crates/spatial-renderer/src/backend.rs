//! Backend selection (`OQ-01` Vulkan primary + DX12 fallback) and surface/device initialization.

use std::fmt;
use std::sync::Arc;

use spatial_core::GpuBackendPreference;
use winit::window::Window;

/// Errors returned during `SpatialRenderer` initialization.
#[derive(Debug)]
pub enum RendererInitError {
    NoCompatibleAdapter(String),
    DeviceCreation(String),
}

impl fmt::Display for RendererInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCompatibleAdapter(msg) => write!(f, "No compatible GPU adapter: {msg}"),
            Self::DeviceCreation(msg) => write!(f, "Failed to create wgpu device: {msg}"),
        }
    }
}

impl std::error::Error for RendererInitError {}

/// Returns the ordered list of `wgpu::Backends` to attempt for `preference` (`OQ-01`).
pub fn backend_attempt_order(preference: GpuBackendPreference) -> &'static [wgpu::Backends] {
    match preference {
        GpuBackendPreference::VulkanPrimaryWithDx12Fallback => {
            &[wgpu::Backends::VULKAN, wgpu::Backends::DX12]
        }
        GpuBackendPreference::VulkanOnly => &[wgpu::Backends::VULKAN],
        GpuBackendPreference::Dx12Only => &[wgpu::Backends::DX12],
    }
}

/// Selects the preferred sRGB swapchain format if exposed by the surface capabilities.
pub fn select_surface_format(formats: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    formats
        .iter()
        .copied()
        .find(|fmt| fmt.is_srgb())
        .or_else(|| formats.first().copied())
}

pub(crate) struct GpuCoreInit {
    pub instance: wgpu::Instance,
    pub surface: wgpu::Surface<'static>,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub config: wgpu::SurfaceConfiguration,
    pub active_backend: wgpu::Backend,
    pub adapter_name: String,
}

/// Initializes `wgpu` synchronously via `pollster::block_on`, trying backends in `OQ-01` priority order.
pub(crate) fn initialize_gpu_core(
    window: &Arc<Window>,
    preference: GpuBackendPreference,
) -> Result<GpuCoreInit, RendererInitError> {
    let size = window.inner_size();
    let width = size.width.max(1);
    let height = size.height.max(1);

    let mut attempt_errors = Vec::new();

    for &backends in backend_attempt_order(preference) {
        let attempt = pollster::block_on(async {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends,
                ..Default::default()
            });
            let surface = instance
                .create_surface(Arc::clone(window))
                .map_err(|e| format!("create_surface({backends:?}): {e}"))?;

            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    compatible_surface: Some(&surface),
                    force_fallback_adapter: false,
                })
                .await
                .ok_or_else(|| format!("request_adapter({backends:?}) returned None"))?;

            let info = adapter.get_info();
            let (device, queue) = adapter
                .request_device(
                    &wgpu::DeviceDescriptor {
                        label: Some("spatial_renderer_device"),
                        required_features: wgpu::Features::empty(),
                        required_limits: wgpu::Limits::default(),
                        memory_hints: wgpu::MemoryHints::default(),
                    },
                    None,
                )
                .await
                .map_err(|e| format!("request_device({backends:?}): {e}"))?;

            let caps = surface.get_capabilities(&adapter);
            let format = select_surface_format(&caps.formats)
                .ok_or_else(|| format!("surface has no supported formats ({backends:?})"))?;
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

            Ok::<GpuCoreInit, String>(GpuCoreInit {
                instance,
                surface,
                adapter,
                device,
                queue,
                config,
                active_backend: info.backend,
                adapter_name: info.name,
            })
        });

        match attempt {
            Ok(init) => return Ok(init),
            Err(err) => attempt_errors.push(err),
        }
    }

    Err(RendererInitError::NoCompatibleAdapter(
        attempt_errors.join("; "),
    ))
}
