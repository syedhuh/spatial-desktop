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
    pub vendor_id: u32,
    pub device_id: u32,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub vulkan_ext_sem_enabled: bool,
}

#[cfg(windows)]
fn create_vulkan_external_device(
    adapter: &wgpu::Adapter,
) -> Result<(wgpu::Device, wgpu::Queue, bool), String> {
    use std::ffi::CStr;

    use ash::vk;

    let features = wgpu::Features::empty();
    let device_desc = wgpu::DeviceDescriptor {
        label: Some("spatial_renderer_vk_device"),
        required_features: features,
        required_limits: wgpu::Limits::default(),
        memory_hints: wgpu::MemoryHints::default(),
    };

    let hal_res: Result<(wgpu::hal::OpenDevice<wgpu::hal::api::Vulkan>, bool), String> = unsafe {
        adapter.as_hal::<wgpu::hal::api::Vulkan, _, _>(|hal_opt| {
            let hal_adapter =
                hal_opt.ok_or_else(|| "Adapter does not expose Vulkan HAL".to_string())?;
            let caps = hal_adapter.physical_device_capabilities();
            let mut exts = hal_adapter.required_device_extensions(features);
            let mut push_ext = |ext: &'static CStr| -> bool {
                if !caps.supports_extension(ext) {
                    return false;
                }
                if !exts.contains(&ext) {
                    exts.push(ext);
                }
                true
            };

            let has_mem = push_ext(ash::khr::external_memory::NAME);
            let has_mem_win32 = push_ext(ash::khr::external_memory_win32::NAME);
            push_ext(ash::khr::dedicated_allocation::NAME);
            push_ext(ash::khr::get_memory_requirements2::NAME);

            if !(has_mem && has_mem_win32) {
                return Err("Vulkan GPU driver lacks VK_KHR_external_memory_win32".to_string());
            }

            let has_sem = push_ext(ash::khr::external_semaphore::NAME);
            let has_sem_win32 = push_ext(ash::khr::external_semaphore_win32::NAME);
            let has_timeline = push_ext(ash::khr::timeline_semaphore::NAME);

            let mut phd_features = hal_adapter.physical_device_features(&exts, features);
            let ext_ptrs: Vec<*const i8> = exts.iter().map(|s| s.as_ptr()).collect();

            let family_index = 0u32;
            let priorities = [1.0_f32];
            let queue_infos = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(family_index)
                .queue_priorities(&priorities)];

            let pre_info = vk::DeviceCreateInfo::default()
                .queue_create_infos(&queue_infos)
                .enabled_extension_names(&ext_ptrs);
            let create_info = phd_features.add_to_device_create(pre_info);

            let raw_inst = hal_adapter.shared_instance().raw_instance();
            let raw_phd = hal_adapter.raw_physical_device();
            let raw_device = raw_inst
                .create_device(raw_phd, &create_info, None)
                .map_err(|e| format!("vkCreateDevice failed: {e:?}"))?;

            let open_dev = hal_adapter
                .device_from_raw(
                    raw_device,
                    true,
                    &exts,
                    features,
                    &wgpu::MemoryHints::default(),
                    family_index,
                    0,
                )
                .map_err(|e| format!("Vulkan device_from_raw failed: {e:?}"))?;

            Ok((open_dev, has_sem && has_sem_win32 && has_timeline))
        })
    };

    let (open_dev, sem_ok) = hal_res?;
    let (device, queue) = unsafe {
        adapter.create_device_from_hal::<wgpu::hal::api::Vulkan>(open_dev, &device_desc, None)
    }
    .map_err(|e| format!("create_device_from_hal(Vulkan) failed: {e}"))?;
    Ok((device, queue, sem_ok))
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
            #[cfg(windows)]
            let (device, queue, vulkan_ext_sem_enabled) = if info.backend == wgpu::Backend::Vulkan
            {
                create_vulkan_external_device(&adapter)?
            } else {
                let (d, q) = adapter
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
                (d, q, false)
            };

            #[cfg(not(windows))]
            let (device, queue, vulkan_ext_sem_enabled) = {
                let (d, q) = adapter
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
                (d, q, false)
            };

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
                vendor_id: info.vendor,
                device_id: info.device,
                vulkan_ext_sem_enabled,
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
