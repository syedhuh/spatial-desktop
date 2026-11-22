//! Zero-copy Win32 DXGI NT handle & cross-API GPU fence interop via `wgpu-hal` (`P4-01`).

use std::ffi::c_void;

use ash::vk;
use winapi::Interface as WinapiInterface;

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

/// Imports a shared D3D11 NT texture handle directly into `wgpu` on Vulkan or DX12 with zero CPU copy.
pub(crate) fn import_shared_texture(
    device: &wgpu::Device,
    backend: wgpu::Backend,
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
        label: Some("spatial_wgc_zero_copy_tex"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    };

    match backend {
        wgpu::Backend::Dx12 => {
            let hal_tex = unsafe {
                device
                    .as_hal::<wgpu::hal::api::Dx12, _, _>(
                        |hal_opt| -> Result<wgpu::hal::dx12::Texture, String> {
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
                        },
                    )
                    .ok_or_else(|| "Device does not expose DX12 HAL".to_string())??
            };

            Ok(unsafe {
                device.create_texture_from_hal::<wgpu::hal::api::Dx12>(hal_tex, &wgpu_desc)
            })
        }
        wgpu::Backend::Vulkan => {
            let hal_tex = unsafe {
                device
                    .as_hal::<wgpu::hal::api::Vulkan, _, _>(
                        |hal_opt| -> Result<wgpu::hal::vulkan::Texture, String> {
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
                                .usage(
                                    vk::ImageUsageFlags::SAMPLED
                                        | vk::ImageUsageFlags::TRANSFER_SRC,
                                )
                                .sharing_mode(vk::SharingMode::EXCLUSIVE)
                                .initial_layout(vk::ImageLayout::UNDEFINED);

                            let vk_image = raw_dev
                                .create_image(&img_info, None)
                                .map_err(|e| format!("vkCreateImage(D3D11_TEXTURE) failed: {e:?}"))?;

                            let ext_mem_win32 =
                                ash::khr::external_memory_win32::Device::new(raw_inst, raw_dev);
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
                            let compatible_bits =
                                mem_reqs.memory_type_bits & handle_props.memory_type_bits;

                            let mem_type_idx = select_memory_type(compatible_bits, &mem_props)
                                .ok_or_else(|| {
                                    raw_dev.destroy_image(vk_image, None);
                                    format!(
                                        "No compatible Vulkan memory type (bits=0x{compatible_bits:x})"
                                    )
                                })?;

                            let mut import_info = vk::ImportMemoryWin32HandleInfoKHR::default()
                                .handle_type(vk::ExternalMemoryHandleTypeFlags::D3D11_TEXTURE)
                                .handle(nt_handle as vk::HANDLE);
                            let mut dedicated_info =
                                vk::MemoryDedicatedAllocateInfo::default().image(vk_image);

                            let alloc_info = vk::MemoryAllocateInfo::default()
                                .allocation_size(mem_reqs.size)
                                .memory_type_index(mem_type_idx)
                                .push_next(&mut import_info)
                                .push_next(&mut dedicated_info);

                            let vk_memory = match raw_dev.allocate_memory(&alloc_info, None) {
                                Ok(mem) => mem,
                                Err(e) => {
                                    raw_dev.destroy_image(vk_image, None);
                                    return Err(format!(
                                        "vkAllocateMemory(Win32 NT handle) failed: {e:?}"
                                    ));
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
                                label: Some("spatial_wgc_zero_copy_vk_tex"),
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
                        },
                    )
                    .ok_or_else(|| "Device does not expose Vulkan HAL".to_string())??
            };

            Ok(unsafe {
                device.create_texture_from_hal::<wgpu::hal::api::Vulkan>(hal_tex, &wgpu_desc)
            })
        }
        other => Err(format!("Unsupported backend for Win32 NT handle import: {other:?}")),
    }
}

fn select_memory_type(
    type_bits: u32,
    mem_props: &vk::PhysicalDeviceMemoryProperties,
) -> Option<u32> {
    let count = mem_props.memory_type_count as usize;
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

/// GPU-side cross-API fence synchronization for shared D3D11 WGC textures.
pub(crate) enum SharedGpuSync {
    Dx12Fence {
        fence: d3d12::Fence,
    },
    VulkanTimeline {
        device: ash::Device,
        semaphore: vk::Semaphore,
    },
    None,
}

impl SharedGpuSync {
    pub fn init(
        device: &wgpu::Device,
        backend: wgpu::Backend,
        vulkan_ext_sem_enabled: bool,
        fence_nt_handle: isize,
    ) -> Self {
        if fence_nt_handle == 0 {
            return SharedGpuSync::None;
        }
        match backend {
            wgpu::Backend::Dx12 => {
                let res: Result<d3d12::Fence, String> = unsafe {
                    device
                        .as_hal::<wgpu::hal::api::Dx12, _, _>(|hal_opt| {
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
                        eprintln!("[spatial-renderer] Warning: {e}; using queue barrier fallback");
                        SharedGpuSync::None
                    }
                }
            }
            wgpu::Backend::Vulkan => {
                if !vulkan_ext_sem_enabled {
                    return SharedGpuSync::None;
                }
                let res: Result<(ash::Device, vk::Semaphore), String> = unsafe {
                    device
                        .as_hal::<wgpu::hal::api::Vulkan, _, _>(|hal_opt| {
                            let hal_dev = hal_opt
                                .ok_or_else(|| "Vulkan HAL device unavailable".to_string())?;
                            let raw_dev = hal_dev.raw_device();
                            let raw_inst = hal_dev.shared_instance().raw_instance();

                            let mut sem_type = vk::SemaphoreTypeCreateInfo::default()
                                .semaphore_type(vk::SemaphoreType::TIMELINE)
                                .initial_value(0);
                            let create_info =
                                vk::SemaphoreCreateInfo::default().push_next(&mut sem_type);
                            let sem = raw_dev.create_semaphore(&create_info, None).map_err(|e| {
                                format!("vkCreateSemaphore(TIMELINE) failed: {e:?}")
                            })?;

                            let ext_sem =
                                ash::khr::external_semaphore_win32::Device::new(raw_inst, raw_dev);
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
                    Ok((device, semaphore)) => {
                        SharedGpuSync::VulkanTimeline { device, semaphore }
                    }
                    Err(e) => {
                        eprintln!("[spatial-renderer] Warning: {e}; using queue barrier fallback");
                        SharedGpuSync::None
                    }
                }
            }
            _ => SharedGpuSync::None,
        }
    }

    pub fn wait_before_blit(&self, device: &wgpu::Device, fence_value: u64) -> Result<(), String> {
        if fence_value == 0 {
            return Ok(());
        }
        match self {
            SharedGpuSync::Dx12Fence { fence } => unsafe {
                device
                    .as_hal::<wgpu::hal::api::Dx12, _, _>(|hal_opt| -> Result<(), String> {
                        let hal_dev =
                            hal_opt.ok_or_else(|| "DX12 HAL device missing".to_string())?;
                        let hr = hal_dev.raw_queue().Wait(fence.as_mut_ptr(), fence_value);
                        if hr < 0 {
                            return Err(format!(
                                "ID3D12CommandQueue::Wait failed: HRESULT 0x{:08X}",
                                hr as u32
                            ));
                        }
                        Ok(())
                    })
                    .ok_or_else(|| "DX12 HAL device missing".to_string())?
            },
            SharedGpuSync::VulkanTimeline { semaphore, .. } => unsafe {
                device
                    .as_hal::<wgpu::hal::api::Vulkan, _, _>(|hal_opt| -> Result<(), String> {
                        let hal_dev =
                            hal_opt.ok_or_else(|| "Vulkan HAL device missing".to_string())?;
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
                    .ok_or_else(|| "Vulkan HAL device missing".to_string())?
            },
            SharedGpuSync::None => Ok(()),
        }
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
