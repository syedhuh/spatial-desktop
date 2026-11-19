# Supporting Research: OS Window Capture, Virtual Displays & Input Routing (Windows & Fedora Linux)

> **Document Role:** Systems engineering reference for `spatial-platform-windows` and `spatial-platform-linux`.

---

## 1. Windows 10/11 Integration Deep Dive

### 1.1 Zero-Copy `Windows.Graphics.Capture` (WGC) Pipeline
1. **Creating the Capture Target:**
   - Given a Win32 `HWND`, obtain `IGraphicsCaptureItemInterop` via `RoGetActivationFactory("Windows.Graphics.Capture.GraphicsCaptureItem")` and call `CreateForWindow(hwnd)`.
2. **Free-Threaded Frame Pool:**
   - Create a Direct3D 11 device (`D3D11CreateDevice` with `D3D11_CREATE_DEVICE_BGRA_SUPPORT`), wrap it in an `IDirect3DDevice` (`CreateDirect3D11DeviceFromDXGIDevice`), and call `Direct3D11CaptureFramePool::CreateFreeThreaded(device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)`.
   - Configure the session:
     ```rust
     session.SetIsBorderRequired(false)?; // Windows 11 / Win10 2104+ borderless capture
     session.SetIsCursorCaptureEnabled(false)?; // Hide OS cursor in capture; we render a 3D cursor
     ```
3. **Sharing the Texture Zero-Copy with `wgpu`:**
   - Each `Direct3D11CaptureFrame` exposes an `ID3D11Texture2D` on the GPU.
   - Because WGC allocates internal frame pool textures without `D3D11_RESOURCE_MISC_SHARED_NTHANDLE`, the capture worker performs a single sub-0.1ms GPU-to-GPU `ID3D11DeviceContext::CopyResource` into a persistent per-window shared texture allocated with `D3D11_RESOURCE_MISC_SHARED_NTHANDLE | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX` (or `D3D11_RESOURCE_MISC_SHARED`), whose NT `HANDLE` is imported once into `wgpu` (`Vulkan` via `VK_KHR_external_memory_win32` or `DX12` via `ID3D12Device::OpenSharedHandle`).
   - Result: **100% of pixel data stays in VRAM**, avoiding any PCIe GPU $\rightarrow$ CPU $\rightarrow$ GPU copy.

### 1.2 Virtual Display (`IddCx`) vs. Off-Screen Coordinate Parking
- **Primary Strategy (Virtual Display Driver `IddCx`):**
  - When an `IddCx` virtual display is present (e.g., positioned at virtual desktop coordinates `(3840, 0)` to `(7680, 2160)`), `OsWindowController::host_window_in_spatial_space(hwnd)` moves the target `HWND` onto the virtual monitor via `SetWindowPos(hwnd, HWND_TOP, virt_x, virt_y, w, h, SWP_NOACTIVATE)`.
  - Because Windows DWM treats the `IddCx` display as an active monitor, Chromium, Electron (VS Code), and WinUI 3 apps continue rendering at full refresh rate without covering Physical Monitor 1.
- **Fallback Strategy (Zero-Driver Off-Viewport / Cloaked Z-Order Parking):**
  - On systems without a virtual display driver installed, the window is parked within the desktop coordinate area such that at least a small anchor strip overlaps the active display behind our borderless full-screen 3D window (`HWND_BOTTOM`), keeping DWM composition active.

### 1.3 Native Cursor & Keyboard Routing Mechanics
When the user moves their mouse over a 3D window panel in the spatial viewport:
1. **While Orbiting Camera (`Right-Click + Drag`):**
   - The cursor is locked to the 3D host window (`winit::window::CursorGrabMode::Locked` / `Confined`) and hidden.
2. **While Interacting with a 3D Window Panel:**
   - Our 3D raycaster computes the exact 2D pixel coordinate $(x_{\text{client}}, y_{\text{client}})$ on the target window, converts it via `ClientToScreen(target_hwnd, &mut pt)` to global virtual desktop coordinates $(X_{\text{virt}}, Y_{\text{virt}})$, and routes the pointer event via `SetCursorPos` + `SendInput`.
   - **Preventing Physical Cursor Confusion:** Our 3D host window registers for raw hardware mouse deltas (`RegisterRawInputDevices` with `RIDEV_INPUTSINK`) and installs a lightweight low-level mouse hook (`WH_MOUSE_LL`) when in active 3D mode. When the user moves the physical mouse by $(\Delta x, \Delta y)$, our spatial cursor moves smoothly across the 3D scene; whenever the raycast hits a live 3D window panel, the OS cursor is transparently warped to the corresponding $(X_{\text{virt}}, Y_{\text{virt}})$ on the virtual display so the target application processes genuine OS hover, drag, scroll, and right-click context menus!

---

## 2. Fedora KDE Linux Integration Deep Dive

### 2.1 Why We Support Both Embedded Wayland (`Smithay`) and Host Mirror (`PipeWire`)
On Fedora KDE Plasma 6 (Wayland):
1. **Tier 1: Embedded Wayland Sub-Compositor (`Smithay` + rootless `XWayland`)**
   - Our 3D engine creates a listening Wayland socket (`WAYLAND_DISPLAY=spatial-wayland-0`) and an on-demand `XWayland` instance.
   - Any Linux application launched from our Spatial Launcher (e.g., Firefox, VS Code, Konsole, Dolphin) connects directly to our engine as its Wayland compositor.
   - **Zero-Copy DMA-BUF:** Client apps submit `zwp_linux_dmabuf_v1` buffers directly to our engine, which imports their file descriptors (`fd`) into Vulkan (`VK_EXT_external_memory_dma_buf`) with **zero copies**.
   - **Zero-Hack Input:** Pointer motion, clicks, scroll events, and keyboard focus are sent directly to the target window via standard Wayland `wl_pointer` and `wl_keyboard` protocol events. Context menus (`xdg_popup`) provide their exact parent-relative coordinates natively via the `xdg_shell` protocol!
2. **Tier 2: Host KDE Desktop Window Mirror (`PipeWire` + `xdg-desktop-portal` + `libei`)**
   - For capturing windows already running on the outer KDE Plasma desktop, we request a window stream via `ashpd::desktop::screencast::Screencast`, negotiate `SPA_DATA_DmaBuf` buffers over `pipewire-rs`, and forward input via `libei` (`org.freedesktop.portal.RemoteDesktop`).
