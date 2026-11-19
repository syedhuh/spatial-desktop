# Multi-Agent Collaboration & Development Guidelines (`AGENTS.md`)

> **Document Role:** Shared operational manual for the lead coordinator agent and all specialized subagents working in `spatial-desktop/`.

---

## 1. Dual-Boot Continuity & Active Platform Scope

1. **Dual-Boot Context (`Windows 10/11` $\leftrightarrow$ `Fedora KDE Linux`):**
   - At the start of every session, read both the workspace root `../SESSION_NOTES.md` and `spatial-desktop/TASKS.md` + `spatial-desktop/DECISIONS.md`.
   - Before wrapping up a session or switching OS, update `TASKS.md` and invoke the `session-handoff` skill to update `../SESSION_NOTES.md`.
2. **Windows-First Active Scope (Phases 0–5) & Deferred Linux Path:**
   - Build and verify **Windows 10/11 only** during Phases 0–5.
   - Keep `crates/spatial-core` traits OS-agnostic as the planned compatibility path for Fedora Linux, but do **not** create `crates/spatial-platform-linux/` or write Linux, PipeWire, or Smithay stubs until **Phase 6** (after the Windows spatial desktop base is solid).
3. **Cross-Platform Path & Build Hygiene:**
   - Never hardcode Windows backslashes (`\`) or OS-specific absolute paths (`C:\...` or `/home/...`) in code, tests, or config files. Always use `std::path::PathBuf` and `dirs` crate standard directories.
   - Ensure `crates/spatial-core` and platform-independent crates avoid Windows-only imports (`windows-rs` must stay strictly inside `crates/spatial-platform-windows/`).
4. **Git Muscle Memory Rule:**
   - Do **not** execute `git add`, `git commit`, or `git push` autonomously unless explicitly requested by the user. Instead, provide the exact Git commands and explain what each command does so the user can build Git muscle memory.

---

## 2. Subagent Roster & Strict Ownership Boundaries

To prevent conflicting modifications, Cargo lock contention, and context rot, every subagent operates within strict crate ownership boundaries:

### Active Roster (Phases 0–5 — Coordinator + 4 Specialists)

#### Agent 0: `coordinator-architect` (Lead Session Agent)
- **Responsibilities:** Owns architectural integrity, `crates/spatial-core` trait definitions, cross-crate integration (`crates/spatial-app`), `DECISIONS.md`, `TASKS.md`, and user review checkpoints.
- **Permitted Write Paths:** `Cargo.toml`, `crates/spatial-core/**`, `crates/spatial-app/**`, `*.md`.
- **Integration Rule:** Must lock `crates/spatial-core` trait signatures before spawning parallel subagents or a swarm.

#### Agent 1: `renderer-camera-agent`
- **Responsibilities:** Stationary orbit camera math, critically damped spring-damper smoothing, Rectilinear & General Panini projection shaders, analytical inverse-projection raycasting, `wgpu` rendering pipeline, Mipmap + 16x Anisotropic + CAS text sharpening, SDF frosted-glass shaders, and 3D environment rendering.
- **Permitted Write Paths:** `crates/spatial-camera/**`, `crates/spatial-renderer/**`, `crates/spatial-scene/**`, `assets/shaders/**`, `poc/wide-fov-projection/**`.
- **Forbidden Paths:** Must never modify `crates/spatial-platform-*` or `crates/spatial-wm/**`.

#### Agent 2: `spatial-wm-ui-agent`
- **Responsibilities:** Spatial Window Manager (`spatial-wm`), Semicircular Cockpit & Free 3D layout engines, window focus/depth/tilt state machine, `Right-Click` vs. `Right-Click + Drag` gesture disambiguator (`spatial-input`), 3D window chrome & HUD controls (`spatial-ui`), and TOML workspace persistence (`spatial-config`).
- **Permitted Write Paths:** `crates/spatial-wm/**`, `crates/spatial-input/**`, `crates/spatial-ui/**`, `crates/spatial-config/**`.
- **Forbidden Paths:** Must never modify `crates/spatial-platform-*` or `crates/spatial-renderer/**`.

#### Agent 3: `windows-integration-agent`
- **Responsibilities:** Windows 10/11 OS integration: `EnumWindows` & `SetWinEventHook` tracking, free-threaded `Windows.Graphics.Capture` streams, zero-copy `DXGI Shared NT Handle` $\rightarrow$ `wgpu-hal` import, Virtual Display (`IddCx` VDD) / off-screen coordinate parking, `active_windows.json` emergency restoration watchdog, coordinate-mapped `SetCursorPos` + `SendInput` routing, child popup `HWND` capture, and Native 2D Pop-Out fallback.
- **Permitted Write Paths:** `crates/spatial-platform-windows/**`, `poc/wgc-zero-copy/**`.
- **Forbidden Paths:** Must never modify `crates/spatial-core/**` (propose trait changes to Coordinator) or create `crates/spatial-platform-linux/**`.

#### Agent 5: `perf-qa-agent`
- **Responsibilities:** Adaptive performance & LOD governor (`spatial-perf`), focus-based capture frame-rate throttling, damage-driven frame pacing, procedural 60 FPS test window provider (`spatial-platform-mock`), automated inverse-raycast accuracy tests, and GPU/VRAM telemetry benchmarks.
- **Permitted Write Paths:** `crates/spatial-perf/**`, `crates/spatial-platform-mock/**`, `tests/**`, `benches/**`.

### Deferred / Dormant Role (Phase 6 Only — Do Not Spawn Early)

#### Agent 4: `linux-integration-agent` *(Dormant until Phase 6)*
- **Status:** **Deferred.** Do **not** spawn this agent or create `crates/spatial-platform-linux/**` during Phases 0–5.
- **Future Responsibilities (Phase 6+):** Fedora KDE Linux integration: zero-copy `DMA-BUF` $\rightarrow$ Vulkan `wgpu-hal` texture import, Tier 1 embedded `Smithay` Wayland/XWayland sub-compositor, Tier 2 `PipeWire` + `xdg-desktop-portal` ScreenCast capture, and `libei` / Wayland pointer & keyboard forwarding.
- **Permitted Write Paths (Phase 6+ Only):** `crates/spatial-platform-linux/**`.

---

## 3. Quota-Aware Execution Tiers (Direct vs. Subagents vs. Swarm)

Because the user is on a limited **Pro plan quota**, choose the lightest execution tier that gets the job done cleanly:

### Tier 1 — Direct Execution (Default, Lowest Quota)
- **Use for:** Documentation updates, small edits, `P1-01` `spatial-core` trait lock, `P3-03` TOML config persistence, single-file tweaks, and interactive Win32 debugging.
- **Rule:** Handle directly in the main session without spawning subagents or a swarm.

### Tier 2 — Targeted Subagents (`invoke_subagent`, 1–2 Workers Max, Medium Quota)
- **Use for:** Self-contained tasks that run cleanly without needing a shared board or multi-agent peer review:
  - **Phase 0 (`POC-01` & `POC-02`):** Two isolated benchmarks — run as 1–2 focused subagents, **never** a swarm.
  - **Phase 4 (`P4-01`–`P4-04` Windows OS Integration):** Interactive Win32/WGC/input work where tight coordinator-user feedback beats board overhead.
  - **Phase 5 (`P5-01`–`P5-02` Perf & LOD):** Profiling, throttling, and VRAM pool work.

### Tier 3 — Auto-Swarm Eligible (Lean `swarm` ONLY for Heavy/Critical Parallel Milestones)
- **Hard 3-Condition Qualification Gate (ALL 3 must hold before spawning a `swarm`):**
  1. The work is a **core, high-complexity milestone** (not a PoC, minor refactor, or single-crate bugfix).
  2. It splits cleanly into **`>= 2` heavy, independent crates/modules** plus an **independent verifier**.
  3. Concurrent Cargo builds/tests benefit from `workspace: "share"` isolation to avoid `target/` lock contention.
- **Strict Pro-Plan Swarm Caps:**
  - Cap at **2–3 builders + 1 verifier max** (never spawn dormant `linux-integration-agent`).
  - Use `workspace: "share"` for concurrent crate authors/testers so `cargo check` / `cargo test` never block on `target/`.
  - Avoid `@all` broadcasts; use targeted `@name` mentions only.
  - Announce the worker roster in **1 concise line** before spawning, and `kill` finished workers immediately after landing their changes.
- **Slash Command Note (`/teamwork`):** Agents cannot execute `/teamwork` directly. When a Tier 3 milestone starts mid-session, automatically invoke the `swarm` tool under these caps; when kicking off a brand-new heavy milestone session, recommend `/teamwork` to the user.
- **Designated Tier 3 Milestones in `spatial-desktop`:**
  1. **Phase 1–2 Core Engine Build (`P1-02`/`P1-03`/`P1-04` + `P2-01`/`P2-02`/`P2-03`):** After `P1-01` locks `spatial-core`, spawn a lean 3-worker swarm (`renderer-camera-agent`, `spatial-wm-ui-agent`, and `perf-qa-agent` building `spatial-platform-mock` + verifying raycast/camera invariants).
  2. **Phase 2–3 Visual & Layout Milestone (`P2-04` + `P3-01` + `P3-02`):** Parallel SDF glass chrome, Semicircular Cockpit layout, and Mipmap/16x Aniso/CAS text filter + verifier.
  3. **High-Risk Stability / Crash-Recovery Audit (End of Phase 4 / Phase 5):** Optional 2-agent author + adversarial verifier swarm auditing `active_windows.json` crash recovery, focus handoff edge cases, and zero-copy handle leaks.

### Shared Engineering & Learning Rules
1. **Test-Driven Handoffs:** Every worker or subagent must verify its crate compiles (`cargo test -p <crate-name>`) and passes unit tests using `spatial-platform-mock` before reporting completion to `coordinator-architect`.
2. **Interactive Learning Walk-Throughs ("Co-Op Lab" Style):** After completing any milestone or PoC, explain the data flow, shader/projection math, and OS integration logic in approachable terms and highlight specific parameters (e.g., Panini compression `d`, spring stiffness, CAS sharpness, cockpit radius `r`) that the user can tweak and experiment with live.
