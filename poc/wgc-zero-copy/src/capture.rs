use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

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

/// Result of polling the WGC frame pool and performing GPU-to-GPU copy when damage is present.
#[derive(Debug, Clone)]
pub enum CaptureUpdate {
    NoNewFrame,
    Updated {
        width: u32,
        height: u32,
        resized: bool,
        shared_tex_handle: isize,
        old_handle_to_close: Option<isize>,
        fence_value: u64,
        copy_submit_us: f64,
    },
}

/// Closes a Win32 NT handle after `wgpu` has finished using any resource backed by it.
pub fn close_nt_handle(handle: isize) {
    if handle != 0 {
        unsafe {
            let _ = CloseHandle(HANDLE(handle));
        }
    }
}

/// Finds the DXGI adapter whose PCI `VendorId` and `DeviceId` match the active `wgpu` adapter
/// so D3D11 WGC capture and `wgpu` rendering run on the exact same physical GPU.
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

/// Creates a persistent BGRA8 D3D11 texture with an exported NT handle for zero-copy sharing.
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

/// Free-threaded `Windows.Graphics.Capture` producer copying directly in VRAM to an NT-shared D3D11 texture.
pub struct D3d11SharedCapture {
    d3d_device: ID3D11Device,
    context: ID3D11DeviceContext,
    context4: ID3D11DeviceContext4,
    fence: ID3D11Fence,
    fence_nt_handle: isize,
    fence_event: isize,
    fence_value: u64,
    winrt_device: IDirect3DDevice,
    _item: GraphicsCaptureItem,
    frame_pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    shared_tex: ID3D11Texture2D,
    shared_tex_handle: isize,
    width: u32,
    height: u32,
    frame_arrived: Arc<AtomicBool>,
    arrived_count: Arc<AtomicU64>,
    borderless_enabled: bool,
}

impl D3d11SharedCapture {
    pub fn start(
        hwnd: isize,
        fallback_width: u32,
        fallback_height: u32,
        vendor_id: u32,
        device_id: u32,
    ) -> Result<Self, String> {
        // Initialize WinRT Multithreaded Apartment (ignore if thread was already initialized).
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

        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| format!("Get IGraphicsCaptureItemInterop failed: {e}"))?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(HWND(hwnd)) }
            .map_err(|e| format!("CreateForWindow(HWND={hwnd}) failed: {e}"))?;

        let item_size = item.Size().unwrap_or(SizeInt32 {
            Width: fallback_width as i32,
            Height: fallback_height as i32,
        });
        let width = (item_size.Width.max(1)) as u32;
        let height = (item_size.Height.max(1)) as u32;

        let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            SizeInt32 {
                Width: width as i32,
                Height: height as i32,
            },
        )
        .map_err(|e| format!("Direct3D11CaptureFramePool::CreateFreeThreaded failed: {e}"))?;

        let frame_arrived = Arc::new(AtomicBool::new(false));
        let arrived_count = Arc::new(AtomicU64::new(0));
        let arrived_flag = Arc::clone(&frame_arrived);
        let arrived_counter = Arc::clone(&arrived_count);

        frame_pool
            .FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
                move |_, _| {
                    arrived_flag.store(true, Ordering::Release);
                    arrived_counter.fetch_add(1, Ordering::Relaxed);
                    Ok(())
                },
            ))
            .map_err(|e| format!("Register FrameArrived handler failed: {e}"))?;

        let session = frame_pool
            .CreateCaptureSession(&item)
            .map_err(|e| format!("CreateCaptureSession failed: {e}"))?;

        // Best-effort borderless capture (available on Windows 11 / Win10 2104+).
        let borderless_enabled = session.SetIsBorderRequired(false).is_ok();
        let _ = session.SetIsCursorCaptureEnabled(false);

        session
            .StartCapture()
            .map_err(|e| format!("StartCapture failed: {e}"))?;

        let (shared_tex, shared_tex_handle) = create_shared_texture(&d3d_device, width, height)?;

        Ok(Self {
            d3d_device,
            context,
            context4,
            fence,
            fence_nt_handle,
            fence_event,
            fence_value: 0,
            winrt_device,
            _item: item,
            frame_pool,
            session,
            shared_tex,
            shared_tex_handle,
            width,
            height,
            frame_arrived,
            arrived_count,
            borderless_enabled,
        })
    }

    pub fn shared_texture_handle(&self) -> isize {
        self.shared_tex_handle
    }

    pub fn shared_fence_handle(&self) -> isize {
        self.fence_nt_handle
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn borderless_enabled(&self) -> bool {
        self.borderless_enabled
    }

    pub fn total_wgc_callbacks(&self) -> u64 {
        self.arrived_count.load(Ordering::Relaxed)
    }

    /// CPU fallback synchronization if the GPU backend cannot import the shared fence directly.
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

    /// Drains pending WGC frames, keeps the latest frame, copies GPU-to-GPU into `shared_tex`,
    /// and signals the shared fence.
    pub fn poll_and_copy_latest_frame(&mut self) -> Result<CaptureUpdate, String> {
        let mut latest_frame: Option<Direct3D11CaptureFrame> = None;
        while let Ok(frame) = self.frame_pool.TryGetNextFrame() {
            latest_frame = Some(frame);
        }

        let Some(frame) = latest_frame else {
            return Ok(CaptureUpdate::NoNewFrame);
        };
        self.frame_arrived.store(false, Ordering::Release);

        let content_size = frame
            .ContentSize()
            .map_err(|e| format!("frame.ContentSize failed: {e}"))?;
        let target_w = content_size.Width.max(1) as u32;
        let target_h = content_size.Height.max(1) as u32;

        let mut resized = false;
        let mut old_handle_to_close = None;

        if target_w != self.width || target_h != self.height {
            self.frame_pool
                .Recreate(
                    &self.winrt_device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    2,
                    SizeInt32 {
                        Width: target_w as i32,
                        Height: target_h as i32,
                    },
                )
                .map_err(|e| format!("frame_pool.Recreate failed: {e}"))?;

            let (new_tex, new_handle) =
                create_shared_texture(&self.d3d_device, target_w, target_h)?;
            old_handle_to_close = Some(self.shared_tex_handle);
            self.shared_tex = new_tex;
            self.shared_tex_handle = new_handle;
            self.width = target_w;
            self.height = target_h;
            resized = true;
        }

        let surface = frame
            .Surface()
            .map_err(|e| format!("frame.Surface failed: {e}"))?;
        let access: IDirect3DDxgiInterfaceAccess = surface
            .cast()
            .map_err(|e| format!("Cast IDirect3DSurface to IDirect3DDxgiInterfaceAccess failed: {e}"))?;
        let src_tex: ID3D11Texture2D = unsafe { access.GetInterface() }
            .map_err(|e| format!("GetInterface::<ID3D11Texture2D> failed: {e}"))?;

        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { src_tex.GetDesc(&mut src_desc) };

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

        let copy_start = Instant::now();
        unsafe {
            self.context.CopySubresourceRegion(
                &self.shared_tex,
                0,
                0,
                0,
                0,
                &src_tex,
                0,
                Some(&src_box),
            );
            self.fence_value += 1;
            self.context4
                .Signal(&self.fence, self.fence_value)
                .map_err(|e| format!("ID3D11DeviceContext4::Signal failed: {e}"))?;
            self.context.Flush();
        }
        let copy_submit_us = copy_start.elapsed().as_secs_f64() * 1_000_000.0;

        Ok(CaptureUpdate::Updated {
            width: self.width,
            height: self.height,
            resized,
            shared_tex_handle: self.shared_tex_handle,
            old_handle_to_close,
            fence_value: self.fence_value,
            copy_submit_us,
        })
    }
}

impl Drop for D3d11SharedCapture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.frame_pool.Close();
        close_nt_handle(self.fence_event);
        close_nt_handle(self.shared_tex_handle);
        close_nt_handle(self.fence_nt_handle);
    }
}
