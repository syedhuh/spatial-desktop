# Architectural Decision Records & Open Questions (`DECISIONS.md`)

> **Document Role:** Living log of major technical decisions, evaluated alternatives, trade-offs, and unresolved validation questions requiring Phase 0 Proof-of-Concept benchmarking.

---

## 1. Confirmed Architectural Decisions (ADRs)

### ADR-001: Viewport-Driven Mouse Navigation Without Webcam or VR Dependencies
- **Status:** Accepted
- **Context:** Early spatial desktop concepts often couple perspective to webcam head tracking or VR headsets. However, for an all-day desktop environment on a standard monitor, webcam tracking introduces CPU drain, lighting sensitivity, and viewing limits, while VR headsets require specialized hardware.
- **Decision:** The user's virtual camera remains stationary at the origin $\mathbf{O} = (0, 0, 0)$ and rotates smoothly via **Mouse Right-Click + Drag** (with configurable sensitivity, spring-damper inertia, and optional auto-return modes). No webcam, eye tracking, or VR hardware is required.
- **Consequences:** Frees 100% of CPU/GPU budget for crisp window rendering and allows a full $\sim 160^\circ$ wrap-around spatial workspace.

---

### ADR-002: Live OS Window Hosting via Virtual Display / Coordinate Parking + Native Cursor Routing
- **Status:** Accepted (with Phase 0/4 Benchmark Gate)
- **Context:** Modern desktop applications (Chrome, VS Code, File Explorer) must run as live, interactive 3D panels. Minimized windows stop rendering frames in Windows DWM, and synthetic background window messages (`PostMessage`) fail in Chromium/Electron applications that inspect global hardware cursor coordinates (`GetCursorPos()`).
- **Alternatives Considered:**
  1. *Pure `PostMessage(WM_MOUSE*)` injection:* Rejected as primary mechanism because Chromium/Electron ignore synthetic hover, drag-selection, and context menus when the OS cursor lies outside the window.
  2. *Native-on-Focus 2D Carousel:* Rejected as the primary experience because the user wants genuine 3D interaction (clicking, typing, scrolling, resizing directly inside floating 3D panels).
  3. *Virtual Display Hosting (`IddCx` VDD) / Off-Screen Coordinate Parking + Coordinate-Mapped Cursor Routing (`SetCursorPos` + `SendInput`) + Optional Native 2D Pop-Out Fallback:* **Selected.**
- **Decision:** Keep captured OS windows un-minimized on a virtual secondary display (or off-viewport coordinate space), map 3D raycast hits $(u, v)$ to the application's actual 2D window coordinates, and route genuine OS-level pointer and keyboard input—while providing an optional one-click **Native 2D Pop-Out Fallback** for elevated (`Administrator`/UAC) or DRM-protected windows.

---

### ADR-003: Configurable Multi-Projection Camera & Curved Workspace Manifold
- **Status:** Accepted (Parameters empirically tuned in `POC-02`; see `OQ-02`)
- **Context:** Displaying a $160^\circ$ horizontal field of view simultaneously using a standard rectilinear perspective projection stretches peripheral windows by $>8\times$ and degrades text readability.
- **Decision:**
  1. Separate **Total Workspace Angular Span** ($\sim 160^\circ$ cylindrical/hemispherical workspace) from **Simultaneous Display FOV** ($\Theta_{\text{display}}$, configurable from $55^\circ$ focused mode up to $150^\circ\text{--}160^\circ$ overview mode).
  2. Implement a **Configurable Multi-Projection Camera** supporting Standard Rectilinear ($\le 100^\circ$), General Panini / Cylindrical-Stereographic ($105^\circ\text{--}155^\circ$, keeping vertical window edges strictly straight), and variable-curvature window meshes.
  3. Implement exact analytical inverse-projection raycasting so mouse clicks on Panini-projected 3D panels remain pixel-accurate.
  4. Apply per-frame Mipmapping + 16x Anisotropic Filtering + Contrast Adaptive Sharpening (CAS) to preserve 10pt–12pt font readability.

---

### ADR-004: Modular Rust Workspace + `wgpu` (Vulkan Backend) with Explicit Native GPU Texture Interop
- **Status:** Accepted (Validated by `POC-01`; Vulkan Primary + DX12 Fallback)
- **Context:** We evaluated three candidates:
  - *Candidate A:* Rust + `wgpu` (`wgpu-hal` Vulkan/DX12 zero-copy interop) + `windows-rs` / `pipewire-rs`.
  - *Candidate B:* C++20 + SDL3 + DirectX 11/12 & Vulkan.
  - *Candidate C:* Hybrid Godot 4 / Bevy + native capture plugin.
- **Decision:** Select **Candidate A (Modular Rust Workspace with `wgpu` + `wgpu-hal` native texture interop)** using pure Rust with zero C++20 interop shim required (`POC-01` validated both backends natively under `< 1.5 ms`). Use **Vulkan (`VK_KHR_external_memory_win32` + `VkTimelineSemaphore`)** as the primary Windows backend (`0.70 ms` mean / `1.10 ms` p95 on RTX 2060, matching future Phase 6 Fedora Linux Vulkan parity), with **DX12 (`ID3D12Device::OpenSharedHandle` + `ID3D12Fence`)** retained as a verified `< 1.5 ms` automatic fallback (`0.86 ms` mean / `1.47 ms` p95) if a GPU driver lacks Win32 external memory extensions.

---

### ADR-005: Dual-Tier Fedora KDE Linux Integration (`Smithay` Nested Wayland + `PipeWire` DMA-BUF)
- **Status:** Deferred (Planned Future Path — Phase 6 Only; No Stubs in Phases 0–5)
- **Context:** Unlike Win32, Fedora KDE's Wayland compositor (KWin) prevents ordinary client apps from repositioning other windows or warping the global cursor without portal permission prompts.
- **Decision:** During Phases 0–5, implement **only** the Windows backend alongside clean, OS-agnostic traits (`WindowCaptureProvider`, `OsWindowController`, `OsInputRouter`) in `spatial-core`—with zero Linux crate or stub code built early. Once the Windows spatial desktop base is solid in Phase 6, support Fedora Linux via:
  - **Tier 1 (Embedded `Smithay` Wayland/XWayland Sub-Compositor):** Zero-copy `DMA-BUF` client surfaces and native `wl_pointer`/`wl_keyboard` forwarding with zero permission popups.
  - **Tier 2 (`PipeWire` + `XDG ScreenCast Portal` + `libei`):** For mirroring pre-existing host KDE Plasma windows.

---

### ADR-006: Quota-Aware Execution Tiers (Pro Plan Guardrails)
- **Status:** Accepted
- **Context:** The user operates on a limited Pro plan quota. Running multi-agent swarms or parallel boards indiscriminately consumes tokens quickly, whereas certain core multi-crate milestones genuinely benefit from isolated parallel execution and peer verification.
- **Decision:** Enforce a strict 3-tier execution policy documented in `../AGENTS.md` and `spatial-desktop/AGENTS.md`:
  1. **Tier 1 — Direct Execution (Default):** Docs, small edits, `P1-01` trait lock, `P3-03` config persistence, single-file tweaks, interactive Win32 debugging.
  2. **Tier 2 — Targeted Subagents (`invoke_subagent`, 1–2 workers max):** Self-contained work that does not need a shared message board (Phase 0 `POC-01`/`POC-02`, Phase 4 Windows integration, Phase 5 profiling/throttling).
  3. **Tier 3 — Lean `swarm` (Hard 3-Condition Gate):** Only for heavy, high-complexity milestones splitting into `>= 2` independent crates/modules plus verification and benefiting from `workspace: "share"` Cargo build isolation—strictly capped at **2–3 builders + 1 verifier**, with dormant roles (`linux-integration-agent`) never spawned early. (Recommend `/teamwork` to the user when kicking off a fresh heavy milestone session.)

---

## 2. Unresolved Technical Questions (To Be Answered in Phase 0 PoCs)

| ID | Open Technical Question | Validation Experiment | Target Phase |
|---|---|---|---|
| **OQ-01** | **D3D11 (WGC) $\rightarrow$ Vulkan (`wgpu-hal`) Shared Handle Sync Overhead:** Does importing a `Windows.Graphics.Capture` `ID3D11Texture2D` into `wgpu`'s Vulkan backend via `IDXGIResource1::CreateSharedHandle` (`VK_KHR_external_memory_win32`) perform identically to `wgpu`'s DX12 backend (`OpenSharedHandle`), or is one backend strictly lower latency on Windows GPUs? | **Resolved (`POC-01`):** Vulkan (`0.70 ms` mean / `1.10 ms` p95) outperformed DX12 (`0.86 ms` mean / `1.47 ms` p95) at `1920×1079` on RTX 2060; both PASS $< 1.5\text{ ms}$; Vulkan selected primary + DX12 fallback (details below). | **Phase 0 (`POC-01`)** |
| **OQ-02** | **Optimal Default Displayed FOV & Panini Parameter ($d$) for Code Reading:** At what horizontal FOV ($\Theta_{\text{display}}$) and Panini compression factor ($d \in [0, 1]$) does a 12pt VS Code editor at virtual radius $r = 1.2\text{ m}$ start losing single-pixel glyph stroke clarity on a 1080p vs. 1440p monitor? | **Resolved (`POC-02`):** Focused Work $55^\circ\text{--}75^\circ$ FOV, Overview $150^\circ$ FOV, Panini $d = 1.00$, Curvature $1.00$ default ($0.60$ preset); CAS & tessellation follow-ups logged below. | **Phase 0 (`POC-02`)** |
| **OQ-03** | **Virtual Display Driver (`IddCx`) vs. Off-Viewport Coordinate Parking on Single-Monitor Windows:** When the user has not yet installed the optional `IddCx` Virtual Display Driver, what is the minimum visible pixel overlap (e.g., 1px anchor behind the borderless 3D window vs. off-screen coords) required so Windows 11 DWM never throttles background `WM_PAINT`/WGC frame rates for Chrome and VS Code? | Test both hosting strategies in `P4-02` across Chrome/Vivaldi (DComp), VS Code (Electron), and File Explorer (WinUI3/Win32). *(Note from `POC-01`: covering Vivaldi on Monitor 1 caused Chromium occlusion to freeze HTML overlays like YouTube captions while video kept playing, reinforcing unoccluded `IddCx` Monitor 2 hosting.)* | **Phase 4 (`P4-02`)** |
| **OQ-04** | **Focus Handoff Without 3D Host Window Flicker:** When `SetCursorPos` + `SendInput` clicks a window hosted on the Virtual Display, Windows transfers foreground focus (`GetForegroundWindow`) to that target app. How do we ensure our borderless 3D window on Monitor 1 stays topmost and continues receiving raw mouse/keyboard hotkeys while the target app on Monitor 2 (Virtual Display) holds active keyboard focus? | Validate `WS_EX_TOPMOST` + raw input registration (`RegisterRawInputDevices` with `RIDEV_INPUTSINK`) + low-level mouse hook (`WH_MOUSE_LL`) in `P4-03`. | **Phase 4 (`P4-03`)** |

### OQ-01 Empirical Findings (Logged 2026-11-21 from `POC-01`)
- **Test Hardware & Capture Target:** `NVIDIA GeForce RTX 2060` (`vendor=0x10de, dev=0x1f15`), capturing live Vivaldi / YouTube playback at `1920×1079` (`borderless=true`), zero CPU readback, pure GPU queue waits (`ID3D12Fence` vs. `VkTimelineSemaphore`).
- **DX12 vs. Vulkan Head-to-Head Results:**

| Stage | DX12 Mean / p50 / p95 (`1,000` WGC frames) | Vulkan Mean / p50 / p95 (`241` WGC frames) |
|---|---|---|
| **D3D11 Copy + Signal** | `0.1008` / `0.0866` / `0.1735 ms` | `0.1130` / `0.0867` / `0.1644 ms` |
| **Cross-API Sync** | `0.0080` / `0.0055` / `0.0111 ms` (`ID3D12Fence`) | `0.0106` / `0.0079` / `0.0218 ms` (`VkTimelineSemaphore`) |
| **`wgpu` Render + Submit** | `0.7539` / `0.6538` / `1.3083 ms` | `0.5742` / `0.5508` / `0.8921 ms` |
| **Total Pipeline** | **`0.8627` / `0.7489` / `1.4720 ms`** (max `10.2613 ms`) | **`0.6978` / `0.6453` / `1.0979 ms`** (max `4.1308 ms`) |
| **Verdict (`< 1.5 ms` p95)** | **PASS** | **PASS (Winner)** |

- **Backend Decision:** Vulkan beat DX12 by ~24% on `wgpu` render+submit mean and ~32% on total p95 (`1.0979 ms` vs. `1.4720 ms`), with a tighter worst-case tail (`4.13 ms` vs. `10.26 ms`), while matching the Vulkan backend planned for Phase 6 Fedora Linux. DX12 also passes `< 1.5 ms` and remains our automatic fallback if any Windows driver lacks `VK_KHR_external_memory_win32`.
- **Chromium Occlusion Clue (`OQ-03` Feed-Forward):** When the `POC-01` benchmark window covered Vivaldi on Monitor 1 and took focus, Chromium's native window occlusion tracker (`CalculateNativeWinOcclusion`) throttled HTML/DOM overlays (YouTube captions froze even though the video decoder frame stream continued) and eventually paused new WGC damage after 241 frames on the Vulkan run. This directly confirms why hosting captured windows unoccluded on an `IddCx` Virtual Display (`P4-02`) is the primary strategy.

### OQ-02 Empirical Findings (Logged 2026-11-20 from `POC-02`)
- **Test Display:** `1920×1080` monitor (100% DPI scaling; reported as `10%`, likely typo for `100%`).
- **Focused Work Preset:** `75°` FOV (current `POC-02` lower clamp) with **Panini `d = 1.00`**; user requested zooming slightly closer than `75°`. In `P1-02` (`spatial-camera`), lower the minimum FOV bound from `80°` down to **`55°`** (`55°–160°` range) and set default Panini compression to **`d = 1.00`**.
- **Wide Overview Preset:** **`150°` FOV** with **Panini `d = 1.00`**.
- **Panel Curvature:** Both **`1.00` (Full Cylinder)** and **`0.60` (Gentle Arc)** looked good; adopt **`1.00` (Full Cylinder)** as the default with `0.60` available as a preset in `P3-01`.
- **CAS Sharpening (`P3-02` Action Item):** Toggling `[S]` (`0.00 / 0.55 / 0.90`) produced **no perceptible visual change** in `POC-02`. Root cause in `poc/wide-fov-projection/src/shaders/panel.wgsl`: neighbor offsets used fixed mip-0 texel offsets (`1.0 / tex_size`) while sampling minified mips, and linear-space contrast weighting (`sqrt(min(min_rgb, 1-max_rgb) / max_rgb)`) collapses near zero on dark-mode backgrounds (`#1e1e1e ≈ 0.012` linear). In `P3-02`, implement CAS in screen-pixel space (`dpdx`/`dpdy` or post-sample pass) using perceptual/sRGB luma weights.
- **Inverse-Panini Raycasting (`P1-03` / `P2-04` Action Item):** Automated round-trip math tests passed `< 0.1 px` (`2 passed; 0 failed`), while live interactive picking felt "okay-ish". In `P1-03` / `P2-04`, test finer mesh tessellation (`64×36` vs. `32×18`) or analytical fragment UV correction so curved rendered surfaces at `150°` / `d = 1.00` / `curvature = 1.0` match the exact ray-cylinder intersection cleanly.
