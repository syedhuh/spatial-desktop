use std::ffi::{c_void, CStr};
use std::sync::Arc;
use std::time::Instant;

use ash::vk;
use winapi::Interface as WinapiInterface;
use winit::window::Window;

use crate::capture::D3d11SharedCapture;

/// Target `wgpu` backend to benchmark for `OQ-01`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendChoice {
    Dx12,
    Vulkan,
}

impl BackendChoice {
    pub fn as_str(&self) -> &'static str {
        match self {
            BackendChoice::Dx12 => "DX12",
            BackendChoice::Vulkan => "Vulkan",
        }
    }
}

/// Active `wgpu` instance, surface, device, queue, and selected adapter info.
pub struct WgpuContext {
    pub surface: wgpu::Surface<'static>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub config: wgpu::SurfaceConfiguration,
    pub adapter_info: wgpu::AdapterInfo,
    pub backend: BackendChoice,
    pub available_present_modes: Vec<wgpu::PresentMode>,
    pub vulkan_ext_mem_enabled: bool,
    pub vulkan_ext_sem_enabled: bool,
}

/// Creates a `wgpu` device configured explicitly for DX12 or Vulkan, enabling Win32 external
/// memory & semaphore extensions on Vulkan so shared D3D11 NT handles can be imported zero-copy.
pub fn create_wgpu_context(
    window: Arc<Window>,
    backend: BackendChoice,
    vsync: bool,
) -> Result<WgpuContext, String> {
    let wgpu_backends = match backend {
        BackendChoice::Dx12 => wgpu::Backends::DX12,
        BackendChoice::Vulkan => wgpu::Backends::VULKAN,
    };

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu_backends,
        ..Default::default()
    });

    let surface = instance
        .create_surface(window.clone())
        .map_err(|e| format!("create_surface failed: {e}"))?;

    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: Some(&surface),
        force_fallback_adapter: false,
    }))
    .ok_or_else(|| format!("No compatible GPU adapter found for {} backend", backend.as_str()))?;

    let adapter_info = adapter.get_info();
    let features = wgpu::Features::empty();
    let limits = wgpu::Limits::default();
    let device_desc = wgpu::DeviceDescriptor {
        label: Some("poc01_device"),
        required_features: features,
        required_limits: limits.clone(),
        memory_hints: wgpu::MemoryHints::default(),
    };

    let mut vulkan_ext_mem_enabled = false;
    let mut vulkan_ext_sem_enabled = false;

    let (device, queue) = match backend {
        BackendChoice::Dx12 => pollster::block_on(adapter.request_device(&device_desc, None))
            .map_err(|e| format!("DX12 request_device failed: {e}"))?,
        BackendChoice::Vulkan => {
            let hal_res: Result<(wgpu::hal::OpenDevice<wgpu::hal::api::Vulkan>, bool, bool), String> =
                unsafe {
                    adapter.as_hal::<wgpu::hal::api::Vulkan, _, _>(|hal_opt| {
                        let hal_adapter = hal_opt
                            .ok_or_else(|| "Adapter does not expose Vulkan HAL".to_string())?;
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
                            return Err(
                                "Vulkan GPU driver lacks VK_KHR_external_memory_win32".to_string()
                            );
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

                        Ok((open_dev, true, has_sem && has_sem_win32 && has_timeline))
                    })
                };

            let (open_dev, mem_ok, sem_ok) = hal_res?;
            vulkan_ext_mem_enabled = mem_ok;
            vulkan_ext_sem_enabled = sem_ok;

            unsafe {
                adapter.create_device_from_hal::<wgpu::hal::api::Vulkan>(
                    open_dev,
                    &device_desc,
                    None,
                )
            }
            .map_err(|e| format!("create_device_from_hal(Vulkan) failed: {e}"))?
        }
    };

    let size = window.inner_size();
    let caps = surface.get_capabilities(&adapter);
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| f.is_srgb())
        .unwrap_or(caps.formats[0]);

    let present_mode = select_present_mode(&caps.present_modes, vsync);
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width: size.width.max(1),
        height: size.height.max(1),
        present_mode,
        alpha_mode: caps.alpha_modes[0],
        desired_maximum_frame_latency: 2,
        view_formats: vec![],
    };
    surface.configure(&device, &config);

    Ok(WgpuContext {
        surface,
        device,
        queue,
        config,
        adapter_info,
        backend,
        available_present_modes: caps.present_modes,
        vulkan_ext_mem_enabled,
        vulkan_ext_sem_enabled,
    })
}

pub fn select_present_mode(available: &[wgpu::PresentMode], vsync: bool) -> wgpu::PresentMode {
    if vsync {
        if available.contains(&wgpu::PresentMode::Fifo) {
            return wgpu::PresentMode::Fifo;
        }
    } else {
        for mode in [
            wgpu::PresentMode::Immediate,
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::FifoRelaxed,
        ] {
            if available.contains(&mode) {
                return mode;
            }
        }
    }
    available[0]
}

/// Drop guard that frees the imported Vulkan `VkImage` and `VkDeviceMemory` when `wgpu` drops the texture.
struct VulkanImportedGuard {
    device: ash::Device,
    image: vk::Image,
    memory: vk::DeviceMemory,
}

unsafe impl Send for VulkanImportedGuard {}
unsafe impl Sync for VulkanImportedGuard {}

impl Drop for VulkanImportedGuard {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_image(self.image, None);
            self.device.free_memory(self.memory, None);
        }
    }
}

/// Imports a shared D3D11 NT texture handle directly into `wgpu` with zero CPU pixel copies.
pub fn import_shared_texture(
    device: &wgpu::Device,
    backend: BackendChoice,
    nt_handle: isize,
    width: u32,
    height: u32,
) -> Result<wgpu::Texture, String> {
    let width = width.max(1);
    let height = height.max(1);
    let extent = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };

    let wgpu_desc = wgpu::TextureDescriptor {
        label: Some("wgc_zero_copy_tex"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    };

    match backend {
        BackendChoice::Dx12 => {
            let hal_tex = unsafe {
                device.as_hal::<wgpu::hal::api::Dx12, _, _>(|hal_opt| -> Result<wgpu::hal::dx12::Texture, String> {
                    let hal_dev = hal_opt
                        .ok_or_else(|| "Device does not expose DX12 HAL".to_string())?;
                    let mut resource = d3d12::Resource::null();
                    let hr = hal_dev.raw_device().OpenSharedHandle(
                        nt_handle as *mut c_void,
                        &winapi::um::d3d12::ID3D12Resource::uuidof(),
                        resource.mut_void(),
                    );
                    if hr < 0 || resource.is_null() {
                        return Err(format!(
                            "ID3D12Device::OpenSharedHandle(texture) failed: HRESULT 0x{:08X}",
                            hr as u32
                        ));
                    }

                    Ok(wgpu::hal::dx12::Device::texture_from_raw(
                        resource,
                        wgpu::TextureFormat::Bgra8Unorm,
                        wgpu::TextureDimension::D2,
                        extent,
                        1,
                        1,
                    ))
                })
                .ok_or_else(|| "Device does not expose DX12 HAL".to_string())??
            };

            Ok(unsafe {
                device.create_texture_from_hal::<wgpu::hal::api::Dx12>(hal_tex, &wgpu_desc)
            })
        }
        BackendChoice::Vulkan => {
            let hal_tex = unsafe {
                device.as_hal::<wgpu::hal::api::Vulkan, _, _>(|hal_opt| -> Result<wgpu::hal::vulkan::Texture, String> {
                    let hal_dev = hal_opt
                        .ok_or_else(|| "Device does not expose Vulkan HAL".to_string())?;
                    let raw_dev = hal_dev.raw_device();
                    let raw_inst = hal_dev.shared_instance().raw_instance();
                    let phd = hal_dev.raw_physical_device();

                    let mut ext_img_info = vk::ExternalMemoryImageCreateInfo::default()
                        .handle_types(vk::ExternalMemoryHandleTypeFlags::D3D11_TEXTURE);
                    let img_info = vk::ImageCreateInfo::default()
                        .push_next(&mut ext_img_info)
                        .image_type(vk::ImageType::TYPE_2D)
                        .format(vk::Format::B8G8R8A8_UNORM)
                        .extent(vk::Extent3D {
                            width,
                            height,
                            depth: 1,
                        })
                        .mip_levels(1)
                        .array_layers(1)
                        .samples(vk::SampleCountFlags::TYPE_1)
                        .tiling(vk::ImageTiling::OPTIMAL)
                        .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_SRC)
                        .sharing_mode(vk::SharingMode::EXCLUSIVE)
                        .initial_layout(vk::ImageLayout::UNDEFINED);

                    let vk_image = raw_dev
                        .create_image(&img_info, None)
                        .map_err(|e| format!("vkCreateImage(D3D11_TEXTURE) failed: {e:?}"))?;

                    let ext_mem_win32 = ash::khr::external_memory_win32::Device::new(raw_inst, raw_dev);
                    let mut handle_props = vk::MemoryWin32HandlePropertiesKHR::default();
                    if let Err(e) = ext_mem_win32.get_memory_win32_handle_properties(
                        vk::ExternalMemoryHandleTypeFlags::D3D11_TEXTURE,
                        nt_handle as vk::HANDLE,
                        &mut handle_props,
                    ) {
                        raw_dev.destroy_image(vk_image, None);
                        return Err(format!(
                            "vkGetMemoryWin32HandlePropertiesKHR failed: {e:?}"
                        ));
                    }

                    let mem_reqs = raw_dev.get_image_memory_requirements(vk_image);
                    let mem_props = raw_inst.get_physical_device_memory_properties(phd);
                    let compatible_bits = mem_reqs.memory_type_bits & handle_props.memory_type_bits;

                    let mem_type_idx = select_memory_type(compatible_bits, &mem_props)
                        .ok_or_else(|| {
                            raw_dev.destroy_image(vk_image, None);
                            format!(
                                "No compatible Vulkan memory type for D3D11 NT handle (bits=0x{:x})",
                                compatible_bits
                            )
                        })?;

                    let mut import_info = vk::ImportMemoryWin32HandleInfoKHR::default()
                        .handle_type(vk::ExternalMemoryHandleTypeFlags::D3D11_TEXTURE)
                        .handle(nt_handle as vk::HANDLE);
                    let mut dedicated_info = vk::MemoryDedicatedAllocateInfo::default().image(vk_image);

                    let alloc_info = vk::MemoryAllocateInfo::default()
                        .allocation_size(mem_reqs.size)
                        .memory_type_index(mem_type_idx)
                        .push_next(&mut import_info)
                        .push_next(&mut dedicated_info);

                    let vk_memory = match raw_dev.allocate_memory(&alloc_info, None) {
                        Ok(mem) => mem,
                        Err(e) => {
                            raw_dev.destroy_image(vk_image, None);
                            return Err(format!("vkAllocateMemory(Win32 NT handle) failed: {e:?}"));
                        }
                    };

                    if let Err(e) = raw_dev.bind_image_memory(vk_image, vk_memory, 0) {
                        raw_dev.free_memory(vk_memory, None);
                        raw_dev.destroy_image(vk_image, None);
                        return Err(format!("vkBindImageMemory failed: {e:?}"));
                    }

                    let guard = VulkanImportedGuard {
                        device: raw_dev.clone(),
                        image: vk_image,
                        memory: vk_memory,
                    };

                    let hal_desc = wgpu::hal::TextureDescriptor {
                        label: Some("wgc_zero_copy_vk_tex"),
                        size: extent,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Bgra8Unorm,
                        usage: wgpu::hal::TextureUses::RESOURCE,
                        memory_flags: wgpu::hal::MemoryFlags::empty(),
                        view_formats: vec![],
                    };

                    Ok(wgpu::hal::vulkan::Device::texture_from_raw(
                        vk_image,
                        &hal_desc,
                        Some(Box::new(guard)),
                    ))
                })
                .ok_or_else(|| "Device does not expose Vulkan HAL".to_string())??
            };

            Ok(unsafe {
                device.create_texture_from_hal::<wgpu::hal::api::Vulkan>(hal_tex, &wgpu_desc)
            })
        }
    }
}

fn select_memory_type(
    type_bits: u32,
    mem_props: &vk::PhysicalDeviceMemoryProperties,
) -> Option<u32> {
    let count = mem_props.memory_type_count as usize;
    // Prefer device-local memory first, then fall back to any compatible memory type.
    for prefer_device_local in [true, false] {
        for (i, mem_type) in mem_props.memory_types[..count].iter().enumerate() {
            if (type_bits & (1u32 << i)) == 0 {
                continue;
            }
            if !prefer_device_local
                || mem_type
                    .property_flags
                    .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
            {
                return Some(i as u32);
            }
        }
    }
    None
}

/// Cross-API GPU synchronization between the D3D11 WGC producer and `wgpu` consumer.
pub enum SharedGpuSync {
    Dx12Fence {
        fence: d3d12::Fence,
    },
    VulkanTimeline {
        device: ash::Device,
        semaphore: vk::Semaphore,
    },
    CpuFallback,
}

impl SharedGpuSync {
    pub fn init(ctx: &WgpuContext, fence_nt_handle: isize) -> Self {
        match ctx.backend {
            BackendChoice::Dx12 => {
                let res: Result<d3d12::Fence, String> = unsafe {
                    ctx.device.as_hal::<wgpu::hal::api::Dx12, _, _>(|hal_opt| {
                        let hal_dev = hal_opt
                            .ok_or_else(|| "DX12 HAL device unavailable".to_string())?;
                        let mut fence = d3d12::Fence::null();
                        let hr = hal_dev.raw_device().OpenSharedHandle(
                            fence_nt_handle as *mut c_void,
                            &winapi::um::d3d12::ID3D12Fence::uuidof(),
                            fence.mut_void(),
                        );
                        if hr < 0 || fence.is_null() {
                            return Err(format!(
                                "OpenSharedHandle(fence) failed: HRESULT 0x{:08X}",
                                hr as u32
                            ));
                        }
                        Ok(fence)
                    })
                    .unwrap_or_else(|| Err("DX12 HAL device unavailable".to_string()))
                };
                match res {
                    Ok(fence) => SharedGpuSync::Dx12Fence { fence },
                    Err(e) => {
                        eprintln!("[POC-01] Warning: {e}; falling back to CPU fence wait.");
                        SharedGpuSync::CpuFallback
                    }
                }
            }
            BackendChoice::Vulkan => {
                if !ctx.vulkan_ext_sem_enabled {
                    return SharedGpuSync::CpuFallback;
                }
                let res: Result<(ash::Device, vk::Semaphore), String> = unsafe {
                    ctx.device.as_hal::<wgpu::hal::api::Vulkan, _, _>(|hal_opt| {
                        let hal_dev = hal_opt
                            .ok_or_else(|| "Vulkan HAL device unavailable".to_string())?;
                        let raw_dev = hal_dev.raw_device();
                        let raw_inst = hal_dev.shared_instance().raw_instance();

                        let mut sem_type = vk::SemaphoreTypeCreateInfo::default()
                            .semaphore_type(vk::SemaphoreType::TIMELINE)
                            .initial_value(0);
                        let create_info = vk::SemaphoreCreateInfo::default().push_next(&mut sem_type);
                        let sem = raw_dev
                            .create_semaphore(&create_info, None)
                            .map_err(|e| format!("vkCreateSemaphore(TIMELINE) failed: {e:?}"))?;

                        let ext_sem = ash::khr::external_semaphore_win32::Device::new(raw_inst, raw_dev);
                        let import_info = vk::ImportSemaphoreWin32HandleInfoKHR::default()
                            .semaphore(sem)
                            .handle_type(vk::ExternalSemaphoreHandleTypeFlags::D3D12_FENCE)
                            .handle(fence_nt_handle as vk::HANDLE);

                        if let Err(e) = ext_sem.import_semaphore_win32_handle(&import_info) {
                            raw_dev.destroy_semaphore(sem, None);
                            return Err(format!(
                                "vkImportSemaphoreWin32HandleKHR(D3D12_FENCE) failed: {e:?}"
                            ));
                        }
                        Ok((raw_dev.clone(), sem))
                    })
                    .unwrap_or_else(|| Err("Vulkan HAL device unavailable".to_string()))
                };
                match res {
                    Ok((device, semaphore)) => SharedGpuSync::VulkanTimeline { device, semaphore },
                    Err(e) => {
                        eprintln!("[POC-01] Warning: {e}; falling back to CPU fence wait.");
                        SharedGpuSync::CpuFallback
                    }
                }
            }
        }
    }

    pub fn mode_name(&self) -> &'static str {
        match self {
            SharedGpuSync::Dx12Fence { .. } => "GPU Queue Wait (ID3D12Fence)",
            SharedGpuSync::VulkanTimeline { .. } => "GPU Queue Wait (VkTimelineSemaphore)",
            SharedGpuSync::CpuFallback => "CPU Event Wait (ID3D11Fence fallback)",
        }
    }

    /// Waits on the consumer GPU queue (or CPU fallback) until `fence_value` from D3D11 completes.
    pub fn wait_before_render(
        &self,
        ctx: &WgpuContext,
        capture: &D3d11SharedCapture,
        fence_value: u64,
    ) -> Result<f64, String> {
        let t0 = Instant::now();
        match self {
            SharedGpuSync::Dx12Fence { fence } => {
                unsafe {
                    ctx.device.as_hal::<wgpu::hal::api::Dx12, _, _>(|hal_opt| -> Result<(), String> {
                        let hal_dev = hal_opt
                            .ok_or_else(|| "DX12 HAL device missing".to_string())?;
                        let hr = hal_dev.raw_queue().Wait(fence.as_mut_ptr(), fence_value);
                        if hr < 0 {
                            return Err(format!(
                                "ID3D12CommandQueue::Wait failed: HRESULT 0x{:08X}",
                                hr as u32
                            ));
                        }
                        Ok(())
                    })
                    .ok_or_else(|| "DX12 HAL device missing".to_string())??
                };
            }
            SharedGpuSync::VulkanTimeline { semaphore, .. } => {
                unsafe {
                    ctx.device.as_hal::<wgpu::hal::api::Vulkan, _, _>(|hal_opt| -> Result<(), String> {
                        let hal_dev = hal_opt
                            .ok_or_else(|| "Vulkan HAL device missing".to_string())?;
                        let wait_values = [fence_value];
                        let mut timeline_info = vk::TimelineSemaphoreSubmitInfo::default()
                            .wait_semaphore_values(&wait_values);
                        let wait_sems = [*semaphore];
                        let wait_stages = [vk::PipelineStageFlags::FRAGMENT_SHADER];
                        let submit_info = vk::SubmitInfo::default()
                            .push_next(&mut timeline_info)
                            .wait_semaphores(&wait_sems)
                            .wait_dst_stage_mask(&wait_stages);

                        hal_dev
                            .raw_device()
                            .queue_submit(hal_dev.raw_queue(), &[submit_info], vk::Fence::null())
                            .map_err(|e| format!("vkQueueSubmit(timeline wait) failed: {e:?}"))?;
                        Ok(())
                    })
                    .ok_or_else(|| "Vulkan HAL device missing".to_string())??
                };
            }
            SharedGpuSync::CpuFallback => {
                capture.wait_fence_cpu(fence_value)?;
            }
        }
        Ok(t0.elapsed().as_secs_f64() * 1_000_000.0)
    }
}

impl Drop for SharedGpuSync {
    fn drop(&mut self) {
        if let SharedGpuSync::VulkanTimeline { device, semaphore } = self {
            unsafe {
                device.destroy_semaphore(*semaphore, None);
            }
        }
    }
}
