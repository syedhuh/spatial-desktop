# Incremental Development Roadmap & Multi-Agent Task Board (`TASKS.md`)

> **Document Role:** Master task registry organized by development phase. Each task specifies its assigned specialist agent, dependencies, exact deliverables, and objective completion criteria.

---

## Status Legend
- `[ ]` Not Started
- `[~]` In Progress
- `[x]` Completed & Verified

---

## Phase 0: Architectural Planning & De-Risking Proof-of-Concept Benchmarks

> **Objective:** Complete architectural blueprint (done) and empirically validate the two highest-risk technical assumptions (Wide-FOV text projection readability & Zero-Copy WGC $\rightarrow$ `wgpu` texture import) before committing to the full multi-crate build.

| Task ID | Status | Assigned Agent | Execution Mode | Dependencies | Task Description & Deliverables | Acceptance & Testing Criteria |
|---|---|---|---|---|---|---|
| **`P0-00`** | `[x]` | `coordinator-architect` | Tier 1: Direct | None | Produce complete research & architectural foundation (`BLUEPRINT.md`, `PROJECT_ARCHITECTURE.md`, `DECISIONS.md`, `TASKS.md`, `AGENTS.md`, `CONTRIBUTING.md`, `docs/research/*`). | All documentation reviewed and approved by user before implementation begins. |
| **`POC-01`** | `[~]` | `windows-integration-agent` + `renderer-camera-agent` | Tier 2: Subagent(s) *(No Swarm)* | `P0-00` (User Approval) | **Zero-Copy WGC $\rightarrow$ `wgpu` Texture Benchmark:** Create an isolated benchmark in `poc/wgc-zero-copy/` that captures a live 1080p60 Win32 window via `Windows.Graphics.Capture`, imports the `ID3D11Texture2D` into `wgpu` via shared DXGI handle (`wgpu-hal` Vulkan/DX12), renders it on a rotating 3D quad, and logs frame capture latency & GPU frame time. | Live 60 FPS window updates in 3D with zero CPU buffer readback; GPU import + render time $< 1.5\text{ ms}$; results recorded in `DECISIONS.md` (`OQ-01`). |
| **`POC-02`** | `[x]` | `renderer-camera-agent` | Tier 2: Subagent(s) *(No Swarm)* | `P0-00` (User Approval) | **Wide-FOV Projection & Text Readability Benchmark:** Create an isolated testbed in `poc/wide-fov-projection/` comparing Rectilinear, General Panini ($d \in [0, 1]$), and Cylindrical Curved Quads at $90^\circ$, $120^\circ$, and $150^\circ$ FOV using a crisp 1080p VS Code / Chrome texture, 16x Anisotropic Mipmaps + CAS sharpening, and analytical inverse-Panini mouse raycasting. | 10pt–12pt code text is sharp at center; clicking anywhere on a warped peripheral panel at $140^\circ$ FOV highlights the exact clicked pixel (`< 1px` error); findings logged in `DECISIONS.md` (`OQ-02`). |

---

## Phase 1: Basic 3D Environment & Configurable Wide-FOV Camera

> **Objective:** Build the multi-crate workspace foundation, borderless full-screen 3D viewport, stationary mouse-orbit virtual camera, configurable Rectilinear/Panini projection pipeline, and minimalist spatial environment.

| Task ID | Status | Assigned Agent | Execution Mode | Dependencies | Task Description & Deliverables | Acceptance & Testing Criteria |
|---|---|---|---|---|---|---|
| **`P1-01`** | `[ ]` | `coordinator-architect` | Tier 1: Direct | `POC-01`, `POC-02` | **Workspace Scaffolding & `spatial-core` Contract Lock:** Initialize root `Cargo.toml` and `crates/spatial-core` with locked data structures (`SpatialWindowPose`, `WindowSurfaceId`, `WindowSurfaceHit`) and HAL traits (`WindowCaptureProvider`, `OsWindowController`, `OsInputRouter`). | `cargo check --workspace` passes with 0 warnings on Windows; `spatial-core` traits remain OS-agnostic for future Linux support (no `spatial-platform-linux` crate created yet). |
| **`P1-02`** | `[ ]` | `renderer-camera-agent` | Tier 3: Swarm Eligible *(Phase 1–2 Core Swarm)* | `P1-01` | **Stationary Orbit Camera & Smoothing (`spatial-camera`):** Implement stationary camera at origin $(0,0,0)$ with yaw/pitch rotation, critically damped spring-damper smoothing, configurable sensitivity, FOV zoom ($55^\circ\text{--}160^\circ$), keyboard reset (`Alt+Space`), and auto-return modes (Persistent, Elastic Tether, Timeout Return). | Unit tests verify spring convergence and clamping; smooth 120 FPS mouse-look with zero gimbal lock or jitter. |
| **`P1-03`** | `[ ]` | `renderer-camera-agent` | Tier 3: Swarm Eligible *(Phase 1–2 Core Swarm)* | `P1-02` | **Multi-Projection Pipeline & Inverse Raycaster (`spatial-camera` + `spatial-renderer`):** Implement Rectilinear and General Panini projection math + WGSL shader pass, plus exact analytical `screen_pixel_to_world_ray()` inversion. | Automated unit tests verify `project(unproject(px, py)) == (px, py)` within $10^{-5}$ across $80^\circ\text{--}160^\circ$ FOV and $d \in [0, 1]$. |
| **`P1-04`** | `[ ]` | `renderer-camera-agent` | Tier 3: Swarm Eligible *(Phase 1–2 Core Swarm)* | `P1-03` | **Minimalist 3D Environment & Spatial Cursor (`spatial-renderer` + `spatial-scene`):** Render borderless full-screen 3D scene with configurable dark minimalist horizon grid, equirectangular 360° panorama loader, subtle directional lighting, and 3D depth-adaptive spatial cursor. | Renders at locked VSync ($60/120\text{ Hz}$) with $< 1.5\text{ ms}$ GPU frame time. |

---

## Phase 2: Spatial Window System (Simulated Interactive Panels)

> **Objective:** Render interactive floating 2D window panels in 3D space with visionOS-inspired frosted-glass chrome, right-click gesture disambiguation, 3D dragging, resizing, depth movement, tilt, and focus state transitions.

| Task ID | Status | Assigned Agent | Execution Mode | Dependencies | Task Description & Deliverables | Acceptance & Testing Criteria |
|---|---|---|---|---|---|---|
| **`P2-01`** | `[ ]` | `perf-qa-agent` | Tier 3: Swarm Eligible *(Phase 1–2 Core Swarm)* | `P1-01` | **Procedural Interactive Mock Windows (`spatial-platform-mock`):** Implement `MockCaptureProvider` generating 60 FPS 1080p textures (simulated code editor with 11pt text, interactive clickable button grid, and live coordinate readout showing last clicked $(x, y)$ and right-click menu state). | Provides deterministic multi-window streams on Windows without needing live OS capture. |
| **`P2-02`** | `[ ]` | `spatial-wm-ui-agent` | Tier 3: Swarm Eligible *(Phase 1–2 Core Swarm)* | `P1-01` | **Right-Click Disambiguator & Input Router (`spatial-input`):** Implement state machine distinguishing stationary `Right-Click` ($<200\text{ ms}$, $<4\text{ px}$ $\rightarrow$ app context menu) from `Right-Click + Drag` ($\ge 4\text{ px}$ $\rightarrow$ camera orbit), plus `Left-Click` client interaction vs. 3D chrome manipulation. | Unit tests cover all click/drag/scroll timing edge cases; normal right-clicks inside panels never jerk the camera. |
| **`P2-03`** | `[ ]` | `spatial-wm-ui-agent` | Tier 3: Swarm Eligible *(Phase 1–2 Core Swarm)* | `P1-01`, `P2-02` | **Spatial Window Manager Core (`spatial-wm`):** Implement 3D window pose representation $(\theta, \phi, r)$, ray-quad & ray-cylinder hit-testing returning exact $(u, v)$ coordinates, drag-to-move, scroll-wheel depth adjustment ($r \in [0.8\text{m}, 2.5\text{m}]$), limited yaw/pitch tilt ($\pm 20^\circ$), corner resizing, and focus elevation. | Raycast hit-tests match flat and curved panels with $< 0.5\text{ px}$ error; clicking a background window brings it to focus cleanly. |
| **`P2-04`** | `[ ]` | `renderer-camera-agent` + `spatial-wm-ui-agent` | Tier 3: Swarm Eligible *(Phase 2–3 Polish Swarm)* | `P1-04`, `P2-03` | **SDF Frosted-Glass Chrome & Window Surface Renderer (`spatial-ui` + `spatial-renderer`):** Render floating window panels with rounded SDF corners, translucent glass borders, bottom grab bar, top-right control pill, hover glow, and subtle contact shadows. | 6 simulated windows can be freely arranged, tilted, resized, focused, and clicked at 120 FPS. |

---

## Phase 3: Spatial Workspace, Layouts & Readability Optimization

> **Objective:** Compare and support Semicircular Cockpit vs. Free 3D arrangements, add mipmapped 16x Anisotropic + CAS text sharpening, add TOML layout persistence, and implement baseline unfocused window dimming.

| Task ID | Status | Assigned Agent | Execution Mode | Dependencies | Task Description & Deliverables | Acceptance & Testing Criteria |
|---|---|---|---|---|---|---|
| **`P3-01`** | `[ ]` | `spatial-wm-ui-agent` | Tier 3: Swarm Eligible *(Phase 2–3 Polish Swarm)* | `P2-03` | **Semicircular Cockpit vs. Free 3D Layout Engine (`spatial-wm`):** Implement toggleable Semicircular Cockpit manifold ($160^\circ$ arc, magnetic edge snapping, auto-facing normal, configurable panel curvature $\kappa \in [0, 1]$) alongside Free 3D spatial placement and predefined window size presets. | User can snap windows into a clean wrap-around $160^\circ$ cockpit or drag them to custom 3D depths seamlessly. |
| **`P3-02`** | `[ ]` | `renderer-camera-agent` | Tier 3: Swarm Eligible *(Phase 2–3 Polish Swarm)* | `P2-04` | **Mipmap Generator + 16x Anisotropic + CAS Text Filter (`spatial-renderer`):** Implement fast GPU mipmap chain generation for updated window textures and a fragment shader combining 16x Anisotropic filtering with AMD Contrast Adaptive Sharpening (CAS) tunable strength (perceptual/sRGB luma + screen-pixel step per `OQ-02`). | Small 10pt–12pt UI text remains crisp and free of shimmer when rotating the camera or viewing panels at a $20^\circ$ angle. |
| **`P3-03`** | `[ ]` | `spatial-wm-ui-agent` | Tier 1: Direct | `P3-01` | **Configuration & Workspace Persistence (`spatial-config`):** Save and reload camera FOV/Panini settings, auto-return preferences, and window spatial arrangements via `~/.config/spatial-desktop/workspace.toml` (or `%APPDATA%` on Windows). | Restarting the application restores the exact 3D workspace layout and camera settings. |

---

## Phase 4: Actual OS Application Integration (Windows 10/11 Primary)

> **Objective:** Bring live running Windows applications (Chrome, VS Code, File Explorer) into the 3D spatial environment with real-time zero-copy capture, genuine OS mouse/keyboard interaction, popup support, and native 2D fallback.

| Task ID | Status | Assigned Agent | Execution Mode | Dependencies | Task Description & Deliverables | Acceptance & Testing Criteria |
|---|---|---|---|---|---|---|
| **`P4-01`** | `[ ]` | `windows-integration-agent` | Tier 2: Direct / 1 Subagent *(No Swarm)* | `POC-01`, `P1-01` | **Win32 Window Discovery & Zero-Copy WGC Stream (`spatial-platform-windows`):** Implement `EnumWindows` filtering, `SetWinEventHook` lifecycle monitoring, free-threaded `Windows.Graphics.Capture` frame pools, and DXGI shared handle $\rightarrow$ `wgpu` zero-copy texture streaming. | Live Windows applications stream at 60/120 FPS into 3D panels with yellow capture border disabled and zero CPU copy overhead. |
| **`P4-02`** | `[ ]` | `windows-integration-agent` | Tier 2: Direct / 1 Subagent *(No Swarm)* | `P4-01` | **Virtual Display (`IddCx` VDD) Hosting & Off-Screen Parking + Crash Recovery Journal:** Integrate Virtual Display monitor detection/parking (with zero-driver off-viewport coordinate parking fallback) and implement the atomic `active_windows.json` panic/exit restoration watchdog so windows are never stranded off-screen. | Captured apps remain un-minimized and hardware-accelerated without covering Monitor 1; force-killing the 3D app immediately restores all windows to Monitor 1. |
| **`P4-03`** | `[ ]` | `windows-integration-agent` | Tier 2: Direct / 1 Subagent *(No Swarm)* | `P2-02`, `P4-02` | **Coordinate-Mapped Native Input Router (`spatial-platform-windows`):** Map 3D panel raycast hits $(u, v)$ to the application's actual 2D virtual-display coordinates and route genuine OS pointer motion, clicks, drag-selection, mouse wheel, and keyboard focus (`SetCursorPos` + `SendInput` + `RIDEV_INPUTSINK`). | User can type code in VS Code, drag-select text in Chrome, scroll smoothly, use `Ctrl+C`/`Ctrl+V`, and trigger hover tooltips inside 3D panels. |
| **`P4-04`** | `[ ]` | `windows-integration-agent` + `spatial-wm-ui-agent` | Tier 2: Direct / 1 Subagent *(No Swarm)* | `P4-03` | **Context Menus, Child Popups & Native 2D Pop-Out Fallback:** Automatically capture and composite child `WS_POPUP` HWNDs (right-click context menus, dropdowns) in front of their parent 3D panel, and implement the one-click **Pop-Out to Native 2D** button (auto-triggered for elevated Admin/DRM windows). | Right-clicking inside Chrome or VS Code displays its context menu in 3D and allows clicking menu items; clicking "Pop-Out 2D" brings the native Win32 window to Monitor 1 cleanly. |

---

## Phase 5: Performance Optimisation, Adaptive LOD & Stability

> **Objective:** Reduce idle and multi-window GPU/CPU/VRAM usage so the Spatial Desktop runs silently all day alongside demanding workloads.

| Task ID | Status | Assigned Agent | Execution Mode | Dependencies | Task Description & Deliverables | Acceptance & Testing Criteria |
|---|---|---|---|---|---|---|
| **`P5-01`** | `[ ]` | `perf-qa-agent` + `renderer-camera-agent` | Tier 2: Subagent *(Optional 2-Agent Audit Swarm)* | `P3-02`, `P4-01` | **Focus-Based Capture Throttling & Frustum Culling (`spatial-perf`):** Dynamically throttle unfocused visible windows to $15\text{ Hz}$ capture + trilinear mip sampling, cull draw calls for off-frustum windows ($0\text{--}2\text{ Hz}$ capture heartbeat), and dim unfocused panels visually. | Moving focus between 8 live windows keeps the active window at 120 Hz while dropping background capture overhead by $>75\%$. |
| **`P5-02`** | `[ ]` | `perf-qa-agent` + `renderer-camera-agent` | Tier 2: Subagent *(Optional 2-Agent Audit Swarm)* | `P5-01` | **Damage-Driven Reactive Frame Pacing & VRAM Pool Recycling:** Pause 3D swapchain re-rendering when the camera is stationary and no visible window texture is dirty; recycle high-res texture pools for minimized/docked windows into cached thumbnails. | Idle GPU utilization drops to $< 2\%$ when reading static text; total VRAM for 8 hosted 1080p windows stays under $150\text{ MB}$. |

---

## Phase 6: Extended Desktop Functionality & Deferred Fedora KDE Linux Path

> **Objective:** Expand the core Windows spatial workspace into a full daily desktop environment (`P6-01`), and—only once the Windows base in Phases 0–5 is solid—begin the deferred Fedora KDE Linux backend (`P6-02`).

| Task ID | Status | Assigned Agent | Execution Mode | Dependencies | Task Description & Deliverables | Acceptance & Testing Criteria |
|---|---|---|---|---|---|---|
| **`P6-01`** | `[ ]` | `spatial-wm-ui-agent` | Tier 2: Subagent(s) | `P4-04`, `P5-02` | **Spatial App Launcher, Workspaces & Minimalist Widgets:** Add quick keyboard launcher (`Alt+K`), multiple switchable spatial workspace layouts, custom 360° skybox picker, and minimalist clock/system monitor spatial cards. | User can launch apps, switch between saved 3D workspace presets, and customize the background environment. |
| **`P6-02`** | `[ ]` | `linux-integration-agent` *(Dormant until Phase 6)* | **Deferred — Future Linux Path** | `P1-01`, `P5-02` (Solid Windows Base) | **Fedora KDE Linux Integration (`spatial-platform-linux`):** *(Planned future path only — do not create or stub during Phases 0–5.)* Implement zero-copy `DMA-BUF` $\rightarrow$ Vulkan `wgpu-hal` texture import, Tier 1 embedded `Smithay` Wayland/XWayland sub-compositor (native `wl_pointer`/`wl_keyboard` forwarding), and Tier 2 `PipeWire` + `xdg-desktop-portal` host window mirror. | Compiles and runs natively on Fedora KDE Linux, hosting live Linux apps (Firefox, Konsole, VS Code) in the exact same 3D spatial workspace. |
