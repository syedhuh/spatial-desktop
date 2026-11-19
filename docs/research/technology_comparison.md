# Supporting Research: Technology Stack Comparison & Phase 0 Benchmark Protocol

> **Document Role:** Engineering evaluation matrix and Phase 0 empirical benchmark specifications for selecting and validating the core technology stack.

---

## 1. Detailed Comparison of the Three Architectural Candidates

### Candidate 1: Rust + `wgpu` (`wgpu-hal` Vulkan/DX12 Interop) + `winit` + `windows-rs` / `smithay`
- **Rendering Layer:** `wgpu` (with raw `wgpu-hal` access for external `VkImage` / `ID3D12Resource` import).
- **OS Capture Layer:** `windows-rs` (`Windows.Graphics.Capture` + D3D11 shared handle) on Windows; `smithay` / `pipewire-rs` (`DMA-BUF`) on Fedora.
- **Strengths:**
  - Single unified language and Cargo build system across Windows and Fedora KDE.
  - Compiler-enforced thread safety (`Send + Sync`) across multi-window asynchronous capture pools.
  - Ultra-low idle memory ($\sim 50\text{ MB}$ RAM) and reactive event-loop support (`winit` `ControlFlow::Wait`).
  - Native home of `smithay` (the de-facto modern Wayland compositor framework on Linux).
- **Risks & Mitigations:**
  - *Risk:* `wgpu-hal` API is internal/semi-unstable across major `wgpu` releases.
  - *Mitigation:* Pin the exact `wgpu` version in workspace `Cargo.toml` and isolate all `wgpu-hal` calls inside a single 250-line file (`crates/spatial-renderer/src/external_texture.rs`).

### Candidate 2: Modern C++20 + SDL3 + DirectX 11/12 (Windows) & Vulkan (Fedora)
- **Rendering Layer:** Explicit C++ RHI (or `SDL_GPU` / raw Vulkan with `VK_KHR_external_memory_win32` & `VK_EXT_external_memory_dma_buf`).
- **OS Capture Layer:** C++/WinRT `Windows.Graphics.Capture` on Windows; `libpipewire` C API on Fedora.
- **Strengths:**
  - Zero friction with Win32, COM, D3D11, and C++/WinRT headers.
  - Proven in *Magpie*, *OBS Studio*, and *Sunshine*.
- **Risks & Mitigations:**
  - *Risk:* Higher memory-safety and concurrency bug surface when managing 10+ asynchronous window capture threads and lifetime callbacks; split CMake/vcpkg build setup across Windows MSVC and Fedora GCC/Clang.

### Candidate 3: Hybrid Architecture (Rust/C++ Native Capture Core + Godot 4 / Bevy Engine)
- **Rendering Layer:** Godot 4 (via GDExtension) or Bevy Engine.
- **Strengths:**
  - Rich out-of-the-box 3D scene utilities, text rendering, and UI widgets.
- **Weaknesses:**
  - **Godot 4:** Lacks a clean zero-copy external texture import path for per-frame Win32 `IDXGIResource1` NT handles via GDExtension without patching engine source; high baseline RAM/GPU footprint for an always-on desktop environment; `.tscn` files create merge friction in multi-agent workflows.
  - **Bevy:** Uses `wgpu` under the hood anyway, so any zero-copy texture import still requires writing the exact same `wgpu-hal` code as Candidate 1, while adding heavy ECS compile times and 3-month version churn.

---

## 2. Phase 0 Benchmark Protocol (`POC-01` & `POC-02`)

Before committing to the full Phase 1–6 build, we execute two small, self-contained benchmarks and record their quantitative measurements in this table:

### Benchmark 1: `POC-01` (Zero-Copy WGC $\rightarrow$ `wgpu` Texture Import on Windows)
- **Test Target:** Capture an active 1920x1080 @ 60 FPS Chrome window playing a 60 FPS WebGL animation.
- **Metrics to Record:**
  1. `T_capture_gpu_copy`: Time to copy WGC frame to shared DXGI NT-handle texture (Target: $< 0.15\text{ ms}$).
  2. `T_wgpu_import_render`: Time to bind imported texture, generate mipmaps, and render 3D quad (Target: $< 1.0\text{ ms}$).
  3. `CPU_usage_pct`: Total process CPU usage at 60 FPS capture (Target: $< 2.0\%$).
  4. `Zero_CPU_Readback_Verified`: Confirm 0 bytes transferred over PCIe to system RAM.

### Benchmark 2: `POC-02` (Wide-FOV Projection & Text Readability Evaluation)
- **Test Target:** Render a 1920x1080 VS Code editor (12pt JetBrains Mono / Consolas font) at radial distance $r = 1.20\text{ m}$ across three modes:
  1. **Mode 1:** Standard Rectilinear Perspective at $95^\circ$, $120^\circ$, and $145^\circ$ horizontal FOV.
  2. **Mode 2:** Vertex-Level General Panini Projection ($d = 0.75$) on a $32 \times 18$ subdivided window mesh with single-pass 16x Anisotropic + CAS sharpening.
  3. **Mode 3:** Off-Screen Render ($1.25\times$ resolution) + Post-Process Fragment Panini Warp Shader.
- **Metrics to Record:**
  1. Center-of-screen Pixels Per Degree (PPD) and subjective text crispness score ($1\text{--}10$).
  2. Peripheral window distortion at $\theta = \pm 55^\circ$ (straightness of vertical window borders).
  3. Analytical inverse-raycast error in pixels ($\|\mathbf{p}_{\text{expected}} - \mathbf{p}_{\text{raycast}}\|$) across 100 test grid points (Target: $< 0.25\text{ px}$).
