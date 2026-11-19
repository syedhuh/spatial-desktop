# Spatial Desktop Environment: Comprehensive Research, Architecture & Development Blueprint

> **Document Status:** Master Research & Architectural Blueprint (Phase 0 — Research & Planning Only)  
> **Target Platforms:** Windows 10/11 (Active Scope: Phases 0–5) & Fedora KDE Linux (Deferred Future Path — Phase 6 Only; No Stubs Built Early)  
> **Hardware Target:** Standard Consumer Monitor, Mouse & Keyboard, Consumer Integrated/Discrete GPU (No VR/AR Headset or Specialized Tracking Required)

---

## 1. Executive Summary

This blueprint defines the technical research, architectural design, platform integration strategy, and multi-agent development roadmap for a **3D Spatial Desktop Environment** that runs on top of an existing operating system (Windows first, Fedora KDE Linux second).

Inspired by spatial computing interfaces such as **Apple Vision Pro (visionOS)** and **Meta Horizon OS**, the project transforms a standard 2D computer monitor into a high-field-of-view viewport looking into a minimalist 3D workspace. Instead of requiring a head-mounted display or webcam tracking, the seated user remains stationary at the origin and navigates an expansive ($\sim 160^\circ$ angular span) workspace using intuitive mouse-controlled camera rotation (`Right-Click + Drag`), while interacting directly with live, floating 2D application panels in 3D space (`Left-Click`, `Drag`, `Scroll`, `Keyboard`).

### Key Architectural Pillars
1. **Live OS Applications in 3D (Not Static Mockups):** Real desktop applications (Chrome, VS Code, File Explorer, terminals) run natively and are captured in real time as GPU textures via **Windows Graphics Capture (WGC)** on Windows and **PipeWire + DMA-BUF** (or nested Wayland) on Fedora KDE.
2. **Virtual Display Hosting & Native Input Routing:** Because operating systems pause rendering for minimized windows and modern applications (Chromium/Electron) reject synthetic background window messages (`PostMessage`), the architecture prioritizes hosting captured windows on an active **Virtual Display / Off-Screen Coordinate Space** (via Windows Indirect Display Driver `IddCx` or off-viewport parking) and routing genuine OS-level input via **3D Raycast $\rightarrow$ 2D UV $\rightarrow$ Controlled Cursor Remapping / SendInput** with an optional **Native 2D Pop-Out Fallback** for protected or elevated windows.
3. **Configurable Multi-Projection Camera & Curved Workspace:** To prevent severe rectilinear stretching and maintain **crisp text readability** across a $160^\circ$ workspace, the system separates **Total Workspace Angular Span** ($160^\circ\text{--}180^\circ$ cylindrical/spherical canvas) from **Simultaneous Display Field of View** ($85^\circ\text{--}120^\circ$ configurable viewport), combining curved/hemispherical panel arrangements with a **Configurable Multi-Projection Camera** (Standard Rectilinear, Cylindrical-Stereographic / Panini projection, and Mipmapped Anisotropic/Supersampled Text Filtering).
4. **Low-Overhead Systems Architecture:** A comparative evaluation of three candidate stacks recommends a **Rust or Modern C++20 native core with explicit OS-native zero-copy GPU texture interoperability** (`DXGI Shared Handles` $\leftrightarrow$ `D3D11/Vulkan/wgpu-hal` on Windows; `DMA-BUF` $\leftrightarrow$ `Vulkan` on Fedora), keeping idle RAM and GPU usage suitable for an everyday desktop environment.
5. **Incremental Validation Before Full Commitment:** Development starts with a targeted **Phase 0 Proof-of-Concept Benchmark** (evaluating projection text clarity and zero-copy WGC texture import) followed by six incremental milestones from a basic 3D camera viewport to full OS application integration.

---

## 2. Interpretation of the Project Vision

### 2.1 Core Concept: The Monitor as a Spatial Viewport
Conventional desktops constrain window management to a flat 2D rectangle limited by the physical monitor's pixel dimensions. Users rely on `Alt+Tab`, overlapping stacks, or separate virtual desktops that hide background context.

By treating the physical monitor as a movable viewport into a 3D hemisphere surrounding a stationary seated viewpoint:
- **Spatial Memory Replaces Tab Switching:** Windows occupy persistent physical directions (e.g., reference docs angled $35^\circ$ to the left, code editor dead center, terminal and system monitor $35^\circ$ to the right). Glancing left or right via a quick `Right-Click + Drag` brings peripheral windows into central focus smoothly.
- **Depth as Information Hierarchy:** Active windows sit at a comfortable primary reading distance ($z = -1.2\text{ m}$ virtual radius), while reference or background windows can be pushed deeper ($z = -1.8\text{ m}$ to $-2.5\text{ m}$), dimmed, and throttled in capture frame rate to conserve system resources while remaining visible in peripheral space.
- **Minimalist Visual Discipline:** Following visionOS spatial design principles, the environment avoids busy 3D room clutter, excessive animations, or gamified gimmicks. Translucent frosted-glass window chrome, subtle contact shadows/ambient occlusion, and a calm dark void or clean 360° equirectangular backdrop keep focus on the user's actual work.

### 2.2 Explicit Distinction: Confirmed Facts vs. Assumptions vs. Recommendations

| Category | Statement | Classification |
|---|---|---|
| **OS Window Capture** | Windows 10 (1903+) and Windows 11 provide hardware-accelerated per-window frame capture (`Windows.Graphics.Capture`) outputting `ID3D11Texture2D` surfaces on the GPU. | **Confirmed Fact** |
| **Minimized Windows** | When a Win32 window is minimized (`SW_MINIMIZE`), the Windows Desktop Window Manager (DWM) stops rendering its client area updates, freezing captured textures. | **Confirmed Fact** |
| **Synthetic Input Limits** | Chromium, Electron (VS Code), and modern UI frameworks track global hardware cursor position via `GetCursorPos()` and ignore or mishandle background `PostMessage(WM_MOUSEMOVE/WM_LBUTTONDOWN)` when the cursor is elsewhere. | **Confirmed Fact** |
| **Wide-FOV Distortion** | A standard rectilinear perspective projection matrix stretches peripheral geometry proportionally to $\tan(\theta)/\cos(\theta)$, degrading text legibility past $\sim 100^\circ\text{--}110^\circ$ horizontal FOV. | **Confirmed Fact** |
| **Linux Wayland Security** | Fedora KDE (Wayland) isolates client windows by design; apps cannot enumerate, move, or inject input into arbitrary windows without compositor protocols (`KWin` scripts, `xdg-desktop-portal`, `libei`). | **Confirmed Fact** |
| **Cursor Teleport Viability** | Rapidly warping the hardware cursor to an off-screen/virtual display coordinate during active 3D panel interaction (while hiding the OS cursor and rendering a 3D spatial cursor) will allow 95%+ of standard Win32/Electron apps to handle hover, drag, scroll, and context menus natively. | **Technical Assumption** (To be validated in Phase 0/4 PoC) |
| **Projection Readability** | Combining an $85^\circ\text{--}105^\circ$ displayed FOV (with optional Panini projection up to $130^\circ$) looking into a $160^\circ$ cylindrical workspace provides better text legibility than forcing a simultaneous $160^\circ$ single-frame lens distortion. | **Architectural Recommendation** |
| **Primary Stack** | A **Rust Core + `wgpu` (with `wgpu-hal` D3D11/DXGI & Vulkan DMA-BUF interop)** or **C++20 + DirectX 11 / Vulkan** provides the optimal balance of zero-copy GPU texture sharing, low idle overhead, and cross-platform portability. | **Architectural Recommendation** |

---

## 3. Existing Projects and Implementations

The following table and analysis evaluate real-world projects across spatial computing, XR window compositors, window capture utilities, and wide-FOV rendering. Detailed notes are also maintained in [existing_projects_and_papers.md](./docs/research/existing_projects_and_papers.md).

### 3.1 Comparative Survey of Existing Projects

| Project | Status | Platform | Core Technologies | What It Implements | Relevance & Reuse Opportunity |
|---|---|---|---|---|---|
| **[SimulaVR](https://github.com/SimulaVR/Simula)** | Active Open Source (GPLv3) | Linux | Godot 3 (Haskell + C++), wlroots / XWayland, OpenVR/OpenXR | Full 3D VR Linux desktop running as a nested Wayland/XWayland compositor inside Godot; renders real Linux apps as 3D quads with crisp text shaders. | **High:** Proves how a 3D engine (Godot) can act as a spatial window manager with custom sharpening shaders for 2D text in 3D space. |
| **[xrdesktop](https://gitlab.freedesktop.org/xrdesktop/xrdesktop)** | Archived / Maintenance (MIT) | Linux (KDE KWin / GNOME) | C, Gulkan (GL/Vulkan), OpenXR, KWin plugin | Mirrors existing X11/Wayland desktop windows into 3D space using zero-copy GPU texture extensions (`GL_EXT_memory_object_fd`) and cylindrical window layers. | **High:** Reference architecture for integrating with KDE KWin and rendering windows on curved/spherical spatial layouts without full compositor replacement. |
| **[Project Looking Glass (Sun Microsystems)](https://en.wikipedia.org/wiki/Project_Looking_Glass)** | Historical Open Source (GPLv2, Discontinued) | Linux / Solaris / Windows | Java 3D, X11 compositing hooks | Pioneered 3D window rotation, translucent window frames, angled background parking, and live 2D X11 app interaction on a standard 2D monitor using mouse/keyboard. | **Very High (Conceptual):** Directly matches our monitor + mouse spatial desktop UX paradigm. Demonstrates depth-based window parking and tilt interactions. |
| **[Deskreen](https://github.com/pavlobu/deskreen)** / **[Sunshine](https://github.com/LizardByte/Sunshine)** | Active Open Source | Windows / Linux / macOS | C++ (Sunshine), WGC / DXGI Duplication, KMS / PipeWire, Virtual Displays | Low-latency GPU screen/window capture and virtual display integration on Windows and Linux. | **High:** Sunshine's C++ capture backends (`wgc`, `pipewire`, `kms`) and Virtual Display Driver integration are production references for zero-copy capture. |
| **[Virtual-Display-Driver (VDD)](https://github.com/VirtualDrivers/Virtual-Display-Driver)** | Active Open Source (MIT/GPL) | Windows 10/11 | C++, Windows Indirect Display Driver (`IddCx`), UMDF2 | User-mode virtual display driver that creates real software monitors recognized by Windows DWM at custom resolutions and refresh rates. | **Very High:** Enables parking real Windows applications on a dedicated off-screen virtual monitor so they stay un-minimized, hardware-accelerated, and interactive. |
| **[windows-capture (Rust)](https://github.com/NiiightmareXD/windows-capture)** | Active Open Source (MIT) | Windows 10/11 | Rust, `Windows.Graphics.Capture`, Direct3D 11 | Idiomatic Rust wrapper around Windows Graphics Capture API providing raw D3D11 textures or frame buffers for individual HWNDs or monitors. | **Very High:** Can be adapted directly for our Windows capture backend in Rust, avoiding boilerplate WinRT/COM ceremony. |
| **[Magpie](https://github.com/Blinue/Magpie)** | Active Open Source (GPLv3) | Windows 10/11 | C++20, WinRT WGC, DirectX 11, HLSL Shaders, Cursor Hook | Captures a windowed Win32 app via WGC, renders it full-screen through custom HLSL scaling shaders, and intercepts/remaps mouse cursor coordinates back to the original HWND. | **Critical Reference:** Solves the exact **WGC + D3D11 + Cursor Remapping + Popup Window** problem on Windows for a single window; we extend this concept to $N$ 3D windows. |
| **[Deskflow / Input Leap](https://github.com/deskflow/deskflow)** | Active Open Source (GPLv2) | Windows / Linux (X11 & Wayland `libei`) | C++, Win32 Low-Level Hooks (`SetWindowsHookEx`), `libei` / XDG InputCapture | Seamless mouse and keyboard capture, coordinate warping across virtual screens, and clipboard synchronization across Windows and Fedora Wayland. | **High:** Reference for cross-platform input capture, cursor locking, and Wayland `libei` input synthesis. |
| **[Smithay](https://github.com/Smithay/smithay)** | Active Open Source (MIT) | Linux (Wayland) | Rust, Wayland protocols, DRM/KMS, EGL/Vulkan DMA-BUF | Modular Rust library for building custom or nested Wayland compositors (powers Cosmic DE's `cosmic-comp` and `niri`). | **High (Linux Phase):** Ideal foundation for a future nested Wayland compositor backend on Fedora where Linux apps render directly into DMA-BUF textures owned by our engine. |

### 3.2 Key Lessons from Existing Implementations
1. **Why Project Looking Glass Succeeded UX-Wise:** Users on a 2D monitor do not want to walk around a 3D room (like *3DNA* or *Microsoft Bob*); they want stationary camera rotation and quick spatial grouping (tilting inactive windows to the sides).
2. **Why Magpie Is the Gold Standard for Windows App Hosting:** Rather than hooking inside target processes (which triggers anti-cheat/EDR alarms and breaks signed binaries), *Magpie* uses unintrusive **Windows Graphics Capture (`ID3D11Texture2D`)** combined with **coordinate-mapped cursor redirection**.
3. **Why SimulaVR Created Custom Text Shaders:** Standard bilinear filtering on angled 3D quads blurs 1px UI text strokes. High-anisotropy mipmapping ($16\times$), supersampled source windows ($1.25\times\text{--}1.5\times$ DPI), and contrast-adaptive sharpening (CAS) are essential for comfortable reading in 3D.

---

## 4. Academic Research and Technical References

### 4.1 Wide-FOV Perspective & Projection Mathematics
1. **Sharpless, T. K., Postle, B., & German, D. M. (2010).** *"Pannini: A New Projection for Rendering Wide Angle Perspective Images."* International Symposium on Computational Aesthetics in Graphics, Visualization, and Imaging (CAe 2010).
   - **Core Finding:** Standard rectilinear projection stretches horizontal and vertical dimensions at the periphery as $\sec^2(\theta/2)$, causing severe distortion above $90^\circ$ FOV. The **General Panini Projection** projects the viewing sphere onto a vertical cylinder first, then stereographically from a point at distance $d$ behind the cylinder center onto the image plane.
   - **Application to Our Project:** Keeps all vertical lines strictly vertical (critical for rectangular application windows!) while gently curving long horizontal spans and preserving proportion in peripheral windows up to $140^\circ\text{--}150^\circ$ FOV.
   - **Reference Link:** [Pannini Paper PDF (Postle.net)](http://www.postle.net/bruno/2010-06-10-cae-panini/pannini.pdf) | [Panini Tool Source (GitHub)](https://github.com/bpostle/panini)

2. **Zorin, D., & Barr, A. H. (1995).** *"Correction of Geometric Perceptual Distortions in Pictures."* Proceedings of ACM SIGGRAPH 1995.
   - **Core Finding:** Quantifies the perceptual trade-off between straight-line preservation (rectilinear) and shape/local-angle preservation (stereographic/conformal) in wide-angle computer graphics. Proposes parametric blends that remain rectilinear near the foveal center ($<45^\circ$) and transition smoothly toward conformal stereographic compression in the periphery.
   - **Application to Our Project:** Guides our **Hybrid Foveal-Rectilinear + Peripheral-Panini Shader** so that the active window in the center of the monitor has zero geometric warp for crisp code/text reading.

### 4.2 Spatial Window Management & 3D Desktop HCI
3. **Robertson, G., van Dantzich, M., Robbins, D., Czerwinski, M., Hinckley, K., Risden, K., Thiel, D., & Gorokhovsky, V. (2000).** *"The Task Gallery: A 3D Window Manager."* Proceedings of the SIGCHI Conference on Human Factors in Computing Systems (CHI '00), pp. 494–501. Microsoft Research.
   - **Core Finding:** Empirical user studies at Microsoft Research hosting real Windows 2000 applications inside a Direct3D environment via input redirection. Found that users strongly leverage spatial memory when windows are arranged around a central focal stage, and that constraining window rotation/depth to structured guides prevents user disorientation ("lost in 3D space").
   - **Reference Link:** [Microsoft Research Publication](https://www.microsoft.com/en-us/research/publication/the-task-gallery-a-3d-window-manager/)

4. **Ens, B., Finnegan, R., & Irani, P. (2014).** *"The Personal Cockpit: A Spatial Interface for Effective Task Switching on Head-Worn Displays."* Proceedings of ACM CHI 2014.
   - **Core Finding:** Demonstrates that arranging floating 2D windows on an ego-centric spherical or cylindrical manifold around a seated user minimizes angular travel time and maximizes visual comfort compared to unconstrained 6-DOF placement.

5. **Apple Inc. (2023–2026).** *"Human Interface Guidelines: Designing for visionOS — Spatial Layout, Ergonomics, and Glass Materials."*
   - **Core Finding:** Establishes ergonomic angular limits: primary workspace content within $\pm 30^\circ$ horizontal and $+10^\circ / -25^\circ$ vertical; extended workspace spanning up to $160^\circ$ horizontal via head/camera turn; dynamic scale compensation so windows placed further away automatically scale or maintain readable angular font size (minimum $\sim 20\text{--}24$ pixels per degree equivalent).
   - **Reference Link:** [Apple Developer visionOS HIG](https://developer.apple.com/design/human-interface-guidelines/designing-for-visionos)

### 4.3 Official OS Graphics & Capture References
6. **Microsoft Docs:** [Windows.Graphics.Capture Namespace](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture) & [Direct3D11CaptureFramePool](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.direct3d11captureframepool)
7. **Microsoft Docs:** [Indirect Display Driver Model Overview (IddCx)](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/indirect-display-driver-model-overview)
8. **Freedesktop / Wayland / PipeWire:** [PipeWire DMA-BUF Streaming Guide](https://docs.pipewire.org/page_dma_buf.html) & [XDG Desktop Portal ScreenCast API](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html)

---

## 5. Technology Comparison

Per our engineering requirements, we compare **three architectural candidates** across seven weighted criteria before recommending the technology stack. A deep-dive benchmark plan is also included in [technology_comparison.md](./docs/research/technology_comparison.md).

### 5.1 The Three Architectural Candidates

#### Candidate A: Rust Core + `wgpu` (with `wgpu-hal` Native Texture Interop) + Optional Lightweight ECS
- **Architecture:** Single unified Rust codebase. Uses `winit` for windowing/raw mouse input, `wgpu` for cross-platform rendering (DirectX 12 / Vulkan backends), drops down to `wgpu-hal` (`dx12` / `vulkan`) to import external OS GPU textures (`IDXGIResource1` shared handles on Windows; `DMA-BUF` file descriptors via `VK_EXT_external_memory_dma_buf` on Linux), and uses `windows-rs` (Windows) and `ash`/`pipewire-rs`/`smithay` (Fedora) for OS integration.
- **Pros:** Memory-safe concurrency across capture threads; unified language across Windows and Fedora; very low idle RAM ($\sim 40\text{--}80\text{ MB}$); modern WGSL shader pipeline for custom Panini/Mipmap/CAS shaders; first-class citizens in both Windows (`windows-rs`) and Linux Wayland (`smithay`) ecosystems.
- **Cons:** `wgpu`'s safe public API does not expose zero-copy `ID3D11Texture2D` / `DMA-BUF` import directly—requires writing ~250 lines of `unsafe` `wgpu-hal` interop code per platform (using D3D11-on-12 or shared NT handles on Windows, and `ash` Vulkan image import wrapped via `wgpu::hal::api::Vulkan` on Linux).

#### Candidate B: Modern C++20 Core + DirectX 11/12 (Windows) & Vulkan / SDL3 (Cross-Platform)
- **Architecture:** Pure C++20 application using `SDL3` (windowing, high-precision raw mouse deltas, cross-platform input), combined with an explicit rendering RHI (or `SDL_GPU` / `bgfx` / raw Vulkan + D3D11 interop), WinRT C++/WinRT for `Windows.Graphics.Capture`, and PipeWire C API on Linux.
- **Pros:** Zero impedance mismatch with Windows Graphics Capture (`C++/WinRT` natively yields `ID3D11Texture2D*` without any FFI or handle-sharing overhead if rendering in D3D11, or trivial `OpenSharedResource1` in D3D12/Vulkan); battle-tested in tools like *OBS Studio*, *Magpie*, and *Sunshine*; lowest possible binary size and runtime overhead.
- **Cons:** Higher boilerplate and manual memory/thread safety hazard across asynchronous multi-window capture callbacks; requires maintaining either two RHI backends (D3D11 + Vulkan) or Vulkan-everywhere with `VK_KHR_external_memory_win32` (converting WGC's D3D11 texture to Vulkan via keyed mutex/shared NT handle).

#### Candidate C: Hybrid Native Core (Rust or C++20 OS Daemon/Library) + High-Level Engine (`Godot 4` via GDExtension or `Bevy`)
- **Architecture:** A full 3D engine (Godot 4 or Bevy) manages the 3D scene graph, spatial UI widgets, animations, and lighting, while a compiled Rust/C++ plugin (GDExtension or Bevy Plugin) handles OS window enumeration, WGC/PipeWire capture, and input routing.
- **Pros:** Fastest Phase 1–3 visual prototyping (built-in PBR lighting, skyboxes, 3D gizmos, UI layout containers, text rendering, and animation curves).
- **Cons:**
  - **In Godot 4:** Importing an external `ID3D11Texture2D` or `DMA-BUF` into Godot's `RenderingDevice` (Vulkan) without a CPU round-trip requires custom engine-level `RenderingDeviceDriverVulkan` hooks or waiting on external texture import APIs. Additionally, applying a custom global non-linear projection (Panini) while keeping 3D raycasting aligned requires overriding the engine's camera/post-processing pipeline. Higher idle footprint ($\sim 180\text{--}350\text{ MB}$ RAM).
  - **In Bevy:** Since Bevy is built directly on `wgpu`, it shares Candidate A's `wgpu-hal` capabilities, though Bevy's major version upgrades (every 3–4 months) can introduce API churn if third-party plugins are relied upon.

### 5.2 Comparative Evaluation Matrix

| Evaluation Criterion | Candidate A: Rust + `wgpu` (`wgpu-hal` Interop) | Candidate B: C++20 + SDL3 + Vulkan / D3D11 | Candidate C: Hybrid (Godot 4 + C++/Rust GDExtension) |
|---|---|---|---|
| **1. Zero-Copy GPU Texture Interop (DXGI & DMA-BUF)** | **High (8.5/10)** — Achievable via `wgpu-hal` external texture wrapping (`VK_KHR_external_memory_win32` / `dx12` shared NT handles & `VK_EXT_external_memory_dma_buf`). | **Highest (10/10)** — Direct native access to `ID3D11Texture2D` (Windows) and `VkImage` + `DMA-BUF` (Linux) with zero abstraction barriers. | **Medium (6/10)** — Godot's `RenderingDevice` abstracts `VkImage` creation; zero-copy D3D11 $\rightarrow$ Vulkan import via GDExtension is awkward and fragile across engine updates. |
| **2. Input Routing Latency & OS Integration** | **Highest (9.5/10)** — `windows-rs` gives 1:1 access to Win32 (`SendInput`, `SetCursorPos`, WGC, UIAutomation); Rust has official `pipewire`/`libei` bindings. | **Highest (10/10)** — Native C++/WinRT and Win32 headers on Windows; native `libpipewire` and `libei` C headers on Fedora. | **High (8/10)** — Handled by the native C++/Rust GDExtension, though frame synchronization with the engine main loop adds a minor boundary. |
| **3. Idle RAM & GPU Footprint (Desktop Suitability)** | **Excellent (9.5/10)** — $\sim 45\text{--}75\text{ MB}$ RAM idle; supports reactive rendering / frame throttling when idle. | **Excellent (10/10)** — $\sim 30\text{--}60\text{ MB}$ RAM idle; minimal background overhead. | **Moderate (6.5/10)** — $\sim 200\text{--}350\text{ MB}$ RAM baseline; game-loop runtime overhead even when desktop is static. |
| **4. Custom Projection Shader & Raycast Control** | **Highest (9.5/10)** — Full control over vertex/fragment/compute passes and analytic inverse-Panini raycasting in pure Rust math (`glam`). | **Highest (9.5/10)** — Full control over HLSL/GLSL pipelines and custom camera projection math (`GLM`). | **Medium-High (7/10)** — Full-screen post-process Panini shader is easy, but matching 3D physics raycasts to post-process warped screen coordinates requires custom raycasters. |
| **5. Spatial UI & Chrome Development Speed** | **Medium-High (7.5/10)** — Custom 3D quad chrome + SDF shaders + `vello`/`glyphon`/`egui` for 2D menus requires initial scaffolding. | **Medium (6.5/10)** — Requires building or integrating a lightweight 3D UI layer (`ImGui` / `RmlUi` / custom SDF quads). | **Highest (9.5/10)** — Built-in 3D nodes, SubViewports, animation tweens, and rich 2D-in-3D GUI widgets out of the box. |
| **6. Cross-Platform Portability (Windows $\rightarrow$ Fedora)** | **Highest (9.5/10)** — `Cargo` builds identically on Windows and Fedora; `winit` + `wgpu` + `glam` are 100% portable without CMake/vcpkg friction. | **Medium-High (7.5/10)** — CMake + vcpkg works across MSVC and GCC/Clang, but Windows/Linux build dependency management requires more care. | **High (8.5/10)** — Engine is cross-platform, while the GDExtension still requires cross-platform C++/Rust build tooling. |
| **7. Multi-Agent Parallel Development Ergonomics** | **Highest (9.5/10)** — Strong Rust workspace crate boundaries (`spatial-core`, `spatial-renderer`, `spatial-platform-win`, `spatial-platform-linux`) and strict compiler checks prevent agent integration breaks. | **High (8/10)** — Modular C++ libraries work well, though header leakage and ABI/memory bugs across agent boundaries require stricter review. | **Medium (6.5/10)** — `.tscn` scene files and engine resource UUIDs frequently cause Git merge conflicts when multiple AI agents edit simultaneously. |

---

## 6. Recommended Technology Stack

### 6.1 Primary Recommendation: Candidate A — Modular Rust Workspace (`wgpu` + `wgpu-hal` Vulkan/DX12 Interop + `winit` + `windows-rs` / `pipewire`)

We recommend **Candidate A (Modular Rust Workspace with `wgpu` + explicit `wgpu-hal` native texture interop)** as the primary architecture, with **Candidate B (C++20 capture helper or C-ABI module)** fully supported via clean FFI traits if any specific Windows driver API (such as an `IddCx` user-mode virtual display controller) is simpler in C++.

#### Why Candidate A Wins for This Project & Workflow
1. **Zero-Copy Texture Sharing Solved via Vulkan Backend on Both OSes:**
   - By selecting the **Vulkan backend of `wgpu` (`wgpu::Backends::VULKAN`)** on both Windows and Fedora (supported natively by all modern NVIDIA, AMD, and Intel GPUs on Windows 10/11 and Linux):
     - **On Windows:** `Windows.Graphics.Capture` produces an `ID3D11Texture2D`. Using `IDXGIResource1::CreateSharedHandle`, we export an NT `HANDLE` (or share a persistent staging texture with `D3D11_RESOURCE_MISC_SHARED_NTHANDLE`) and import it directly into Vulkan via `VK_KHR_external_memory_win32`, wrapping the resulting `VkImage` into a `wgpu::Texture` via `wgpu::hal::api::Vulkan` (`Device::texture_from_raw`). **Zero CPU readback (`memcpy`) occurs.**
     - **On Fedora Linux:** PipeWire (or nested Smithay Wayland) provides a `DMA-BUF` file descriptor (`fd`) and DRM format modifier. We import the `fd` directly into Vulkan via `VK_EXT_external_memory_dma_buf` and wrap the `VkImage` into a `wgpu::Texture` via the exact same `wgpu-hal` mechanism.
2. **Seamless Dual-Boot Windows & Fedora Workflow:**
   - A single `cargo build` / `cargo test` workflow runs identically on your Windows and Fedora KDE setups without battling Visual Studio `.sln` vs. Linux CMake discrepancies.
3. **Ideal for Multi-Agent Parallel Development:**
   - All scene layouts, shader pipelines, and spatial window states live in clean, human-readable Rust structs and TOML/RON configuration files rather than opaque engine `.tscn` files—eliminating Git merge conflicts across subagents and providing instant compile-time verification of interface contracts.

### 6.2 Recommended Stack Breakdown by Layer

| Subsystem Layer | Recommended Technology | Rationale |
|---|---|---|
| **Core Language & Build** | **Rust (2024 Edition)** + Cargo Workspace | Memory safety across async per-window capture threads, zero-cost abstractions, identical build tooling on Windows & Fedora. |
| **Windowing & Raw Input** | **`winit`** | Cross-platform borderless full-screen window management and raw hardware mouse delta events (`DeviceEvent::MouseMotion`). |
| **3D Rendering & Shaders** | **`wgpu` (Vulkan Backend) + `wgpu-hal` + WGSL** | Low-overhead GPU pipeline, full control over Panini projection, mipmap generation, Contrast Adaptive Sharpening (CAS), and SDF glass chrome. |
| **3D Math & Raycasting** | **`glam`** | SIMD-accelerated vectors, quaternions, matrices, and ray-surface intersection mathematics. |
| **2D UI & Overlay Chrome** | **`egui` (Settings/Debug HUD) + Custom SDF 3D Window Chrome + `glyphon` (Crisp 3D Text)** | `egui` provides immediate tuning sliders for camera FOV/Panini parameters; custom Signed Distance Field (SDF) shaders render visionOS-style glass borders, grab bars, and shadows with perfect anti-aliasing at any 3D angle. |
| **Windows OS Integration** | **`windows-rs` (Microsoft Official Crate)** | Direct access to `Windows.Graphics.Capture`, `Direct3D11`, `DXGI`, `Win32::UI::WindowsAndMessaging` (`EnumWindows`, `SetWindowPos`, `SendInput`, `SetCursorPos`), and `UIAutomation`. |
| **Windows Virtual Display** | **[Virtual-Display-Driver (`IddCx`)](https://github.com/VirtualDrivers/Virtual-Display-Driver)** (Companion Driver) + Win32 Virtual Monitor Parking | Provides a genuine secondary virtual monitor (`3840x2160 @ 60/120Hz`) where captured Win32 windows live un-minimized and isolated from the physical monitor. |
| **Fedora Linux Integration** | **`ashpd` (XDG Desktop Portal) + `pipewire-rs` + `libei` (`reis`) / `smithay`** | Standard Wayland ScreenCast portal + DMA-BUF capture on KDE Plasma, with an evolutionary path to an embedded `smithay` Wayland sub-compositor for native 3D Linux app hosting. |
| **Configuration & State** | **`serde` + `toml`** | Human-readable workspace layouts, camera profiles, and performance presets persisted in cross-platform config directories. |

### 6.3 Phase 0 Proof-of-Concept Validation Gate
Before committing the full codebase to Candidate A, **Task 0.1 and Task 0.2** (defined in Section 17 and `TASKS.md`) require running two small, bounded validation benchmarks:
1. **PoC-1 (Zero-Copy WGC $\rightarrow$ `wgpu` Texture Benchmark):** Capture a live 1080p60 Chrome window via WGC and render it onto a rotated 3D quad in `wgpu`, measuring GPU frame time (target $< 1.5\text{ ms}$) and CPU usage (target $< 2\%$). If `wgpu-hal` interop exhibits any driver quirks, compare directly against a thin C++20 D3D11/Vulkan FFI bridge.
2. **PoC-2 (Wide-FOV Projection & Text Readability Benchmark):** Render a 1080p VS Code / Chrome text texture across Rectilinear, Panini, and Cylindrical-Curved-Quad modes at $90^\circ$, $120^\circ$, and $150^\circ$ FOV to empirically select the default projection parameters.

---

## 7. Proposed System Architecture

### 7.1 High-Level Architectural Principles
1. **Strict Separation of Platform Integration from Spatial Core:** The 3D scene graph, camera math, spatial window layout manager, raycasting engine, and rendering pipeline have **zero knowledge of Win32 `HWND`s or Linux Wayland/PipeWire streams**. They operate strictly on abstract `WindowSurfaceId`, `GpuTextureHandle`, and normalized `SpatialInputEvent` traits.
2. **Event-Driven & Reactive Frame Pacing:** Unlike a video game that burns 100% GPU at 300 FPS, a desktop environment must remain silent and cool when the user is reading text. The renderer targets display VSync ($60\text{--}144\text{ Hz}$) during active camera/window motion or live video playback, and dynamically drops background window texture updates when unfocused or stationary.
3. **Two-Tier Input Disambiguation:** Every mouse and keyboard event passes through an **Input Disambiguator** first. Global spatial gestures (`Right-Click + Drag` camera orbit, `Left-Click + Drag` on a window's 3D title bar/resize handle, or `Super/Alt + Shortcut`) are consumed by the **Spatial Window Manager**; interactions landing inside a window's 3D client quad are raycasted into 2D `(u, v)` coordinates and dispatched to the **OS Input Router**.

### 7.2 System Architecture Diagram

```mermaid
flowchart TB
    subgraph Hardware["Physical Hardware & User"]
        Monitor["Standard 2D Monitor\n(Physical Viewport)"]
        MouseKB["Mouse & Keyboard\n(Raw Hardware Input)"]
    end

    subgraph SpatialCore["Platform-Independent Spatial Core (Rust Workspace)"]
        InputSys["6. Input & Gesture Disambiguator\n(Right-Click Drag vs Context Click,\nRaycast Hit-Testing)"]
        CamSys["2. Virtual Camera & Projection System\n(Stationary Orbit, Smooth Spring-Damper,\nRectilinear / Panini / Cylindrical Math)"]
        WinMgr["4. Spatial Window Manager\n(Hemispherical & Free 3D Layouts,\nFocus State, Z-Depth, Tilt, Resize)"]
        SceneSys["3. 3D Scene & Environment Graph\n(Minimalist Void / 360° Skybox,\nGlass Chrome SDF, Contact Shadows)"]
        PerfMgr["9. Performance & LOD Governor\n(Focus-Based FPS Throttling,\nMipmap/Resolution Scaling, Frustum Culling)"]
        UIWidget["7. Spatial UI & Chrome System\n(Floating Dock, Grab Bars, HUD,\nSettings & Quick Launcher)"]
        RenderEng["1. 3D Rendering Engine (wgpu + Custom Shaders)\n(Zero-Copy External Texture Sampler,\nMipmap + CAS Text Filter, Panini Pass)"]
        ConfigSys["10. Configuration & Persistence\n(TOML Layouts, Camera Profiles, App Rules)"]
    end

    subgraph HAL["8. OS Integration Layer (Platform Trait Abstraction)"]
        TraitCap["WindowCaptureProvider Trait\n(Zero-Copy GPU Texture Stream)"]
        TraitWin["OsWindowController Trait\n(Enumerate, Resize, Focus, Pop-Out)"]
        TraitInp["OsInputRouter Trait\n(3D UV -> 2D Screen Cursor Remap / SendInput)"]
    end

    subgraph WinBackend["Windows 10/11 Backend (Primary)"]
        WinWGC["Windows Graphics Capture (WGC)\n+ DXGI Shared NT Handle"]
        WinVDD["Virtual Display Driver (IddCx)\n/ Off-Screen Coordinate Parking"]
        Win32API["Win32 Window & Input APIs\n(EnumWindows, SetWindowPos,\nSetCursorPos / MouseHook / SendInput)"]
    end

    subgraph LinuxBackend["Fedora KDE Linux Backend (Portability Target)"]
        LinPW["PipeWire + XDG ScreenCast Portal\n+ DMA-BUF Zero-Copy Import"]
        LinComp["KWin Scripting / Nested Wayland\n(Smithay Virtual Output)"]
        LinInp["libei (Emulated Input) /\nWayland Pointer Warp"]
    end

    MouseKB --> InputSys
    InputSys -->|"Camera Orbit / Zoom"| CamSys
    InputSys -->|"3D Window Grab / Resize / Focus"| WinMgr
    InputSys -->|"Client-Area Raycast (u,v) + Click/Key"| TraitInp

    CamSys --> RenderEng
    WinMgr --> SceneSys
    WinMgr --> PerfMgr
    WinMgr --> TraitWin
    UIWidget --> SceneSys
    SceneSys --> RenderEng
    PerfMgr -->|"Throttle Capture FPS / Scale"| TraitCap
    PerfMgr --> RenderEng
    ConfigSys <--> WinMgr
    ConfigSys <--> CamSys

    TraitCap -->|"Zero-Copy VkImage / D3DTexture"| RenderEng
    RenderEng -->|"Final Composited Frame"| Monitor

    TraitCap --- WinWGC
    TraitWin --- WinVDD
    TraitWin --- Win32API
    TraitInp --- Win32API

    TraitCap -.-> LinPW
    TraitWin -.-> LinComp
    TraitInp -.-> LinInp
```

---

## 8. Detailed Subsystem Breakdown

Below is the architectural specification for all 10 core subsystems (detailed interface signatures and data flows are documented in [PROJECT_ARCHITECTURE.md](./PROJECT_ARCHITECTURE.md)).

### 8.1 Rendering Engine (`spatial-renderer`)
- **Purpose:** Renders the 3D environment, floating application window surfaces, translucent glass chrome, and wide-FOV projection passes at rock-solid frame times ($< 4\text{ ms}$ GPU budget at 1440p/4K).
- **Internal Processes:**
  1. **External Texture Import & Mipmap Generator:** Imports external OS window textures (`DXGI` / `DMA-BUF`) and runs a fast compute/blit downsample pass to populate a mipmap chain for windows whose content changed that frame.
  2. **Environment & Chrome Pass:** Renders the minimalist dark floor grid or equirectangular 360° background, followed by SDF rounded-rectangle frosted-glass window frames, drop shadows, and selection highlights.
  3. **Application Surface Pass:** Renders flat or gently curved cylindrical window meshes using **16x Anisotropic Filtering + Contrast Adaptive Sharpening (CAS)** so small UI text remains crisp at oblique viewing angles.
  4. **Configurable Projection Pipeline:** Supports direct vertex/geometry projection or high-resolution off-screen rendering ($1.25\times$ internal resolution) followed by a single-pass **Panini / Cylindrical-Stereographic Post-Process Shader**.
- **Platform Independence:** 95% platform-independent (`wgpu` + WGSL); only the raw texture import module (~250 LOC per OS) touches platform handles.

### 8.2 Virtual Camera and Navigation (`spatial-camera`)
- **Purpose:** Models the stationary seated user's viewpoint at the origin $\mathbf{P}_{\text{cam}} = (0, 0, 0)$ and governs yaw/pitch orientation, zoom, projection mode, and return-to-center behavior.
- **Internal Processes:**
  - **Critically Damped Spring-Damper Smoothing:** Processes raw mouse deltas into smooth angular velocities with configurable sensitivity, inertia, and instantaneous stop on click.
  - **Configurable Auto-Return State Machine:** Supports three modes:
    1. *Persistent Free Look (Default):* Camera stays wherever rotated.
    2. *Elastic Tether:* Gently pulls back toward the active focused window or forward origin $(0^\circ, 0^\circ)$.
    3. *Timeout Return:* Smoothly slews back to the home orientation after $N$ seconds of mouse inactivity.
  - **Bidirectional Ray-Projection Mapping:** Provides exact forward projection ($\text{3D World} \rightarrow \text{2D Screen Pixel}$) and analytical inverse projection ($\text{2D Screen Pixel} \rightarrow \text{3D World Ray}$) for every supported projection mode (Rectilinear, Panini, Cylindrical) so mouse picking is pixel-accurate even at $150^\circ$ FOV.

### 8.3 3D Scene Management (`spatial-scene`)
- **Purpose:** Maintains the spatial transform hierarchy, geometry meshes (flat quads vs. curved cylindrical patches), lighting/shadow state, and spatial cursor representation.
- **Inputs/Outputs:** Receives abstract window poses from `spatial-wm` and outputs sorted draw lists (opaque front-to-back, translucent glass back-to-front) to `spatial-renderer`.

### 8.4 Spatial Window Manager (`spatial-wm`)
- **Purpose:** The brain of the spatial desktop. Manages window placement, layout modes (Cockpit Semicircle vs. Free 3D Space), depth layering, focus transitions, snapping, and sizing presets.
- **Internal Processes:**
  - Spherical/Cylindrical coordinate positioning $(\theta_{\text{yaw}}, \phi_{\text{pitch}}, r_{\text{depth}})$ with automatic facing constraints (billboarding toward the user with configurable $\pm 15^\circ$ user tilt offset).
  - Collision avoidance and magnetic edge snapping along the cylindrical manifold.
  - Focus state transitions: elevates the newly focused window to primary depth ($r = 1.2\text{ m}$), full brightness ($1.0$), and native capture refresh rate ($60/120\text{ Hz}$), while receding unfocused windows ($r + 0.15\text{ m}$, brightness $0.75$, capture throttled to $5\text{--}15\text{ Hz}$).

### 8.5 Application Capture and Integration (`spatial-capture`)
- **Purpose:** Manages the lifecycle of per-window capture streams, frame arrival notifications, damage tracking (dirty rectangles), and GPU texture handles.
- **Inputs/Outputs:** Takes an `OsWindowId` and target `CaptureConfig { resolution, max_fps, cursor_embedded: false }` and emits updated `ExternalTextureFrame` handles to the renderer only when a window actually redraws.

### 8.6 Input and Interaction System (`spatial-input`)
- **Purpose:** Disambiguates global spatial controls from application-internal mouse/keyboard interaction and computes exact 2D client coordinates from 3D ray intersections.
- **Internal Processes:**
  - **Right-Click Disambiguation State Machine:** Distinguishes a quick stationary `Right-Click` ($< 200\text{ ms}$, movement $< 4\text{ px}$ $\rightarrow$ forwarded to the target application to open its native context menu) from a `Right-Click + Drag` ($\ge 4\text{ px}$ movement $\rightarrow$ locks cursor and rotates the 3D camera).
  - **Ray-Quad / Ray-Cylinder Intersection:** Intersects the unprojected mouse ray with the window surface mesh, yielding normalized texture coordinates $(u, v) \in [0, 1]^2$, which are scaled by the OS window's pixel dimensions $(W_{\text{px}}, H_{\text{px}})$ to produce exact OS window client coordinates $(x_{\text{app}}, y_{\text{app}})$.

### 8.7 UI Component System (`spatial-ui`)
- **Purpose:** Renders native spatial chrome around each captured application panel and provides workspace-level UI (bottom floating bar, window resize handles, pop-out toggle button, camera FOV HUD).
- **Visual Design:** Inspired by visionOS—each floating window has a clean translucent bottom grab bar (for moving in 3D), subtle glowing corner resize handles that appear on hover, and a top-right control pill (Close, Minimize to Dock, Pop-Out to Native 2D, Depth Lock).

### 8.8 Operating-System Integration Layer (`spatial-platform`)
- **Purpose:** Encapsulates all OS-specific APIs behind three strict Rust traits (`WindowCaptureProvider`, `OsWindowController`, `OsInputRouter`), with separate implementations in `spatial-platform-windows` and `spatial-platform-linux`.

### 8.9 Performance Management (`spatial-perf`)
- **Purpose:** Monitors frame pacing, VRAM allocation, and active window count, dynamically adjusting background capture rates, mipmap LOD biases, and texture pool recycling.

### 8.10 Configuration and Persistence (`spatial-config`)
- **Purpose:** Loads and saves user preferences, camera projection presets, saved window arrangements, and per-application compatibility rules (e.g., `force_native_2d_fallback = ["taskmgr.exe"]`).

---

## 9. Windows and Fedora Linux Integration Strategies

This section addresses one of the hardest engineering problems in desktop spatial computing: **how to host live OS applications in 3D with full mouse, keyboard, popup, and context-menu fidelity across Windows and Fedora Linux.** A comprehensive technical reference is also available in [os_integration_windows_linux.md](./docs/research/os_integration_windows_linux.md).

### 9.1 The Core OS Window Hosting Problem
To display a real application (like Chrome or VS Code) as an interactive 3D surface, three conditions must hold simultaneously:
1. **The OS must keep rendering the window's frames** (meaning the window cannot be minimized via `SW_MINIMIZE`, which stops `WM_PAINT` and DWM composition).
2. **The real 2D window must not visually cover our 3D spatial desktop window** on the user's primary physical monitor.
3. **Mouse hover, clicks, scrolling, drag-selection, and right-click context menus must work reliably**, even in applications (like Chromium/Electron) that query the global hardware cursor position (`GetCursorPos()`) rather than trusting synthetic background `PostMessage` coordinates.

### 9.2 Windows 10/11 Integration Strategy

#### A. Comparative Evaluation of Windows Integration Modes

| Approach | How Windows Are Hosted | Input Mechanism | Pros | Cons / Limitations | Verdict |
|---|---|---|---|---|---|
| **1. Virtual Display Hosting (`IddCx` VDD) + Cursor Warp Routing** | Captured apps live un-minimized on an off-screen Virtual Monitor created by an `IddCx` Virtual Display Driver. Our 3D engine runs full-screen on the primary physical monitor. | Raycast 3D panel $\rightarrow$ map to $(X_{\text{virt}}, Y_{\text{virt}})$ on virtual display $\rightarrow$ warp hardware cursor & synthesize click/scroll via `SendInput`. | Apps render at full FPS; never obscure primary monitor; 100% native hover, drag, popups, and Chromium compatibility; child popups appear on the virtual display and are automatically captured. | Requires installing a signed user-mode `IddCx` virtual display driver (e.g., open-source *Virtual-Display-Driver*). | **Primary Recommended Architecture (Tier 1)** |
| **2. Off-Viewport / Z-Order Cloaked Parking + Cursor Hook (`Magpie` Style)** | Captured apps stay on the primary monitor's desktop coordinate space, positioned behind the 3D host window (or parked at off-edge coordinates like $X = 3800$ with a minimal 1px visible anchor so DWM keeps compositing). | Low-level mouse hook (`WH_MOUSE_LL`) + temporary z-order/hit-test passthrough or coordinate remap during interaction. | Works out-of-the-box on a stock Windows machine with **zero driver installation**. | Windows positioned completely off-screen on a single-monitor setup can sometimes be throttled by DWM or have menus clamped to screen edges by apps. | **Built-in Zero-Driver Fallback (Tier 2)** |
| **3. Pure Synthetic Message Injection (`PostMessage` / `SendMessage`)** | Windows parked anywhere un-minimized. | Send `WM_MOUSEMOVE`, `WM_LBUTTONDOWN`, `WM_MOUSEWHEEL`, `WM_KEYDOWN` directly to target `HWND`. | Does not move the hardware OS cursor at all. | Fails on Chromium/Electron (Chrome, VS Code, Discord, Spotify) for drag-selection, hover tooltips, and out-of-window popup menus because those apps check global `GetCursorPos()`. | **Supplementary Fallback Only (Tier 3)** |
| **4. Native 2D Pop-Out Fallback** | Incompatible or elevated (`Administrator` / UAC / DRM) window is brought above the 3D host window as a standard 2D OS window. | 100% untouched native Windows input. | Guaranteed 100% compatibility with every application, installer, or anti-cheat game. | Window is flat 2D while popped out. | **Mandatory Escape Hatch (Tier 4)** |

#### B. How the Windows Capture Pipeline Works (`Windows.Graphics.Capture` + Zero-Copy GPU)
1. **Enumeration:** `EnumWindows` filters for visible, top-level application windows (excluding cloaked UWP background shells via `DwmGetWindowAttribute(DWMWA_CLOAKED)`, tool windows, and our own 3D engine HWND).
2. **Capture Session Creation:** Using `IGraphicsCaptureItemInterop::CreateForWindow(hwnd)`, we create a `GraphicsCaptureItem` and a `Direct3D11CaptureFramePool::CreateFreeThreaded` bound to our shared D3D11 device.
   - On Windows 11 (22H2+) and Windows 10 (2104+), we set `GraphicsCaptureSession.IsBorderRequired(false)` and `IsCursorCaptureEnabled(false)` so the yellow capture border is suppressed and we render our own high-precision 3D spatial cursor on the panel.
3. **Popup & Context Menu Capture:**
   - When an application opens a right-click context menu, dropdown, or modal dialog, Win32 creates a separate top-level popup `HWND` (with `WS_POPUP` or owned by the parent process/thread ID).
   - **Two Complementary Solutions:**
     1. **WinEvent Hook (`SetWinEventHook(EVENT_OBJECT_SHOW)`):** Our `OsWindowController` listens for newly shown popup `HWND`s belonging to a captured process/thread (`GetWindowThreadProcessId`) and immediately composites them as a child layer offset at $(x_{\text{popup}} - x_{\text{parent}}, y_{\text{popup}} - y_{\text{parent}})$ directly in front of the parent 3D panel ($\Delta z = +2\text{ mm}$).
     2. **Virtual Display Atlas Capture (Optional Fast Path):** When running with the Virtual Display Driver (`IddCx`), capturing the virtual display output directly (or tiling apps into dedicated regions of a 4K/8K virtual monitor) automatically captures every tooltip, context menu, and dropdown menu with zero extra WGC sessions!

#### C. How Controlled Cursor Remapping Works Without Confusing the User
```mermaid
sequenceDiagram
    participant User as User Mouse
    participant Engine as Spatial 3D Engine (Primary Monitor)
    participant Router as OS Input Router (Win32)
    participant App as Chrome / VS Code (Virtual Display)

    User->>Engine: Moves mouse over 3D Window Panel
    Engine->>Engine: Raycast hits Panel #2 at UV (0.42, 0.18)
    Engine->>Engine: Render crisp 3D Spatial Cursor on Panel #2
    Note over Engine,Router: User clicks or hovers inside active 3D Panel
    Engine->>Router: Map UV (0.42, 0.18) -> Virtual Monitor Coord (2766, 194)
    Router->>App: SetCursorPos(2766, 194) + SendInput(MouseEvent)
    App->>App: Processes native hover, click, scroll, or drag
    App-->>Engine: WGC FrameArrived (Zero-Copy Texture Update)
    Note over User,Engine: User presses Right-Click + Drag (>4px)
    Engine->>Router: Enter Camera Orbit Mode (Release App Capture)
    Engine->>Engine: Rotate 3D Virtual Camera smoothly
```

- **Handling UIPI (User Interface Privilege Isolation):** In Windows, a standard-privilege process cannot call `SendInput` or `SetCursorPos` while an elevated (`Run as Administrator`) window has foreground focus. If our `OsWindowController` detects via `OpenProcessToken` / `GetTokenInformation(TokenElevation)` that a target window is elevated (and our 3D desktop is running as standard user), it automatically offers the **Native 2D Pop-Out Fallback** (or prompts to restart the Spatial Desktop with UIAccess/Elevated privileges).

### 9.3 Fedora KDE Linux Integration Strategy

Because you dual-boot **Windows** and **Fedora KDE Linux**, the architecture ensures Fedora is a clean second-phase target rather than an afterthought.

#### A. Why Linux (Wayland vs. X11) Differs Fundamentally from Windows
On Fedora KDE Plasma 6+, the default session is **Wayland** (powered by the **KWin** compositor). Unlike Win32 or legacy X11—where any application can call `EnumWindows`, move other windows, and warp the global cursor—Wayland enforces strict client isolation.

Therefore, on Fedora KDE, there are **two distinct architectural tiers**:

| Linux Integration Tier | Mechanism | How Capture & Input Work | Pros & Cons |
|---|---|---|---|
| **Tier 1: Nested Wayland Compositor Mode (`Smithay` / `XWayland` Embedded) — Recommended for Linux** | Our Spatial Desktop acts as a Wayland server (`WAYLAND_DISPLAY=spatial-0` + rootless `XWayland`) running inside a full-screen window on Fedora KDE. Apps launched inside the Spatial Desktop connect directly to our engine! | **Capture:** Zero-copy! Client apps render into Wayland surfaces (`wl_surface` / `linux-dmabuf-v1`) which our engine imports directly as Vulkan `VkImage`s via `DMA-BUF`.<br>**Input:** 100% native! Our engine sends standard `wl_pointer` and `wl_keyboard` events directly to the target window surface—no cursor warping hacks needed! | **Pros:** Zero portal permission popups; zero cursor-warping quirks; sub-millisecond zero-copy `DMA-BUF`; works identically to *SimulaVR* and *gamescope*.<br>**Cons:** Only manages applications launched inside (or attached to) the spatial session. |
| **Tier 2: Host Desktop Mirror Mode (`PipeWire` + `XDG ScreenCast Portal` + `libei` / KWin Script)** | Captures windows already running on the host KDE Plasma session via `xdg-desktop-portal-kde` and PipeWire `SPA_DATA_DmaBuf`. | **Capture:** PipeWire delivers `DMA-BUF` file descriptors imported into Vulkan.<br>**Input:** Uses `libei` (Emulated Input via `org.freedesktop.portal.RemoteDesktop`) and a companion KWin JS script for window geometry queries. | **Pros:** Can pull pre-existing host KDE windows into 3D.<br>**Cons:** Wayland portals prompt the user with a permission picker dialog to select windows/authorize remote input. |

### 9.4 Shared vs. Platform-Specific Boundary Matrix

| Component / Capability | Shared Platform-Independent Core (`85%` of Codebase) | Windows 10/11 Backend (`spatial-platform-windows`) | Fedora KDE Linux Backend (`spatial-platform-linux`) |
|---|---|---|---|
| **3D Scene, Camera, Panini Projection, Raycasting** | 100% Shared (`spatial-camera`, `spatial-scene`, `spatial-renderer`) | — | — |
| **Spatial Window Manager, Layouts, Focus & LOD Logic** | 100% Shared (`spatial-wm`, `spatial-perf`, `spatial-ui`) | — | — |
| **GPU Texture Import Into `wgpu` (Vulkan Backend)** | Shared `ExternalTexture` wrapper & Mipmap/CAS pipeline | `DXGI Shared NT Handle` $\rightarrow$ `VK_KHR_external_memory_win32` | `DMA-BUF fd` $\rightarrow$ `VK_EXT_external_memory_dma_buf` |
| **Window Capture Source** | Shared `WindowCaptureProvider` trait | `Windows.Graphics.Capture` (`Direct3D11CaptureFramePool`) | Tier 1: `Smithay` Wayland `wl_surface` DMA-BUF<br>Tier 2: `PipeWire` + `xdg-desktop-portal` |
| **Window Hosting & Lifecycle** | Shared `OsWindowController` trait | `IddCx` Virtual Display / Win32 `SetWindowPos` & `SetWinEventHook` | Tier 1: Embedded Wayland / XWayland server<br>Tier 2: KWin DBus Scripting API |
| **Mouse & Keyboard Forwarding** | Shared 3D Raycast $\rightarrow$ 2D $(u, v)$ & Gesture Disambiguator | Coordinate-mapped `SetCursorPos` + `SendInput` (with `PostMessage` / 2D Pop-Out fallback) | Tier 1: Direct `wl_pointer` / `wl_keyboard` events<br>Tier 2: `libei` / `RemoteDesktop` portal |

---

## 10. Spatial Window Management Design

### 10.1 Coordinate Systems and Spatial Ergonomics
All spatial window positions are stored in **Ego-Centric Spherical/Cylindrical Coordinates** relative to the stationary camera origin $\mathbf{O} = (0, 0, 0)$:
- **Azimuth Angle ($\theta$):** Horizontal angle in degrees around the user ($\theta = 0^\circ$ is dead center forward; recommended active workspace span is $\theta \in [-80^\circ, +80^\circ]$, giving the $160^\circ$ workspace).
- **Elevation Angle ($\phi$):** Vertical pitch angle in degrees ($\phi = 0^\circ$ is eye level; ergonomic comfort zone is $\phi \in [-25^\circ, +20^\circ]$).
- **Radial Viewing Distance ($r$):** Distance in virtual meters from the camera origin:
  - **Primary Active Layer:** $r_{\text{active}} = 1.20\text{ m}$ (default focused window radius).
  - **Secondary Cockpit Layer:** $r_{\text{cockpit}} = 1.35\text{ m}$ (adjacent active reference windows).
  - **Background Parked Layer:** $r_{\text{parked}} = 1.65\text{ m} \text{ to } 2.20\text{ m}$ (dimmed unfocused windows).

### 10.2 Layout Modes: Semicircular Cockpit vs. Free 3D Placement
Rather than committing prematurely to a single rigid arrangement, `spatial-wm` supports two switchable layout modes (and hybrid snapping between them):

```mermaid
flowchart LR
    subgraph ModeA["Mode A: Semicircular Cockpit Manifold (Structured)"]
        direction TB
        A1["Windows snap onto a constant-radius\ncylindrical arc (r = 1.25m, span = 160°)"]
        A2["Automatic tangential auto-yaw:\nEach window faces the user's eye"]
        A3["Optional curved cylindrical mesh\nfor ultrawide windows (>35° arc)"]
    end

    subgraph ModeB["Mode B: Free 3D Spatial Placement (Unconstrained)"]
        direction TB
        B1["Windows translate freely in (theta, phi, r)\nvia Left-Click + Drag + Scroll Wheel Depth"]
        B2["Configurable Yaw/Pitch Tilt:\nAuto-Billboard vs Manual +-25° Tilt"]
        B3["Dynamic Angular Scale Compensation:\nOptional visionOS-style constant readability scaling"]
    end

    ModeA <-->|"Toggle or Magnetic Snap"| ModeB
```

| Feature / Trade-off | Semicircular Cockpit Arrangement | Free 3D Spatial Arrangement | Architectural Recommendation |
|---|---|---|---|
| **Text Readability** | **Highest:** Every window is automatically perpendicular to the user's line of sight at constant radius $r$. | **Variable:** If a user tilts a window sharply ($>30^\circ$) or pushes it far back without scale compensation, text foreshortening occurs. | Default to **Semicircular Cockpit Snapping** with **Free Depth ($r \in [0.8\text{m}, 2.5\text{m}]$) and Limited Manual Tilt ($\pm 20^\circ$)** so windows never get lost or turned edge-on. |
| **Window Collision & Overlap** | Can auto-reflow adjacent panels along the arc like a 3D tiling/carousel manager, or allow slight depth stagger ($\Delta r = 0.08\text{ m}$). | Windows can overlap at different depths; requires clear drop shadows and focus elevation upon click. | Support **Magnetic Arc Snapping + Depth Stagger on Overlap**. |
| **Flat Quad vs. Curved Mesh** | Standard windows ($<25^\circ$ angular width) use a flat quad; wide windows ($>25^\circ$) can curve along the cylinder of radius $r$. | Uses flat 3D rectangular quads with rounded SDF corners. | Procedural tessellated grid ($16 \times 1$ segments) per window where curvature $\kappa \in [0, 1]$ is a continuous parameter! |

### 10.3 Window Manipulation & Sizing Mechanics
1. **Moving a Window:** `Left-Click + Drag` on the bottom glass grab bar (or top title bar) moves the window along the spherical/cylindrical manifold at constant radius $r$. Holding `Shift` (or scrolling the `Mouse Wheel` while dragging) pushes/pulls the window along the radial depth axis $r$.
2. **Resizing a Window:** Dragging any of the 4 corner glass handles resizes the 3D panel.
   - **Two Resize Behaviors:**
     - *Visual Scale Resize (`Alt + Corner Drag`):* Scales the 3D quad size in virtual meters without changing the underlying OS application's pixel resolution.
     - *Native Resolution Resize (`Corner Drag` on release):* Smoothly previews the new aspect ratio during drag and calls `SetWindowPos(hwnd, width_px, height_px)` upon mouse release so the OS application reflows its responsive UI natively (with predefined size presets: `Compact 1280x800`, `Standard 1920x1080`, `Tall Code 1440x1600`, `Ultrawide 2560x1080`).
3. **Focus & Selection Highlighting:**
   - Clicking anywhere inside an unfocused window immediately transfers focus to it (and Option-configurable: either activates the window on click *and* forwards the click, or consumes the first click purely to bring the window into focus).
   - The focused window exhibits a subtle translucent rim glow, full $100\%$ luminance, and an animated $120\text{ ms}$ spring step forward by $\Delta r = -0.05\text{ m}$ if overlapping another panel.

---

## 11. Camera and Navigation Design

A rigorous mathematical analysis of wide-FOV projection, raycasting inversion, and text readability is also maintained in [wide_fov_projections.md](./docs/research/wide_fov_projections.md).

### 11.1 Workspace Angular Span vs. Simultaneous Displayed FOV
A critical insight from our design review is distinguishing two separate angles:
1. **Total Workspace Angular Span ($\Theta_{\text{workspace}} \approx 160^\circ\text{--}180^\circ$):** The total horizontal arc around the user across which floating windows are positioned.
2. **Simultaneous Monitor Field of View ($\Theta_{\text{display}} \in [80^\circ, 140^\circ]$, configurable up to $160^\circ$):** The horizontal angular cone visible on the physical monitor at any single instant.

Why this distinction matters for **text readability**:
- On a standard $27\text{''}$ 1440p monitor ($2560\text{ px}$ wide), displaying $90^\circ$ horizontally gives $\sim 28.4\text{ pixels per degree (PPD)}$—sufficient for crisp 11pt–12pt code font in VS Code.
- Forcing $160^\circ$ onto that same $2560\text{ px}$ width simultaneously drops angular resolution to $16\text{ PPD}$ on average (and even lower at the center under Panini compression), forcing fonts to be scaled up by $1.6\times$ to remain readable.
- **Solution:** Allow the user to configure $\Theta_{\text{display}}$ continuously (defaulting to a comfortable **Focused Work Mode at $90^\circ\text{--}105^\circ$** where central text is razor-sharp and peripheral windows peek in on the left/right edges, with instant mouse-wheel zoom out to **Overview Mode at $130^\circ\text{--}160^\circ$** using Panini projection).

### 11.2 Mathematical Comparison of Wide-FOV Projections

#### 1. Standard Rectilinear Perspective (Optimal for $\Theta_{\text{display}} \le 100^\circ$)
Standard pinhole perspective maps a 3D direction vector $(x, y, z)$ (looking along $-z$) to normalized screen coordinates:
$$x_{\text{screen}} = \frac{x}{-z \cdot \tan(\Theta_{\text{display}}/2)}, \qquad y_{\text{screen}} = \frac{y}{-z \cdot \tan(\Phi_{\text{display}}/2)}$$
- **Pros:** All straight 3D lines project to straight 2D lines; zero post-process blur; trivial hardware rasterization.
- **Cons:** At horizontal angle $\theta = \arctan(x / -z)$, horizontal stretching scales as $\sec^2(\theta)$ and vertical stretching as $\sec(\theta)$. At $\theta = 70^\circ$ ($140^\circ$ FOV), peripheral windows are stretched horizontally by $8.5\times$!

#### 2. General Panini (Cylindrical-Stereographic) Projection (Optimal for $105^\circ \le \Theta_{\text{display}} \le 150^\circ$)
Formulated by Sharpless, Postle, and German (2010), the Panini projection maps a ray with horizontal azimuth $\theta = \arctan(x / -z)$ and vertical elevation tangent $\tan\phi = y / \sqrt{x^2 + z^2}$ via projection distance parameter $d \in [0, 1]$ ($d = 0$ is pure rectilinear; $d = 1$ is stereographic cylindrical Panini):
$$S(\theta, d) = \frac{d + 1}{d + \cos\theta}$$
$$x_{\text{panini}} = S(\theta, d) \cdot \sin\theta, \qquad y_{\text{panini}} = S(\theta, d) \cdot \tan\phi$$
- **Key Properties:**
  - **Vertical lines remain 100% straight and vertical** (because $x_{\text{panini}}$ depends only on $\theta$, not $\phi$). Rectangular window edges on the left and right never bend into barrel-distorted arcs!
  - **Central foveal region ($\theta \approx 0^\circ$) is nearly undistorted**, while peripheral windows at $\theta = \pm 65^\circ$ remain compact and naturally proportioned.
  - **Continuous Parameter $d \in [0, 1]$:** We can smoothly animate $d$ from $d = 0.0$ (at $\text{FOV} \le 95^\circ$) to $d = 0.7\text{--}1.0$ (as the user zooms out to $\text{FOV} = 140^\circ\text{--}160^\circ$).

#### 3. Exact Analytical Inverse Panini for 3D Mouse Raycasting
For the user to click a button inside Chrome or VS Code when Panini projection is active ($d > 0$), we **must not** cast a rectilinear ray—we must invert $(x_{\text{panini}}, y_{\text{panini}})$ back into the exact 3D unit ray $\hat{\mathbf{r}} = (\sin\theta\cos\phi, \sin\phi, -\cos\theta)$.
Given normalized Panini plane coordinates $(u_p, v_p)$:
$$k = \frac{u_p}{d + 1}, \qquad \cos\theta = \frac{-k^2 d + \sqrt{1 - k^2(d^2 - 1)}}{1 + k^2}$$
$$\sin\theta = k \cdot (d + \cos\theta), \qquad \tan\phi = \frac{v_p}{S(\theta, d)}$$
This closed-form analytical inversion runs in $< 10\text{ nanoseconds}$ on the CPU, ensuring **sub-pixel accurate mouse picking and cursor mapping** across the entire $160^\circ$ FOV!

### 11.3 Mouse-Driven Camera Controls & Gesture Disambiguation

| User Input | Context / Condition | Action Executed |
|---|---|---|
| **Right-Click (Press & Release $< 200\text{ ms}$, $\Delta\text{pos} < 4\text{ px}$)** | Cursor is over an application window | Forward native **Right-Click** to the OS application at raycasted $(x_{\text{app}}, y_{\text{app}})$ to open its context menu. |
| **Right-Click + Drag ($\Delta\text{pos} \ge 4\text{ px}$ or held $> 200\text{ ms}$)** | Anywhere in the environment | Lock cursor & smoothly **Orbit Virtual Camera** (Yaw & Pitch) with critically damped inertia. |
| **Left-Click** | Over an unfocused 3D window | Bring window to **Focus** (elevate brightness/depth/FPS) and route click to application. |
| **Left-Click + Drag** | Over a window's client area | Forward continuous mouse drag to the OS application (text selection, slider drag, scrollbar, in-app canvas). |
| **Left-Click + Drag** | Over a window's 3D Glass Grab Bar | Move window smoothly across the 3D workspace manifold $(\Delta\theta, \Delta\phi)$. |
| **Left-Click + Drag + Mouse Wheel** | While dragging a window's Grab Bar | Push or pull the window's **Radial Depth ($r$)** closer or farther away. |
| **Mouse Wheel** | Over a window's client area | Forward native vertical/horizontal scroll wheel events to the OS application. |
| **`Ctrl/Alt` + Mouse Wheel** | Anywhere | Smoothly adjust **Camera FOV / Overview Zoom** ($\Theta_{\text{display}}$ between $80^\circ$ and $160^\circ$, auto-blending Panini $d$). |
| **`Alt + Space` (or `Home` shortcut)** | Anywhere | Smoothly reset camera orientation to forward center $(\text{yaw}=0^\circ, \text{pitch}=0^\circ)$. |
| **`Alt + 1..9`** | Anywhere | Smoothly slew camera directly to face Window $1..9$ or saved viewing preset. |

---

## 12. Performance and Optimisation Strategy

A desktop environment must coexist peacefully with heavy developer tools (compilers, browsers with 50 tabs, IDEs). It cannot consume $40\%$ of the GPU continuously like a 3D game.

### 12.1 Strict Distinction: Rendering Cost vs. Application Resource Cost

| Optimization Technique | What It Reduces | Safe for All Apps? | Implementation Mechanism |
|---|---|---|---|
| **1. Frustum Culling of Off-Screen Panels** | **3D Rendering Cost Only** (Vertex/Fragment shaders & Mipmap generation) | **100% Safe** | If a 3D panel's bounding box lies completely outside the current camera frustum (e.g., behind the user's current view angle), skip its 3D draw call and mipmap pass completely. |
| **2. Background Capture Frame-Rate Throttling** | **Capture & GPU Transfer Cost** (WGC / PipeWire callback rate & mipmap blit) | **100% Safe** (The OS application continues running normally; we simply sample its texture at $10\text{ Hz}$ instead of $120\text{ Hz}$) | Focused window captures at display refresh rate ($60\text{--}120\text{ Hz}$). Peripheral visible windows throttle `FrameArrived` ingestion to $15\text{--}30\text{ Hz}$. Off-frustum windows pause texture ingestion ($0\text{--}2\text{ Hz}$ heartbeat) until rotated back into view. |
| **3. Damage-Driven (Dirty Frame) Rendering** | **Both Capture & 3D Rendering Cost** | **100% Safe** | When the camera is stationary, the mouse is idle, and no visible WGC/PipeWire window has emitted a `FrameArrived` event, the 3D engine skips rendering redundant frames (or drops to OS desktop compositor static presentation), dropping GPU utilization to **$< 1\text{--}2\%$ at idle**. |
| **4. Adaptive Mipmap & Shader LOD for Unfocused Windows** | **GPU Memory Bandwidth & Fragment Shader Cost** | **100% Safe** | Only the focused window and windows within $\pm 25^\circ$ of the camera center run the 16x Anisotropic + Contrast Adaptive Sharpening (CAS) pass; peripheral dimmed windows sample lower mip levels with standard trilinear filtering. |
| **5. Texture Caching & Dynamic Pool Sizing** | **VRAM Consumption** | **100% Safe** | Windows pushed to the "Minimized Dock" or off-frustum for $> 30\text{ s}$ retain a single half-resolution cached thumbnail texture ($\sim 2\text{ MB}$ VRAM) and release their multi-buffered high-res capture pool ($\sim 24\text{ MB}$ VRAM per 1080p window), re-initializing the live WGC stream in $< 15\text{ ms}$ when looked at. |
| **6. OS Application Process Throttling / Suspension** | **Actual Application CPU/GPU Cost** | **Use with Extreme Caution (Opt-In Only)** | Calling Windows EcoQoS (`SetProcessInformation(ProcessPowerThrottling)`) is safe for background non-media apps (telling Windows scheduler to run background apps on E-cores/lower clock), whereas full process suspension (`NtSuspendProcess` or minimizing HWND) breaks audio calls, downloads, WebSockets, and builds. **Rule:** Never suspend or minimize live apps by default; only offer optional EcoQoS hints for backgrounded non-audio apps. |

### 12.2 VRAM & Frame Time Budget (Target: 8 Hosted 1080p Windows on Consumer GPU)
- **Per-Window VRAM (Active 1080p RGBA8 + Mip Chain):** $1920 \times 1080 \times 4\text{ bytes} \times 1.33\text{ (mips)} \approx 11\text{ MB}$.
- **8 Active Windows Total Texture VRAM:** $\sim 88\text{ MB}$ (easily fits even on integrated Intel Iris Xe / AMD Radeon iGPUs).
- **Target Frame Budget at 1440p @ 120Hz ($8.33\text{ ms}$ total window):**
  - WGC/PipeWire Zero-Copy Texture Acquisition & Mipmap Downsample (changed windows only): $< 0.6\text{ ms}$
  - 3D Scene + SDF Glass Chrome + 8 Window Panels (16x Aniso + CAS): $< 1.4\text{ ms}$
  - Panini Post-Process Pass (when $\text{FOV} > 100^\circ$): $< 0.5\text{ ms}$
  - **Total Active GPU Frame Time:** $\sim 2.5\text{ ms}$ (leaving $> 70\%$ GPU headroom for user applications).

---

## 13. Gemini Multi-Agent Delegation Architecture

### 13.1 Verified Gemini & Antigravity Multi-Agent Capabilities
Based on the current official Antigravity / Gemini environment specification:
1. **Subagent Delegation (`invoke_subagent` & `define_subagent`):**
   - The lead agent can define specialized subagents (`define_subagent`) with custom system prompts, scoped write permissions (`EnableWriteTools`), and dedicated roles, and invoke them asynchronously (`invoke_subagent`).
   - **Workspace Isolation Modes:** Each subagent supports three workspace modes:
     - `inherit`: Shares the same working directory (suitable ONLY for read-only researchers or non-overlapping directory ownership).
     - `share`: Creates a separate working copy sharing the underlying Git repository (like a `git worktree`), allowing parallel authors to edit and run `cargo check` simultaneously without colliding!
     - `branch`: Creates a full isolated clone/branch.
2. **Parallel Multi-Agent Swarms (`swarm`) & Programmatic Workflows (`run_workflow`):**
   - The platform supports a shared message-board swarm (`swarm` tool with `workspace: "share"` or `"branch"`) and Python-orchestrated pipelines (`run_workflow` with `parallel` and `pipeline` stages) for fanning out independent tasks and aggregating verification results.
3. **Practical Constraints to Respect:**
   - **Cargo Build Lock Contention:** If two subagents run `cargo build` in the *same* working directory (`workspace: "inherit"`), Cargo blocks on the `target/` directory lock. Parallel coding agents **must** either use `workspace: "share"` or strictly edit separate crates while the **Central Coordinator** runs workspace-wide integration builds.
   - **OS Hardware Access:** Live Windows Graphics Capture (`WGC`) and Fedora `PipeWire` tests require the active booted OS and a physical/virtual display session. Subagents cannot test Fedora Wayland capture while booted into Windows (and vice versa), which is why our **Mock/Procedural Capture Trait** is essential for cross-platform agent testing.

### 13.2 Optimal Division of Agent Responsibilities (4 Active Specialists + 1 Deferred Role)

Rather than creating bloated or overlapping roles, Phases 0–5 divide the architecture into **1 Central Coordinator** and **4 Active Specialized Subagents**, each mapped 1-to-1 to specific Cargo workspace crates—plus **1 Deferred Role (`linux-integration-agent`)** that stays dormant until Phase 6:

| Agent ID & Name | Primary Role | Permitted Write Scope (Exclusive Ownership) | Forbidden Scope (Read-Only) |
|---|---|---|---|
| **Agent 0: `coordinator-architect`** (Main Session Agent) | Central orchestration, shared trait contracts (`spatial-core`), Git integration, PoC validation gates, user reviews. | `Cargo.toml` (root), `crates/spatial-core/**`, `DECISIONS.md`, `TASKS.md`, `SESSION_NOTES.md` | Must delegate crate implementation to specialist agents once contracts are locked. |
| **Agent 1: `renderer-camera-agent`** | 3D `wgpu` rendering pipeline, Rectilinear/Panini/Cylindrical projection math, inverse raycasting, mipmapping + CAS text shaders, 3D environment & SDF glass chrome. | `crates/spatial-renderer/**`, `crates/spatial-camera/**`, `assets/shaders/**` | `crates/spatial-platform-*`, `crates/spatial-wm/**` |
| **Agent 2: `spatial-wm-ui-agent`** | Spatial Window Manager (Semicircular Cockpit & Free 3D layouts), window focus/depth/tilt state machine, gesture disambiguator, spatial UI controls & HUD. | `crates/spatial-wm/**`, `crates/spatial-input/**`, `crates/spatial-ui/**`, `crates/spatial-config/**` | `crates/spatial-platform-*`, `crates/spatial-renderer/**` |
| **Agent 3: `windows-integration-agent`** | Windows 10/11 OS integration: `Windows.Graphics.Capture`, DXGI Shared Handle $\rightarrow$ Vulkan zero-copy import, Virtual Display (`IddCx`) / off-screen parking, `SendInput` / cursor warp routing, popup `HWND` tracking, 2D pop-out fallback. | `crates/spatial-platform-windows/**` | `crates/spatial-platform-linux/**`, `crates/spatial-wm/**` |
| **Agent 4: `linux-integration-agent`** *(Deferred — Phase 6 Only)* | **Dormant during Phases 0–5.** Future Fedora KDE Linux integration (Phase 6+): Embedded `Smithay` Wayland / XWayland compositor & `PipeWire` + `DMA-BUF` zero-copy Vulkan import, `libei` / Wayland pointer routing. | `crates/spatial-platform-linux/**` *(Do not create during Phases 0–5)* | `crates/spatial-platform-windows/**`, `crates/spatial-wm/**` |
| **Agent 5: `perf-qa-agent`** | Adaptive LOD governor (`spatial-perf`), mock window capture harness, automated raycast-to-UV precision tests, frame-time / VRAM telemetry benchmarks. | `crates/spatial-perf/**`, `tests/**`, `benches/**` | Production feature crates (except submitting PRs/patches via Coordinator). |

### 13.3 Quota-Aware Execution Tiers (Pro Plan Guardrails)
To protect the user's Pro plan quota, agents follow the 3-tier execution policy enforced in [AGENTS.md](./AGENTS.md):
- **Tier 1 — Direct Execution (Default):** Docs, small edits, `P1-01` trait lock, `P3-03` config persistence, single-file tweaks, and interactive Win32 debugging.
- **Tier 2 — Targeted Subagents (`invoke_subagent`, 1–2 max):** Self-contained work without board overhead (Phase 0 `POC-01`/`POC-02`, Phase 4 Windows integration, Phase 5 profiling/throttling).
- **Tier 3 — Lean `swarm` (Heavy Parallel Milestones Only):** Strictly gated to heavy multi-crate milestones (`>= 2` independent crates + verifier benefiting from `workspace: "share"` Cargo isolation), capped at **2–3 builders + 1 verifier**, never spawning dormant roles. (Agents recommend `/teamwork` when kicking off a fresh heavy milestone session.)

*(Complete per-agent task definitions, input/output contracts, and verification checklists are specified in [AGENTS.md](./AGENTS.md) and [PROJECT_ARCHITECTURE.md](./PROJECT_ARCHITECTURE.md)).*

---

## 14. Agent Dependency Graph and Parallelisation Strategy

```mermaid
flowchart TD
    subgraph Stage0["Stage 0: Architecture & Trait Contracts (Sequential Gate)"]
        A0_Init["Agent 0 (Coordinator):\nDefine `spatial-core` Traits\n(WindowSurface, CaptureProvider,\nInputRouter, ProjectionMath)"]
        PoC1["Agent 3 + Agent 1:\nPoC-1 Zero-Copy WGC -> wgpu Benchmark"]
        PoC2["Agent 1:\nPoC-2 Wide-FOV Panini vs Rectilinear Text Benchmark"]
        A0_Init --> PoC1
        A0_Init --> PoC2
    end

    subgraph Stage1["Stage 1: Parallel Core Subsystem Development (Windows-Only Active Scope)"]
        W1["Agent 1 (Renderer & Camera):\nCamera Orbit, Panini Shader,\nInverse Raycast, Mipmap + CAS"]
        W2["Agent 2 (Spatial WM & UI):\nCockpit & Free 3D Layouts,\nRight-Click Disambiguator, SDF Chrome"]
        W3["Agent 3 (Windows Backend):\nWin32 Enumeration, WGC Stream,\nVirtual Display Parking, Cursor Router"]
        W5["Agent 5 (Perf & QA):\nProcedural Test Windows (1080p Grid/Text),\nRaycast Accuracy Unit Tests"]
    end

    PoC1 --> W1
    PoC1 --> W3
    PoC2 --> W1
    A0_Init --> W2
    A0_Init --> W5

    subgraph Stage2["Stage 2: Core Spatial Prototype Integration (Phases 1-3)"]
        Int1["Agent 0 (Coordinator):\nIntegrate Renderer + Spatial WM + Procedural Windows\n(Full 160° Spatial Workspace with Simulated Apps)"]
    end

    W1 --> Int1
    W2 --> Int1
    W5 --> Int1

    subgraph Stage3["Stage 3: Live Windows Integration & Optimization (Phases 4-5)"]
        Int2["Agent 0 + Agent 3 + Agent 5:\nConnect Live Windows WGC + Cursor Router\nto Spatial 3D Panels (Chrome, VS Code, Explorer)"]
    end

    Int1 --> Int2
    W3 --> Int2

    subgraph Stage4["Stage 4 (Deferred Future Path — Phase 6 Only)"]
        W4["Agent 4 (Linux Backend - Dormant until Phase 6):\nPipeWire DMA-BUF / Smithay Wayland\n(No Stubs Built in Phases 0-5)"]
        Int3["Agent 0 + Agent 4:\nConnect Fedora Linux Backend\nonce Windows Base Is Solid"]
        W4 --> Int3
    end

    Int2 -.->|"Deferred until Windows Base Solid"| Int3
```

### How Parallel Execution Works Without Merge Conflicts
1. **Contract-First Locking:** Before Agents 1, 2, 3, and 5 run in parallel, Agent 0 locks `crates/spatial-core/src/lib.rs` containing the exact data types (`SpatialPose`, `UvHit`, `WindowMetadata`, `ExternalTextureHandle`) and traits.
2. **Mock Provider Decoupling:** Agent 5 provides a deterministic `MockCaptureProvider` that generates live 60 FPS animated 1080p test textures (including a tiny 10pt code editor text grid and interactive clickable test buttons). This allows **Agent 1 (Renderer)** and **Agent 2 (Spatial WM)** to build and test Phases 1, 2, and 3 at 100% speed without waiting for **Agent 3 (Windows WGC + Virtual Display)**!

---

## 15. Incremental Development Roadmap

A granular task breakdown with IDs, dependencies, and acceptance tests is maintained in [TASKS.md](./TASKS.md).

### Phase 0: De-Risking Proof-of-Concept Benchmarks (Pre-Implementation Gate)
- **Objectives:** Empirically validate the two highest-risk technical assumptions before writing full application subsystems.
- **Tasks:**
  1. `POC-01`: Build a minimal 250-line benchmark testing zero-copy Windows Graphics Capture (`ID3D11Texture2D`) $\rightarrow$ `wgpu` texture import and measure frame latency and CPU/GPU utilization at 1080p60.
  2. `POC-02`: Build a minimal shader viewer comparing Rectilinear ($95^\circ$), Panini ($120^\circ\text{--}150^\circ$), and Curved Quad rendering on a real VS Code / Chrome 1080p screenshot with 16x Anisotropic + CAS filtering, verifying analytical inverse-raycast mouse picking accuracy.
- **Deliverables:** Benchmark metrics recorded in `docs/research/` and final sign-off in `DECISIONS.md`.
- **Estimated Complexity:** Low-Medium (1–2 sessions).

### Phase 1: Basic 3D Environment & Configurable Wide-FOV Camera
- **Objectives:** Create a responsive, borderless full-screen 3D viewport with stationary mouse-orbit navigation, configurable FOV/Panini projection, and minimalist lighting/backdrop.
- **Tasks:**
  - Initialize Cargo workspace (`spatial-core`, `spatial-camera`, `spatial-renderer`, `spatial-app`).
  - Implement stationary virtual camera with critically damped spring-damper rotation (`Right-Click + Drag`), zoom (`Ctrl + Wheel`), and auto-return modes (Persistent, Elastic, Timeout).
  - Implement Configurable Multi-Projection pipeline (Rectilinear + General Panini + analytical inverse raycaster).
  - Render minimalist dark spatial environment (subtle reference horizon grid + equirectangular 360° panorama loader) and 3D spatial cursor.
- **Testing & Completion Criteria:** Smooth 60/120+ FPS camera rotation; zero motion jitter; pressing `Alt+Space` smoothly returns to center; raycast laser accurately hits reference targets at $140^\circ$ Panini FOV.

### Phase 2: Spatial Window System (Simulated Interactive Panels)
- **Objectives:** Introduce floating 2D window panels in 3D space with visionOS-inspired glass chrome, selection, dragging, depth adjustment, resizing, and right-click gesture disambiguation.
- **Tasks:**
  - Build procedural/simulated interactive 1080p window textures (code view, browser test grid, interactive button canvas).
  - Render window panels (flat and variable-curvature cylindrical meshes) with SDF frosted-glass borders, bottom grab bar, corner resize handles, and contact shadows.
  - Implement `Right-Click` (in-panel context action) vs. `Right-Click + Drag` (camera orbit) disambiguator.
  - Implement window selection, focus highlighting, 3D dragging (`Left-Click + Drag` on grab bar), radial depth adjustment, limited tilt ($\pm 20^\circ$), and corner resizing.
- **Testing & Completion Criteria:** User can spawn 6 simulated windows, move/resize/tilt them in 3D, click buttons inside them, trigger right-click context indicators inside a panel without jerking the camera, and orbit the camera smoothly.

### Phase 3: Spatial Workspace & Readability Optimization
- **Objectives:** Implement structured workspace arrangements (Semicircular Cockpit vs. Free 3D), mipmapped CAS text filtering, and baseline unfocused-window dimming/throttling.
- **Tasks:**
  - Implement Semicircular Cockpit manifold layout ($160^\circ$ arc, magnetic edge snapping, auto-facing yaw) and Free 3D layout toggle.
  - Add dynamic mipmap generation + 16x Anisotropic + Contrast Adaptive Sharpening (CAS) shader for text legibility across depths and angles.
  - Implement focus transition logic (dimming unfocused panels, stepping focused panel forward, keyboard shortcuts `Alt+1..9` to look at specific windows).
  - Add TOML persistence (`spatial-config`) so window positions and camera settings survive restarts.
- **Testing & Completion Criteria:** 10pt–12pt code text on simulated panels remains comfortably readable at default viewing distance ($r = 1.2\text{ m}$); layout state saves and restores cleanly.

### Phase 4: Actual OS Application Integration (Windows Primary)
- **Objectives:** Replace/augment simulated textures with live running Windows applications (Chrome, VS Code, File Explorer) with full mouse, keyboard, scroll, popup, and native 2D fallback support.
- **Tasks:**
  - Implement Win32 window enumeration, filtering, and lifecycle tracking (`SetWinEventHook`).
  - Integrate `Windows.Graphics.Capture` free-threaded capture pool with zero-copy DXGI-to-Vulkan/`wgpu` texture import.
  - Implement Virtual Display (`IddCx` VDD) hosting + off-viewport parking fallback so captured apps remain un-minimized without blocking the primary monitor.
  - Implement 3D Raycast $(u, v) \rightarrow$ Virtual Display coordinate cursor remapping + `SendInput` forwarding for hover, left/middle/right clicks, drag-selection, mouse wheel, and keyboard focus.
  - Implement child popup / context-menu `HWND` capture and **Native 2D Pop-Out Fallback** toggle button on every window frame.
- **Testing & Completion Criteria:** User can open real Chrome, VS Code, and File Explorer as floating 3D windows; type code, drag-select text, scroll webpages, open right-click context menus, resize windows natively, and pop out an elevated app to 2D on demand.

### Phase 5: Performance Optimization, Adaptive LOD & Stability
- **Objectives:** Minimize idle and background CPU/GPU/VRAM consumption so the environment is practical for all-day daily use.
- **Tasks:**
  - Implement damage-driven rendering (near-0% GPU when screen and camera are static).
  - Implement focus-based capture frame-rate throttling ($60/120\text{ Hz}$ focused $\rightarrow$ $15\text{ Hz}$ peripheral $\rightarrow$ paused/thumbnail when off-frustum).
  - Implement VRAM texture pool recycling and crash-resilient window capture recovery (handling device lost, window minimize/close, UAC prompts).
- **Testing & Completion Criteria:** Hosting 8 live 1080p application windows consumes $< 3\%$ GPU when idle and $< 15\%$ GPU during active 120 FPS camera panning on a mid-range consumer GPU, with zero memory leaks over a 2-hour soak test.

### Phase 6: Extended Desktop Functionality & Fedora Linux Portability
- **Objectives:** Expand the core spatial workspace into a full daily desktop environment and bring up the Fedora KDE Linux backend.
- **Tasks:**
  - Add multiple saved workspaces / spatial presets, built-in spatial application launcher, and minimalist spatial system widgets (clock, resource monitor, notification toast).
  - Implement `spatial-platform-linux` on Fedora KDE (Tier 1 embedded `Smithay` Wayland/XWayland sub-compositor + Tier 2 `PipeWire` DMA-BUF capture).
  - Add multi-monitor viewport support.
- **Testing & Completion Criteria:** Identical `spatial-core` and `spatial-renderer` compile and run on Fedora KDE Linux, hosting live Linux applications (Firefox, Konsole, VS Code) as zero-copy DMA-BUF 3D panels.

---

## 16. Technical Challenges and Risks

| # | Risk / Technical Challenge | Severity | Probability | Mitigation Strategy |
|---|---|---|---|---|
| **R1** | **Wide-FOV Text Blurring / Distortion:** At wide FOVs ($>110^\circ$) or oblique panel angles, 2D application fonts look soft or warped. | **High** | **High** | 1. Separate $160^\circ$ workspace span from $90^\circ\text{--}110^\circ$ default displayed FOV.<br>2. Use General Panini projection (preserving straight vertical lines) when zoomed out.<br>3. Render panels with per-frame Mipmaps + 16x Anisotropic Filtering + Contrast Adaptive Sharpening (CAS), and optionally supersample target apps at $125\%\text{--}150\%$ OS DPI scaling. |
| **R2** | **Synthetic Input Rejection & Cursor Conflict on Windows:** Apps like Chrome/VS Code ignore background `PostMessage` or lose focus when the user clicks the 3D host window. | **High** | **High** | 1. Host captured apps on an active Virtual Display (`IddCx` VDD) or off-screen coordinate space.<br>2. Use genuine OS-level cursor coordinate remapping (`SetCursorPos` + `SendInput`) synchronized with a non-activating (`WS_EX_NOACTIVATE`) or foreground-cooperative focus handoff so the target app natively owns keyboard/mouse focus while active. |
| **R3** | **Pop-ups, Dropdowns & Context Menus Missing in Capture:** Win32 context menus and combo-box dropdowns spawn as separate top-level `WS_POPUP` HWNDs outside the parent window's WGC session. | **Medium-High** | **High** | 1. Hook `SetWinEventHook(EVENT_OBJECT_CREATE / EVENT_OBJECT_SHOW)` filtered by captured process/thread IDs to dynamically attach child popup HWNDs as overlay quads.<br>2. When using Virtual Display (`IddCx`) region tiling, capture the window's virtual monitor region directly so all popups and tooltips are captured automatically by DWM. |
| **R4** | **Elevated (Administrator / UAC) & DRM Protected Windows:** Windows UIPI blocks standard-user processes from sending input to Administrator windows, and DRM (`SetWindowDisplayAffinity`) blacks out WGC capture. | **Medium** | **Certain** | Detect elevated token (`TokenElevation`) or protected display affinity (`GetWindowDisplayAffinity`) immediately on window discovery and automatically badge the window with a one-click **Native 2D Pop-Out Fallback** (or prompt for optional elevated startup). |
| **R5** | **Zero-Copy `wgpu-hal` Texture Interop Friction:** Wrapping raw D3D11/DXGI or DMA-BUF textures into `wgpu` requires unsafe backend code that could hit driver edge cases. | **Medium** | **Medium** | Validate in **Phase 0 (`POC-01`)** first. Use the Vulkan backend of `wgpu` on both Windows (`VK_KHR_external_memory_win32`) and Linux (`VK_EXT_external_memory_dma_buf`), with a clean fallback to a 1-copy GPU staging texture or thin C++ RHI helper if a specific GPU driver requires it. |
| **R6** | **Wayland Security Isolation on Fedora KDE:** Standard Wayland clients cannot reposition or inject input into arbitrary host desktop windows without user portal prompts. | **Medium** | **Certain** | Design the Fedora backend with **Tier 1 (Embedded `Smithay` Wayland/XWayland Sub-Compositor)** as the primary seamless mechanism for spatial apps, and **Tier 2 (`PipeWire` + `xdg-desktop-portal` + `libei`)** for mirroring host KDE windows. |
| **R7** | **Excessive GPU/CPU Drain During Daily Work:** Continuous 3D rendering of 10 windows starves the user's actual applications. | **Medium-High** | **Medium** | Enforce **Damage-Driven Rendering** (0 FPS redraw when stationary and no window texture changed) and **Focus-Based Capture Throttling** ($10\text{--}15\text{ Hz}$ for unfocused peripheral windows; $0\text{ Hz}$ cached thumbnail for off-frustum windows). |

---

## 17. Recommended Initial Implementation Tasks

Do **not** begin by writing a massive engine or trying to hook all Windows desktop windows at once. Begin with the following three sequential, strictly bounded tasks (detailed in [TASKS.md](./TASKS.md)):

1. **Task `POC-01` — Zero-Copy WGC to `wgpu` Texture Interop Benchmark (Windows):**
   - Build a standalone 250-line Rust prototype that captures a single running window (e.g., Chrome or Notepad) via `Windows.Graphics.Capture`, imports the `ID3D11Texture2D` into `wgpu` via a shared DXGI handle without CPU readback, renders it on a rotating 3D quad, and logs frame capture latency and GPU time.
2. **Task `POC-02` — Wide-FOV Projection & Text Legibility Benchmark:**
   - Build a standalone shader testbed in `wgpu` rendering a high-density 1080p code/browser texture across **Rectilinear**, **General Panini ($d \in [0, 1]$)**, and **Curved Cylindrical Quad** modes with **16x Anisotropic + Mipmap + CAS Sharpening**, and verify that clicking anywhere on the warped surface analytically unprojects to the exact $(u, v)$ pixel.
3. **Task `P1-01` — Workspace Scaffolding & `spatial-core` Trait Lock:**
   - Once `POC-01` and `POC-02` metrics are recorded in `DECISIONS.md`, initialize the multi-crate Cargo workspace (`spatial-core`, `spatial-camera`, `spatial-renderer`, `spatial-wm`, `spatial-input`, `spatial-ui`, `spatial-platform-windows`, `spatial-perf`, `spatial-config` — keeping `spatial-core` OS-agnostic while deferring `spatial-platform-linux` to Phase 6) so parallel subagents can execute Phase 1 and Phase 2 concurrently.
