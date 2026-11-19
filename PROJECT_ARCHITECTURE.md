# Project Architecture Specification (`spatial-desktop`)

> **Document Role:** Canonical Technical Architecture & Interface Contract Specification  
> **Scope:** Defines the repository layout, subsystem boundaries, data structures, platform trait contracts, communication pipelines, and threading model. All human and AI agents must adhere to these contracts.

---

## 1. Repository & Cargo Workspace Structure

To prevent merge conflicts during multi-agent development and guarantee strict separation between platform-independent spatial logic and OS-specific window/capture APIs, the project is organized as a modular Cargo workspace:

```text
spatial-desktop/
├── BLUEPRINT.md                  # Master research & architectural blueprint
├── PROJECT_ARCHITECTURE.md       # This file: canonical system & trait architecture
├── DECISIONS.md                  # Architectural Decision Records (ADRs) & open questions
├── TASKS.md                      # Phased roadmap & independently assignable agent tasks
├── AGENTS.md                     # Multi-agent ownership boundaries & coding rules
├── CONTRIBUTING.md               # Dual-boot Windows/Fedora Git workflow & PR guidelines
├── docs/
│   └── research/                 # Deep-dive research references & PoC benchmark logs
│       ├── existing_projects_and_papers.md
│       ├── wide_fov_projections.md
│       ├── os_integration_windows_linux.md
│       └── technology_comparison.md
├── Cargo.toml                    # (Created in Phase 1) Workspace root manifest
├── assets/
│   ├── shaders/                  # WGSL shaders (Panini, CAS, SDF glass chrome, skybox)
│   └── environments/             # Minimalist procedural grids & equirectangular HDR/PNGs
└── crates/                       # (Created in Phase 1 after Phase 0 PoC validation)
    ├── spatial-core/             # Zero-dependency shared types, math traits & HAL contracts
    ├── spatial-camera/           # Stationary orbit camera, spring-damper, Panini/Rectilinear math
    ├── spatial-renderer/         # wgpu rendering engine, external texture importer, mipmap/CAS
    ├── spatial-scene/            # 3D scene graph, flat/curved window meshes, lighting
    ├── spatial-wm/               # Spatial Window Manager (Cockpit & Free 3D layouts, focus, depth)
    ├── spatial-input/            # Right-click disambiguator, raycast hit-testing, shortcut router
    ├── spatial-ui/               # SDF glass window chrome, grab bars, HUD, quick launcher
    ├── spatial-perf/             # Adaptive LOD governor, FPS throttler, damage tracker
    ├── spatial-config/           # TOML configuration, workspace persistence, app rules
    ├── spatial-platform-mock/    # Deterministic 60 FPS procedural window generator for testing
    ├── spatial-platform-windows/ # Win32, WGC, DXGI->Vulkan zero-copy, IddCx VDD, SendInput
    ├── spatial-platform-linux/   # (DEFERRED — Phase 6 future path; NOT created in Phases 0–5)
    └── spatial-app/              # Thin binary entry point wiring crates together per target OS
```

---

## 2. Core Platform-Independent Contracts (`spatial-core`)

Every subsystem communicates exclusively through the data types and traits defined in `spatial-core`. No crate outside `spatial-platform-windows` may import `windows-rs`, and no crate outside the future Phase 6 `spatial-platform-linux` (which is deferred and not created during Phases 0–5) may import `pipewire` or `smithay`.

### 2.1 Spatial Coordinates & Window State Types

```rust
/// Unique cross-platform identifier for a tracked window surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowSurfaceId(pub u64);

/// Ego-centric spherical/cylindrical pose of a floating 2D window relative to camera origin (0,0,0).
#[derive(Debug, Clone, Copy)]
pub struct SpatialWindowPose {
    /// Horizontal azimuth angle in radians (-PI..PI; 0.0 is dead center forward).
    pub azimuth_rad: f32,
    /// Vertical elevation pitch angle in radians (-PI/2..PI/2; 0.0 is eye level).
    pub elevation_rad: f32,
    /// Radial distance from the stationary camera in virtual meters (default: 1.20m).
    pub radius_m: f32,
    /// Additional user yaw tilt relative to the camera-facing normal (-0.35..0.35 rad).
    pub local_yaw_tilt_rad: f32,
    /// Additional user pitch tilt relative to the camera-facing normal (-0.35..0.35 rad).
    pub local_pitch_tilt_rad: f32,
    /// Physical width and height of the 3D panel in virtual meters.
    pub size_m: [f32; 2],
    /// Curvature factor along the cylinder of radius `radius_m` (0.0 = flat quad, 1.0 = conforms to cylinder).
    pub curvature: f32,
}

/// Focus and lifecycle tier of a spatial window, driving both visual prominence and capture LOD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowFocusTier {
    /// Active foreground window receiving keyboard input (100% brightness, native 60/120Hz capture, CAS sharpening).
    FocusedPrimary,
    /// Visible in current camera frustum but unfocused (80% brightness, 15-30Hz capture, standard trilinear mipmap).
    PeripheralVisible,
    /// Outside current camera frustum (capture throttled to 0-2Hz heartbeat; draw call culled).
    OffFrustumParked,
    /// Popped out as a native 2D OS window above the 3D environment (compatibility fallback).
    Native2dPopOut,
}
```

### 2.2 The Three Operating-System HAL Traits

#### Trait 1: `WindowCaptureProvider` (Zero-Copy GPU Texture Stream)
```rust
/// Represents an imported or shared GPU texture ready for `wgpu` binding without CPU copies.
pub enum ExternalGpuTexture {
    /// Windows DXGI Shared NT Handle + D3D11/Vulkan keyed synchronization metadata.
    WindowsDxgiShared {
        nt_handle: isize,
        width: u32,
        height: u32,
        format: TexturePixelFormat,
        frame_seq: u64,
    },
    /// Planned Phase 6 extension for Linux DMA-BUF file descriptor + DRM format modifier.
    /// Reserved in architecture; optional/omitted during Windows-only Phases 0–5 so zero unused Linux code is carried early.
    LinuxDmaBuf {
        fd: i32,
        stride: u32,
        drm_modifier: u64,
        width: u32,
        height: u32,
        format: TexturePixelFormat,
        frame_seq: u64,
    },
    /// Pre-uploaded `wgpu::Texture` (used by `spatial-platform-mock` for unit tests and Phase 1-3).
    MockWgpuTexture {
        width: u32,
        height: u32,
        frame_seq: u64,
    },
}

pub trait WindowCaptureProvider: Send + Sync {
    /// Starts capturing a discovered OS window at the requested max frame rate.
    fn start_capture(&mut self, id: WindowSurfaceId, target_fps: u32) -> Result<(), CaptureError>;

    /// Dynamically adjusts the capture frame rate or pauses capture when a window leaves the frustum.
    fn set_capture_throttle(&mut self, id: WindowSurfaceId, target_fps: u32) -> Result<(), CaptureError>;

    /// Polls for the latest zero-copy GPU texture frame if the window has redrawn since `last_seq`.
    fn acquire_latest_frame(
        &mut self,
        id: WindowSurfaceId,
        last_seq: u64,
    ) -> Result<Option<ExternalGpuTexture>, CaptureError>;

    /// Stops capture and releases GPU shared handles.
    fn stop_capture(&mut self, id: WindowSurfaceId);
}
```

#### Trait 2: `OsWindowController` (Discovery, Hosting, Resizing, Popups, Fallback)
```rust
#[derive(Debug, Clone)]
pub struct OsWindowMetadata {
    pub id: WindowSurfaceId,
    pub title: String,
    pub app_identifier: String, // e.g., "chrome.exe" or "org.mozilla.firefox"
    pub pixel_size: [u32; 2],
    pub parent_id: Option<WindowSurfaceId>, // Some(parent) for context menus / child popups
    pub relative_offset_px: [i32; 2],       // Offset from parent window for popups
    pub requires_2d_fallback: bool,         // True if elevated Admin/UAC or DRM-protected
}

pub trait OsWindowController: Send + Sync {
    /// Enumerates eligible desktop application windows and newly spawned child popups.
    fn poll_window_events(&mut self) -> Vec<OsWindowLifecycleEvent>;

    /// Moves the underlying OS window to the Virtual Display (or off-screen coordinate park) so it renders live.
    fn host_window_in_spatial_space(&mut self, id: WindowSurfaceId) -> Result<(), PlatformError>;

    /// Requests a native pixel resolution resize on the underlying OS window (e.g. SetWindowPos / XDG configure).
    fn request_pixel_resize(&mut self, id: WindowSurfaceId, width_px: u32, height_px: u32) -> Result<(), PlatformError>;

    /// Brings the OS window to logical input focus so keyboard shortcuts and text entry route natively.
    fn activate_window_focus(&mut self, id: WindowSurfaceId) -> Result<(), PlatformError>;

    /// Restores the window to the primary 2D physical monitor (used on app exit or Native 2D Pop-Out fallback).
    fn set_native_2d_popout(&mut self, id: WindowSurfaceId, popped_out: bool) -> Result<(), PlatformError>;
}
```

#### Trait 3: `OsInputRouter` (3D Raycast UV $\rightarrow$ Native 2D Input Forwarding)
```rust
/// Normalized 2D hit point on a captured window surface: u, v in [0.0, 1.0].
#[derive(Debug, Clone, Copy)]
pub struct WindowSurfaceHit {
    pub window_id: WindowSurfaceId,
    pub u: f32,
    pub v: f32,
    pub pixel_x: i32,
    pub pixel_y: i32,
}

pub trait OsInputRouter: Send + Sync {
    /// Routes pointer motion to the mapped 2D coordinate of the target OS window (supporting native hover tooltips & drag).
    fn route_pointer_move(&mut self, hit: WindowSurfaceHit) -> Result<(), PlatformError>;

    /// Routes mouse button press/release (Left, Right, Middle, Back, Forward) at the mapped 2D coordinate.
    fn route_pointer_button(
        &mut self,
        hit: WindowSurfaceHit,
        button: MouseButton,
        pressed: bool,
    ) -> Result<(), PlatformError>;

    /// Routes smooth vertical/horizontal scroll wheel deltas at the mapped 2D coordinate.
    fn route_pointer_scroll(
        &mut self,
        hit: WindowSurfaceHit,
        delta_x: f32,
        delta_y: f32,
    ) -> Result<(), PlatformError>;

    /// Engages or disengages raw camera-orbit cursor lock (hiding OS cursor while orbiting the 3D camera).
    fn set_camera_orbit_cursor_lock(&mut self, locked: bool);
}
```

---

## 3. End-to-End Frame & Interaction Pipeline

```mermaid
sequenceDiagram
    autonumber
    participant Winit as winit Event Loop
    participant Input as spatial-input (Disambiguator)
    participant Cam as spatial-camera (Orbit & Panini Math)
    participant WM as spatial-wm (Window Manager)
    participant HAL as spatial-platform (Win32 / Linux)
    participant Perf as spatial-perf (LOD Governor)
    participant Render as spatial-renderer (wgpu)

    Winit->>Input: Raw Mouse / Keyboard Event
    alt Right-Click + Drag (>= 4px) or Camera Shortcut
        Input->>HAL: set_camera_orbit_cursor_lock(true)
        Input->>Cam: apply_orbit_delta(dx, dy)
    else Left-Click + Drag on 3D Window Grab Bar / Resize Handle
        Input->>Cam: unproject_screen_to_ray(mouse_xy)
        Input->>WM: update_window_pose_or_size(window_id, ray)
    else Pointer / Click / Scroll Inside 3D Window Client Area
        Input->>Cam: unproject_screen_to_ray(mouse_xy)
        Input->>WM: raycast_windows(ray) -> WindowSurfaceHit(id, u, v, px, py)
        Input->>WM: ensure_window_focused(id)
        Input->>HAL: route_pointer_*(hit)
    end

    Note over Winit,Render: Frame Tick (Damage-Driven or VSync)
    HAL->>WM: poll_window_events() (New windows, popups, closed windows)
    Cam->>Perf: current_frustum_and_projection()
    WM->>Perf: window_poses_and_focus_tiers()
    Perf->>HAL: set_capture_throttle(id, target_fps)
    HAL->>Render: acquire_latest_frame(id) -> Zero-Copy ExternalGpuTexture
    Render->>Render: Pass 1: Update Mipmaps (dirty textures only)
    Render->>Render: Pass 2: Render Skybox, SDF Glass Chrome & Window Quads (16x Aniso + CAS)
    Render->>Render: Pass 3: Apply Configurable Panini / Cylindrical Projection Pass
    Render->>Winit: Present Swapchain Frame
```

---

## 4. Threading & Concurrency Model

1. **Main UI & Render Thread (`spatial-app`):**
   - Owns the `winit` event loop, `spatial-input`, `spatial-camera`, `spatial-wm`, and `wgpu::Queue::submit`.
   - Never blocks on synchronous OS I/O or slow Win32 `SendMessage` calls.
2. **Free-Threaded Capture Worker Pool (`spatial-platform-*`):**
   - **On Windows:** `Direct3D11CaptureFramePool::CreateFreeThreaded` invokes `FrameArrived` callbacks on background thread-pool threads. Each callback copies or updates the shared DXGI keyed-mutex surface and atomically increments `frame_seq: AtomicU64`, waking the main event loop via `EventLoopProxy::send_event(SpatialEvent::FrameDirty(id))` if the main thread is idling.
   - **On Linux:** A dedicated `PipeWire` main-loop thread processes `on_process` stream callbacks, extracts `SPA_DATA_DmaBuf` file descriptors, and signals `FrameDirty(id)` to the render thread.
3. **Non-Blocking OS Command Thread (`spatial-platform-*`):**
   - Calls to `SetWindowPos`, `EnumWindows`, or process token inspection run on a dedicated background command worker communicating via lock-free `crossbeam_channel` queues so slow or hung third-party Windows applications can never stutter the 120 FPS 3D camera rotation!

---

## 5. Emergency Recovery & Fail-Safe Architecture

Because the Spatial Desktop repositions real OS windows onto a Virtual Display or off-screen coordinate area, **a crash or force-kill of our 3D engine must never strand the user's open windows off-screen**:
1. **Persistent Window Restoration Journal (`~/.local/share/spatial-desktop/active_windows.json`):** Every time an OS window is moved to the Virtual Display, its original `HWND` and original 2D desktop `RECT` are atomically logged.
2. **Panic Hook & Watchdog Companion:** A lightweight custom Rust `std::panic::set_hook` and a tiny 1 MB out-of-process watchdog guard immediately call `SetWindowPos` to restore all tracked `HWND`s back to the primary physical monitor if the 3D engine exits abnormally or the user presses the global panic chord (`Ctrl + Alt + Shift + Escape`).
