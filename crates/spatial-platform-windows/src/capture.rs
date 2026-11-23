//! Free-threaded `Windows.Graphics.Capture` producer with D3D11 shared NT textures & fence (`P4-01`).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use spatial_core::{CaptureError, ExternalGpuTexture, TexturePixelFormat, WindowSurfaceId};
use windows::core::{ComInterface, IInspectable, PCWSTR};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, HWND, RPC_E_CHANGED_MODE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Device5, ID3D11DeviceContext, ID3D11DeviceContext4,
    ID3D11Fence, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_FENCE_FLAG_SHARED, D3D11_RESOURCE_MISC_SHARED,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIResource1,
    DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

const GENERIC_ALL_ACCESS: u32 = 0x1000_0000;

fn close_nt_handle(handle: isize) {
    if handle != 0 {
        unsafe {
            let _ = CloseHandle(HANDLE(handle));
        }
    }
}

fn find_matching_dxgi_adapter(vendor_id: u32, device_id: u32) -> Option<IDXGIAdapter1> {
    if vendor_id == 0 && device_id == 0 {
        return None;
    }
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1().ok()? };
    let mut idx = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        let mut desc = Default::default();
        if unsafe { adapter.GetDesc1(&mut desc) }.is_ok()
            && desc.VendorId == vendor_id
            && desc.DeviceId == device_id
        {
            return Some(adapter);
        }
        idx += 1;
    }
    None
}

fn create_shared_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11Texture2D, isize), String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width.max(1),
        Height: height.max(1),
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0) as u32,
    };

    let mut tex_opt: Option<ID3D11Texture2D> = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex_opt)) }
        .map_err(|e| format!("CreateTexture2D shared failed: {e}"))?;
    let tex = tex_opt.ok_or_else(|| "CreateTexture2D returned None".to_string())?;

    let dxgi_res: IDXGIResource1 = tex
        .cast()
        .map_err(|e| format!("Cast shared texture to IDXGIResource1 failed: {e}"))?;
    let nt_handle = unsafe {
        dxgi_res.CreateSharedHandle(
            None,
            DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE,
            PCWSTR::null(),
        )
    }
    .map_err(|e| format!("IDXGIResource1::CreateSharedHandle failed: {e}"))?;

    Ok((tex, nt_handle.0))
}

/// Shared D3D11 GPU capture device + cross-API timeline fence shared across all window streams.
pub struct SharedD3d11Producer {
    d3d_device: ID3D11Device,
    context: ID3D11DeviceContext,
    context4: ID3D11DeviceContext4,
    fence: ID3D11Fence,
    fence_nt_handle: isize,
    fence_event: isize,
    fence_value: u64,
    winrt_device: IDirect3DDevice,
}

impl SharedD3d11Producer {
    /// Initializes WinRT MTA + a hardware D3D11 device matched to the consumer GPU adapter.
    pub fn new(vendor_id: u32, device_id: u32) -> Result<Self, String> {
        if let Err(err) = unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            if err.code() != RPC_E_CHANGED_MODE {
                return Err(format!("RoInitialize(RO_INIT_MULTITHREADED) failed: {err}"));
            }
        }

        let matched_adapter = find_matching_dxgi_adapter(vendor_id, device_id);
        let (adapter_param, driver_type) = match matched_adapter {
            Some(ref a1) => {
                let base: IDXGIAdapter = a1
                    .cast()
                    .map_err(|e| format!("Cast IDXGIAdapter1 to IDXGIAdapter failed: {e}"))?;
                (Some(base), D3D_DRIVER_TYPE_UNKNOWN)
            }
            None => (None, D3D_DRIVER_TYPE_HARDWARE),
        };

        let feature_levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let mut dev_opt: Option<ID3D11Device> = None;
        let mut ctx_opt: Option<ID3D11DeviceContext> = None;

        unsafe {
            D3D11CreateDevice(
                adapter_param.as_ref(),
                driver_type,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut dev_opt),
                None,
                Some(&mut ctx_opt),
            )
        }
        .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;

        let d3d_device = dev_opt.ok_or_else(|| "D3D11CreateDevice returned no device".to_string())?;
        let context = ctx_opt.ok_or_else(|| "D3D11CreateDevice returned no context".to_string())?;
        let device5: ID3D11Device5 = d3d_device
            .cast()
            .map_err(|e| format!("Cast to ID3D11Device5 failed (requires Win10+): {e}"))?;
        let context4: ID3D11DeviceContext4 = context
            .cast()
            .map_err(|e| format!("Cast to ID3D11DeviceContext4 failed (requires Win10+): {e}"))?;

        let mut fence_opt: Option<ID3D11Fence> = None;
        unsafe { device5.CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut fence_opt) }
            .map_err(|e| format!("ID3D11Device5::CreateFence(SHARED) failed: {e}"))?;
        let fence = fence_opt.ok_or_else(|| "CreateFence returned None".to_string())?;

        let fence_nt_handle = unsafe { fence.CreateSharedHandle(None, GENERIC_ALL_ACCESS, PCWSTR::null()) }
            .map_err(|e| format!("ID3D11Fence::CreateSharedHandle failed: {e}"))?
            .0;

        let fence_event = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map_err(|e| format!("CreateEventW failed: {e}"))?
            .0;

        let dxgi_device: IDXGIDevice = d3d_device
            .cast()
            .map_err(|e| format!("Cast D3D11Device to IDXGIDevice failed: {e}"))?;
        let winrt_insp = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
            .map_err(|e| format!("CreateDirect3D11DeviceFromDXGIDevice failed: {e}"))?;
        let winrt_device: IDirect3DDevice = winrt_insp
            .cast()
            .map_err(|e| format!("Cast to WinRT IDirect3DDevice failed: {e}"))?;

        Ok(Self {
            d3d_device,
            context,
            context4,
            fence,
            fence_nt_handle,
            fence_event,
            fence_value: 0,
            winrt_device,
        })
    }

    /// Blocks CPU thread until the shared D3D11 fence reaches `value`.
    pub fn wait_fence_cpu(&self, value: u64) -> Result<(), String> {
        let completed = unsafe { self.fence.GetCompletedValue() };
        if completed >= value {
            return Ok(());
        }
        unsafe { self.fence.SetEventOnCompletion(value, HANDLE(self.fence_event)) }
            .map_err(|e| format!("ID3D11Fence::SetEventOnCompletion failed: {e}"))?;
        let wait_res = unsafe { WaitForSingleObject(HANDLE(self.fence_event), INFINITE) };
        if wait_res != WAIT_OBJECT_0 {
            return Err(format!("WaitForSingleObject failed: {:?}", wait_res));
        }
        Ok(())
    }
}

impl Drop for SharedD3d11Producer {
    fn drop(&mut self) {
        close_nt_handle(self.fence_event);
        close_nt_handle(self.fence_nt_handle);
    }
}

/// Per-HWND `Windows.Graphics.Capture` stream producing zero-copy `WindowsDxgiShared` textures.
pub struct WindowWgcStream {
    _item: GraphicsCaptureItem,
    frame_pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    shared_tex: ID3D11Texture2D,
    shared_tex_handle: isize,
    retired_handles: VecDeque<isize>,
    width: u32,
    height: u32,
    frame_arrived: Arc<AtomicBool>,
    frame_seq: u64,
    target_fps: u32,
    last_poll_instant: Option<Instant>,
}

impl WindowWgcStream {
    /// Starts free-threaded borderless WGC capture for `hwnd`.
    pub fn start(
        producer: &SharedD3d11Producer,
        hwnd: isize,
        fallback_size: [u32; 2],
        target_fps: u32,
    ) -> Result<Self, String> {
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| format!("Get IGraphicsCaptureItemInterop failed: {e}"))?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(HWND(hwnd)) }
            .map_err(|e| format!("CreateForWindow(HWND={hwnd}) failed: {e}"))?;

        let item_size = item.Size().unwrap_or(SizeInt32 {
            Width: fallback_size[0] as i32,
            Height: fallback_size[1] as i32,
        });
        let width = (item_size.Width.max(1)) as u32;
        let height = (item_size.Height.max(1)) as u32;

        let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &producer.winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            SizeInt32 {
                Width: width as i32,
                Height: height as i32,
            },
        )
        .map_err(|e| format!("Direct3D11CaptureFramePool::CreateFreeThreaded failed: {e}"))?;

        let frame_arrived = Arc::new(AtomicBool::new(true));
        let arrived_flag = Arc::clone(&frame_arrived);
        frame_pool
            .FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
                move |_, _| {
                    arrived_flag.store(true, Ordering::Release);
                    Ok(())
                },
            ))
            .map_err(|e| format!("Register FrameArrived handler failed: {e}"))?;

        let session = frame_pool
            .CreateCaptureSession(&item)
            .map_err(|e| format!("CreateCaptureSession failed: {e}"))?;

        let _ = session.SetIsBorderRequired(false);
        let _ = session.SetIsCursorCaptureEnabled(false);
        session
            .StartCapture()
            .map_err(|e| format!("StartCapture failed: {e}"))?;

        let (shared_tex, shared_tex_handle) =
            create_shared_texture(&producer.d3d_device, width, height)?;

        Ok(Self {
            _item: item,
            frame_pool,
            session,
            shared_tex,
            shared_tex_handle,
            retired_handles: VecDeque::new(),
            width,
            height,
            frame_arrived,
            frame_seq: 0,
            target_fps,
            last_poll_instant: None,
        })
    }

    pub fn set_target_fps(&mut self, fps: u32) {
        if self.target_fps == 0 && fps > 0 {
            self.last_poll_instant = None;
        }
        self.target_fps = fps;
    }

    pub fn target_fps(&self) -> u32 {
        self.target_fps
    }

    /// Polls WGC if the throttle budget permits and performs GPU-to-GPU copy when a new frame arrived.
    pub fn acquire_latest_frame(
        &mut self,
        producer: &mut SharedD3d11Producer,
        id: WindowSurfaceId,
        last_seq: u64,
    ) -> Result<Option<ExternalGpuTexture>, CaptureError> {
        if self.target_fps == 0 {
            return Ok(None);
        }

        let now = Instant::now();
        if self.frame_seq > 0 {
            if let Some(prev) = self.last_poll_instant {
                let min_interval = 1.0 / self.target_fps as f32;
                if now.duration_since(prev).as_secs_f32() + 1e-4 < min_interval {
                    return Ok(None);
                }
            }
            if !self.frame_arrived.load(Ordering::Acquire) {
                return Ok(None);
            }
        }

        let mut latest_frame: Option<Direct3D11CaptureFrame> = None;
        while let Ok(frame) = self.frame_pool.TryGetNextFrame() {
            latest_frame = Some(frame);
        }

        let Some(frame) = latest_frame else {
            return Ok(None);
        };
        self.frame_arrived.store(false, Ordering::Release);
        self.last_poll_instant = Some(now);

        let content_size = frame
            .ContentSize()
            .map_err(|e| CaptureError::Internal(format!("ContentSize({id:?}): {e}")))?;
        let target_w = content_size.Width.max(1) as u32;
        let target_h = content_size.Height.max(1) as u32;

        let mut resized = false;
        if target_w != self.width || target_h != self.height {
            self.frame_pool
                .Recreate(
                    &producer.winrt_device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    2,
                    SizeInt32 {
                        Width: target_w as i32,
                        Height: target_h as i32,
                    },
                )
                .map_err(|e| {
                    CaptureError::Internal(format!("frame_pool.Recreate({id:?}): {e}"))
                })?;

            let (new_tex, new_handle) = create_shared_texture(&producer.d3d_device, target_w, target_h)
                .map_err(CaptureError::SharedHandleFailed)?;

            // Delay closing previous NT handles slightly so consumer GPU import never races destruction.
            self.retired_handles.push_back(self.shared_tex_handle);
            while self.retired_handles.len() > 2 {
                if let Some(old) = self.retired_handles.pop_front() {
                    close_nt_handle(old);
                }
            }

            self.shared_tex = new_tex;
            self.shared_tex_handle = new_handle;
            self.width = target_w;
            self.height = target_h;
            resized = true;
        }

        let surface = frame
            .Surface()
            .map_err(|e| CaptureError::Internal(format!("frame.Surface({id:?}): {e}")))?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().map_err(|e| {
            CaptureError::Internal(format!("IDirect3DDxgiInterfaceAccess({id:?}): {e}"))
        })?;
        let src_tex: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(|e| {
            CaptureError::Internal(format!("GetInterface::<ID3D11Texture2D>({id:?}): {e}"))
        })?;

        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { src_tex.GetDesc(&mut src_desc) };

        if src_desc.Width != self.width || src_desc.Height != self.height {
            // Skip this mismatched pre-resize surface and grab the next recreated pool frame immediately.
            self.frame_arrived.store(true, Ordering::Release);
            return Ok(None);
        }

        let copy_w = src_desc.Width.min(self.width).max(1);
        let copy_h = src_desc.Height.min(self.height).max(1);
        let src_box = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: copy_w,
            bottom: copy_h,
            back: 1,
        };

        unsafe {
            producer.context.CopySubresourceRegion(
                &self.shared_tex,
                0,
                0,
                0,
                0,
                &src_tex,
                0,
                Some(&src_box),
            );
            producer.fence_value = producer.fence_value.saturating_add(1);
            producer
                .context4
                .Signal(&producer.fence, producer.fence_value)
                .map_err(|e| {
                    CaptureError::Internal(format!("D3D11 fence Signal({id:?}): {e}"))
                })?;
            producer.context.Flush();
        }

        self.frame_seq = self.frame_seq.saturating_add(1);
        if self.frame_seq == last_seq && !resized {
            return Ok(None);
        }

        Ok(Some(ExternalGpuTexture::WindowsDxgiShared {
            nt_handle: self.shared_tex_handle,
            fence_nt_handle: producer.fence_nt_handle,
            fence_value: producer.fence_value,
            width: self.width,
            height: self.height,
            format: TexturePixelFormat::Bgra8Unorm,
            resized,
            frame_seq: self.frame_seq,
        }))
    }
}

impl Drop for WindowWgcStream {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.frame_pool.Close();
        while let Some(old) = self.retired_handles.pop_front() {
            close_nt_handle(old);
        }
        close_nt_handle(self.shared_tex_handle);
    }
}
