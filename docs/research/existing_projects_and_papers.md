# Supporting Research: Existing Spatial Desktops, Window Capture Projects & Academic Literature

> **Document Role:** Deep-dive reference catalog evaluating open-source repositories, historical spatial desktop implementations, and peer-reviewed papers relevant to `spatial-desktop`.

---

## 1. Functional Open-Source Implementations

### 1.1 Magpie (Windows Window Capture + Shader Scaling + Cursor Remapping)
- **Repository:** `https://github.com/Blinue/Magpie` (Active, GPLv3)
- **What It Implements:** Captures an existing windowed Win32 application on Windows 10/11, renders it through custom DirectX 11 HLSL shaders in a borderless full-screen host window, and remaps hardware mouse cursor events back to the original application window while supporting popup menus.
- **Technologies Used:** C++20, WinRT `Windows.Graphics.Capture` (`Direct3D11CaptureFramePool`), Direct3D 11, Win32 Mouse Hooks / Cursor Confinement (`ClipCursor`, `SetCursorPos`).
- **Architectural Concepts to Adapt:**
  1. **Zero-Copy Frame Extraction:** Uses `IDirect3DDxgiInterfaceAccess::GetInterface` on `Direct3D11CaptureFrame.Surface()` to extract the underlying `ID3D11Texture2D` directly on the GPU.
  2. **Cursor Handoff Without Losing Focus:** Demonstrates how a borderless topmost render window can present a custom rendered cursor while keeping the target Win32 `HWND` active and responsive to native hover, drag, and right-click context menus.
- **Limitations:** Only handles a single 2D scaled window rather than multiple 3D raycasted surfaces.

### 1.2 Virtual-Display-Driver (`IddCx` Windows Virtual Monitor)
- **Repository:** `https://github.com/VirtualDrivers/Virtual-Display-Driver` (Active, MIT/GPL)
- **Official Microsoft Sample:** `https://github.com/microsoft/Windows-driver-samples/tree/main/video/IndirectDisplay`
- **What It Implements:** A user-mode Windows Indirect Display Driver (`IddCx`) that creates one or more virtual monitors (`1920x1080`, `2560x1440`, `3840x2160` at $60\text{--}240\text{ Hz}$) recognized by Windows DWM as real hardware displays.
- **Relevance to `spatial-desktop`:**
  - Solves the single-monitor occlusion problem on Windows: our 3D spatial environment runs full-screen on Physical Monitor 1 while captured applications (Chrome, VS Code, File Explorer) live un-minimized on Virtual Monitor 2.
  - Because Windows treats Virtual Monitor 2 as an active display, hardware acceleration, `WM_PAINT`, DirectComposition, and child popup menus function at 100% fidelity without ever flashing on Physical Monitor 1.

### 1.3 `windows-capture` (Rust Windows Graphics Capture Library)
- **Repository:** `https://github.com/NiiightmareXD/windows-capture` (Active, MIT)
- **What It Implements:** High-performance Rust bindings for `Windows.Graphics.Capture` supporting per-window (`HWND`) and per-monitor capture, border toggle (`IsBorderRequired(false)`), and cursor toggle (`IsCursorCaptureEnabled(false)`).
- **Adaptation Opportunity:** While its high-level callback exposes CPU frame buffers for screen recorders, its internal D3D11 free-threaded frame pool setup in Rust (`windows-rs`) serves as a clean blueprint for our zero-copy `ID3D11Texture2D` $\rightarrow$ `IDXGIResource1::CreateSharedHandle` pipeline.

### 1.4 SimulaVR (Linux 3D Spatial Window Compositor)
- **Repository:** `https://github.com/SimulaVR/Simula` (Active, GPLv3)
- **What It Implements:** A full 3D spatial desktop for Linux built on Godot Engine + `wlroots` / `XWayland`. Every Wayland and X11 application renders into an off-screen surface mapped onto a 3D floating quad that can be moved, tilted, resized, and curvature-adjusted.
- **Architectural Concepts to Adapt:**
  1. **Text Readability Pipeline:** Documented extensive experimentation proving that default engine texture filtering ruins 2D desktop fonts in 3D space; introduced supersampled virtual resolutions + mipmapped sharpening shaders.
  2. **Embedded Wayland/XWayland Architecture:** Shows how acting as a nested Wayland compositor on Linux eliminates screen-capture permission popups and provides native `wl_pointer` / `wl_keyboard` input routing.
- **Limitations:** Linux-only and coupled to VR headsets / Godot 3 + Haskell FFI.

### 1.5 xrdesktop (Freedesktop / Collabora KDE KWin & GNOME 3D Window Mirror)
- **Repository:** `https://gitlab.freedesktop.org/xrdesktop/xrdesktop` (Archived/Reference, MIT)
- **What It Implements:** Modular C libraries (`gulkan`, `gxr`, `libinputsynth`, `krdesktop` KWin effect) that mirror existing desktop windows into a 3D scene arranged on a spherical/cylindrical manifold.
- **Architectural Concepts to Adapt:**
  1. **Zero-Copy External Memory (`VK_EXT_external_memory_dma_buf` / `VK_KHR_external_memory_win32`):** Demonstrates importing OS compositor textures directly into Vulkan `VkImage` handles.
  2. **Spherical/Cylindrical Window Manifold Math:** Implements clean spherical positioning $(\theta, \phi, r)$ and curved cylindrical window meshes.

### 1.6 Smithay (Rust Wayland Compositor Building Blocks)
- **Repository:** `https://github.com/Smithay/smithay` (Active, MIT — powers System76's `cosmic-comp` and `niri`)
- **What It Implements:** Safe, modular Rust crates for hosting Wayland clients, managing `linux-dmabuf-v1` GPU buffers, running rootless `XWayland`, and dispatching `wl_seat` pointer/keyboard events.
- **Relevance to `spatial-desktop`:** Enables our Phase 6 Fedora Linux backend (`spatial-platform-linux`) to host Linux apps in 3D with zero-copy `DMA-BUF` textures in pure Rust.

---

## 2. Historical & Conceptual Spatial Desktop Systems

| System | Era & Creator | Key Contributions & Lessons Learned |
|---|---|---|
| **The Task Gallery** | 2000 (Microsoft Research) | Hosted real Windows 2000 applications inside a Direct3D hallway/stage using off-screen redirection and input forwarding. **Lesson:** Users disliked free 6-DOF flying camera movement; constraining the camera and snapping windows to a predictable focal stage improved productivity. |
| **Project Looking Glass** | 2003–2007 (Sun Microsystems, Hideya Kawahara) | Used a stationary 2D monitor viewport where inactive windows could be rotated edge-on ($75^\circ$ yaw tilt) at the sides of the screen to save space while staying live, and flipped around to reveal notes/settings on the back of the window. **Lesson:** Subtle 3D tilt and translucent chrome enhance a 2D monitor without needing VR. |
| **Compiz / Beryl 3D Desktop Cube** | 2006–2010 (Linux X11 OpenGL Compositor) | Rotated workspaces as faces of a 3D cylinder/cube or arranged floating windows in 3D (`Ring Switcher`, `Freewins`). **Lesson:** Proved that 3D desktop compositing can run with negligible GPU overhead ($< 2\%$) when textures are shared zero-copy from the window system. |
| **Apple visionOS & Meta Horizon OS** | 2023–2026 (Commercial Spatial OS) | Established modern visual design standards: translucent specular glass borders, bottom Capsule grab bar for 3D repositioning, glowing corner handles for resize, automatic yaw billboarding toward the user, and dimming/receding of unfocused panels. |
