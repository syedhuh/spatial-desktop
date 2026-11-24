//! Spatial Desktop main application binary wiring camera, renderer, WM, input, and OS platform backends.

use std::collections::HashMap;
#[cfg(windows)]
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use spatial_camera::{OrbitCamera, ProjectionPreset};
use spatial_core::{
    CameraAutoReturnMode, CaptureError, ExternalGpuTexture, GpuBackendPreference, MouseButton,
    OsInputRouter, OsWindowController, OsWindowLifecycleEvent, PlatformError, SpatialWindowPose,
    TexturePixelFormat, WindowCaptureProvider, WindowFocusTier, WindowSurfaceHit,
    WindowSurfaceId,
};
use spatial_input::{GestureConfig, InputDisambiguator, ModifiersState, PointerAction};
use spatial_platform_mock::MockPlatform;
#[cfg(windows)]
use spatial_platform_windows::{
    collapse_to_primary_display, default_journal_path, disable_virtual_display,
    enable_virtual_display, extend_to_virtual_display, open_windows_start_menu,
    restore_all_from_journal, run_watchdog_until_parent_exits, GlobalHotkey, GlobalHotkeyPoller,
    InputRoutingPreference, ParkingPreference, WindowsPlatform, WindowsPlatformConfig,
};
use spatial_renderer::{RenderPanelInput, SpatialRenderer};
use spatial_ui::{DockAction, SpatialDock, DOCK_SURFACE_ID};
use spatial_wm::{
    intersect_panel, DetailedPanelHit, LayoutPreset, PanelHitRegion, SpatialWindowManager,
};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton as WinitMouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState as WinitModifiers, PhysicalKey};
#[cfg(windows)]
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Fullscreen, Window, WindowAttributes, WindowId};

/// Orbit camera mouse sensitivity in radians per pixel.
const ORBIT_SENSITIVITY_RAD_PER_PX: f32 = 0.0028;
/// Window grab-bar drag sensitivity in radians per pixel.
const GRAB_SENSITIVITY_RAD_PER_PX: f32 = 0.0022;
/// Window local tilt sensitivity in radians per pixel during `Shift + Grab-Bar Drag`.
const TILT_SENSITIVITY_RAD_PER_PX: f32 = 0.0030;
/// Window spatial resize sensitivity in meters per pixel during `Ctrl + Alt + Left-Drag`.
const RESIZE_SENSITIVITY_M_PER_PX: f32 = 0.0020;
/// Uniform scale factor per scroll detent during `Alt + Shift + Scroll`.
const RESIZE_SCROLL_STEP_FACTOR: f32 = 0.08;
/// Minimum interval (ms) between live OS `SetWindowPos` resize calls while dragging.
const OS_RESIZE_THROTTLE_MS: u64 = 60;
/// Window local yaw/pitch step in degrees per `Ctrl + Alt + Arrow` keypress.
const TILT_STEP_DEG: f32 = 5.0;
/// Depth step per scroll wheel detent when `Alt + Scroll` is held.
const DEPTH_STEP_PER_SCROLL_M: f32 = 0.08;
/// Curvature step per scroll wheel detent when `Ctrl + Scroll` is held.
const CURVATURE_STEP_PER_SCROLL: f32 = 0.10;
/// Camera FOV step in degrees per scroll wheel detent when `Right-Hold + Scroll` or `Ctrl+Shift+Scroll` is used.
const FOV_STEP_PER_SCROLL_DEG: f32 = 5.0;

#[derive(Debug, Clone)]
struct LaunchArgs {
    use_mock: bool,
    fullscreen: bool,
    backend: GpuBackendPreference,
    max_windows: usize,
    title_filter: Option<String>,
    #[cfg(windows)]
    parking: ParkingPreference,
    #[cfg(windows)]
    input_mode: InputRoutingPreference,
    #[cfg(windows)]
    auto_vdd: bool,
    #[cfg(windows)]
    no_auto_extend: bool,
    #[cfg(windows)]
    debug_input: bool,
    #[cfg(windows)]
    recover_only: bool,
    #[cfg(windows)]
    watchdog_pid: Option<u32>,
    #[cfg(windows)]
    watchdog_journal: Option<PathBuf>,
    #[cfg(windows)]
    watchdog_vdd_id: Option<String>,
    #[cfg(windows)]
    watchdog_collapse_display: bool,
}

impl Default for LaunchArgs {
    fn default() -> Self {
        let use_mock = cfg!(not(windows));
        Self {
            use_mock,
            fullscreen: !use_mock,
            backend: GpuBackendPreference::VulkanPrimaryWithDx12Fallback,
            max_windows: 6,
            title_filter: None,
            #[cfg(windows)]
            parking: ParkingPreference::Auto,
            #[cfg(windows)]
            input_mode: InputRoutingPreference::Auto,
            #[cfg(windows)]
            auto_vdd: false,
            #[cfg(windows)]
            no_auto_extend: false,
            #[cfg(windows)]
            debug_input: false,
            #[cfg(windows)]
            recover_only: false,
            #[cfg(windows)]
            watchdog_pid: None,
            #[cfg(windows)]
            watchdog_journal: None,
            #[cfg(windows)]
            watchdog_vdd_id: None,
            #[cfg(windows)]
            watchdog_collapse_display: false,
        }
    }
}

impl LaunchArgs {
    fn from_env() -> Self {
        let mut cfg = Self::default();
        let mut explicit_fullscreen: Option<bool> = None;
        let mut it = std::env::args().skip(1);
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--mock" => cfg.use_mock = true,
                "--windows" => cfg.use_mock = false,
                "--windowed" => explicit_fullscreen = Some(false),
                "--fullscreen" => explicit_fullscreen = Some(true),
                "--backend" => {
                    if let Some(val) = it.next() {
                        cfg.backend = match val.to_ascii_lowercase().as_str() {
                            "vulkan" | "vk" => GpuBackendPreference::VulkanOnly,
                            "dx12" | "d3d12" => GpuBackendPreference::Dx12Only,
                            _ => GpuBackendPreference::VulkanPrimaryWithDx12Fallback,
                        };
                    }
                }
                "--max-windows" => {
                    if let Some(val) = it.next() {
                        if let Ok(n) = val.parse::<usize>() {
                            cfg.max_windows = n.clamp(1, 16);
                        }
                    }
                }
                "--filter" | "--window" => {
                    if let Some(val) = it.next() {
                        cfg.title_filter = Some(val);
                    }
                }
                #[cfg(windows)]
                "--parking" => {
                    if let Some(val) = it.next() {
                        cfg.parking = match val.to_ascii_lowercase().as_str() {
                            "vdd" | "virtual" => ParkingPreference::VirtualDisplayOnly,
                            "offscreen" | "offviewport" => ParkingPreference::OffViewport,
                            "none" | "off" | "disabled" => ParkingPreference::Disabled,
                            _ => ParkingPreference::Auto,
                        };
                    }
                }
                #[cfg(windows)]
                "--input-mode" => {
                    if let Some(val) = it.next() {
                        cfg.input_mode = match val.to_ascii_lowercase().as_str() {
                            "post" | "postmessage" => InputRoutingPreference::PostMessageOnly,
                            "sendinput" | "send" => InputRoutingPreference::SendInputOnly,
                            _ => InputRoutingPreference::Auto,
                        };
                    }
                }
                #[cfg(windows)]
                "--auto-vdd" => {
                    cfg.auto_vdd = true;
                }
                #[cfg(windows)]
                "--no-auto-extend" => {
                    cfg.no_auto_extend = true;
                }
                #[cfg(windows)]
                "--debug-input" => {
                    cfg.debug_input = true;
                }
                #[cfg(windows)]
                "--recover" => {
                    cfg.recover_only = true;
                }
                #[cfg(windows)]
                "--watchdog-pid" => {
                    if let Some(val) = it.next() {
                        if let Ok(pid) = val.parse::<u32>() {
                            cfg.watchdog_pid = Some(pid);
                        }
                    }
                }
                #[cfg(windows)]
                "--journal" => {
                    if let Some(val) = it.next() {
                        cfg.watchdog_journal = Some(PathBuf::from(val));
                    }
                }
                #[cfg(windows)]
                "--watchdog-vdd-id" => {
                    if let Some(val) = it.next() {
                        cfg.watchdog_vdd_id = Some(val);
                    }
                }
                #[cfg(windows)]
                "--watchdog-collapse-display" => {
                    cfg.watchdog_collapse_display = true;
                }
                _ => {}
            }
        }
        cfg.fullscreen = explicit_fullscreen.unwrap_or(!cfg.use_mock);
        cfg
    }
}

enum ActivePlatform {
    Mock(MockPlatform),
    #[cfg(windows)]
    Windows(WindowsPlatform),
}

impl ActivePlatform {
    fn mode_badge(&self) -> &'static str {
        match self {
            Self::Mock(_) => "MOCK",
            #[cfg(windows)]
            Self::Windows(_) => "WIN-LIVE",
        }
    }

    #[cfg(windows)]
    fn is_windows_live(&self) -> bool {
        matches!(self, Self::Windows(_))
    }

    #[cfg(windows)]
    fn is_parking_active(&self) -> bool {
        match self {
            Self::Mock(_) => false,
            Self::Windows(p) => p.is_parking_active(),
        }
    }

    #[cfg(windows)]
    fn forward_fallback_key(
        &mut self,
        id: WindowSurfaceId,
        vk: u16,
        scancode: u16,
        pressed: bool,
        text: Option<&str>,
    ) {
        if let Self::Windows(p) = self {
            p.forward_fallback_key(id, vk, scancode, pressed, text);
        }
    }

    fn tick_elapsed(&mut self) {
        if let Self::Mock(mock) = self {
            mock.tick_elapsed();
        }
    }
}

impl WindowCaptureProvider for ActivePlatform {
    fn start_capture(&mut self, id: WindowSurfaceId, target_fps: u32) -> Result<(), CaptureError> {
        match self {
            Self::Mock(p) => p.start_capture(id, target_fps),
            #[cfg(windows)]
            Self::Windows(p) => p.start_capture(id, target_fps),
        }
    }

    fn set_capture_throttle(
        &mut self,
        id: WindowSurfaceId,
        target_fps: u32,
    ) -> Result<(), CaptureError> {
        match self {
            Self::Mock(p) => p.set_capture_throttle(id, target_fps),
            #[cfg(windows)]
            Self::Windows(p) => p.set_capture_throttle(id, target_fps),
        }
    }

    fn acquire_latest_frame(
        &mut self,
        id: WindowSurfaceId,
        last_seq: u64,
    ) -> Result<Option<ExternalGpuTexture>, CaptureError> {
        match self {
            Self::Mock(p) => p.acquire_latest_frame(id, last_seq),
            #[cfg(windows)]
            Self::Windows(p) => p.acquire_latest_frame(id, last_seq),
        }
    }

    fn stop_capture(&mut self, id: WindowSurfaceId) {
        match self {
            Self::Mock(p) => p.stop_capture(id),
            #[cfg(windows)]
            Self::Windows(p) => p.stop_capture(id),
        }
    }
}

impl OsWindowController for ActivePlatform {
    fn poll_window_events(&mut self) -> Vec<OsWindowLifecycleEvent> {
        match self {
            Self::Mock(p) => p.poll_window_events(),
            #[cfg(windows)]
            Self::Windows(p) => p.poll_window_events(),
        }
    }

    fn host_window_in_spatial_space(&mut self, id: WindowSurfaceId) -> Result<(), PlatformError> {
        match self {
            Self::Mock(p) => p.host_window_in_spatial_space(id),
            #[cfg(windows)]
            Self::Windows(p) => p.host_window_in_spatial_space(id),
        }
    }

    fn request_pixel_resize(
        &mut self,
        id: WindowSurfaceId,
        width_px: u32,
        height_px: u32,
    ) -> Result<(), PlatformError> {
        match self {
            Self::Mock(p) => p.request_pixel_resize(id, width_px, height_px),
            #[cfg(windows)]
            Self::Windows(p) => p.request_pixel_resize(id, width_px, height_px),
        }
    }

    fn activate_window_focus(&mut self, id: WindowSurfaceId) -> Result<(), PlatformError> {
        match self {
            Self::Mock(p) => p.activate_window_focus(id),
            #[cfg(windows)]
            Self::Windows(p) => p.activate_window_focus(id),
        }
    }

    fn set_native_2d_popout(
        &mut self,
        id: WindowSurfaceId,
        popped_out: bool,
    ) -> Result<(), PlatformError> {
        match self {
            Self::Mock(p) => p.set_native_2d_popout(id, popped_out),
            #[cfg(windows)]
            Self::Windows(p) => p.set_native_2d_popout(id, popped_out),
        }
    }
}

impl OsInputRouter for ActivePlatform {
    fn route_pointer_move(&mut self, hit: WindowSurfaceHit) -> Result<(), PlatformError> {
        match self {
            Self::Mock(p) => p.route_pointer_move(hit),
            #[cfg(windows)]
            Self::Windows(p) => p.route_pointer_move(hit),
        }
    }

    fn route_pointer_button(
        &mut self,
        hit: WindowSurfaceHit,
        button: MouseButton,
        pressed: bool,
    ) -> Result<(), PlatformError> {
        match self {
            Self::Mock(p) => p.route_pointer_button(hit, button, pressed),
            #[cfg(windows)]
            Self::Windows(p) => p.route_pointer_button(hit, button, pressed),
        }
    }

    fn route_pointer_scroll(
        &mut self,
        hit: WindowSurfaceHit,
        delta_x: f32,
        delta_y: f32,
    ) -> Result<(), PlatformError> {
        match self {
            Self::Mock(p) => p.route_pointer_scroll(hit, delta_x, delta_y),
            #[cfg(windows)]
            Self::Windows(p) => p.route_pointer_scroll(hit, delta_x, delta_y),
        }
    }

    fn set_camera_orbit_cursor_lock(&mut self, locked: bool) {
        match self {
            Self::Mock(p) => p.set_camera_orbit_cursor_lock(locked),
            #[cfg(windows)]
            Self::Windows(p) => p.set_camera_orbit_cursor_lock(locked),
        }
    }
}

#[cfg(windows)]
fn extract_native_hwnd(window: &Window) -> Option<isize> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(windows)]
fn spawn_watchdog_if_active(
    platform: &WindowsPlatform,
    auto_vdd_id: Option<&str>,
    auto_extended_display: bool,
) {
    if !platform.is_parking_active() && auto_vdd_id.is_none() && !auto_extended_display {
        return;
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if let Ok(exe) = std::env::current_exe() {
        let pid = std::process::id().to_string();
        let journal = platform.journal_path().to_string_lossy().into_owned();
        let mut cmd_args = vec![
            "--watchdog-pid".to_string(),
            pid,
            "--journal".to_string(),
            journal,
        ];
        if let Some(vdd_id) = auto_vdd_id {
            cmd_args.push("--watchdog-vdd-id".to_string());
            cmd_args.push(vdd_id.to_string());
        }
        if auto_extended_display {
            cmd_args.push("--watchdog-collapse-display".to_string());
        }
        if let Err(err) = std::process::Command::new(exe)
            .args(&cmd_args)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
        {
            eprintln!("[spatial-app] Warning: could not spawn recovery watchdog: {err}");
        }
    }
}

fn build_platform(
    args: &LaunchArgs,
    window: &Window,
    renderer: &SpatialRenderer,
    #[cfg(windows)] auto_vdd_id: Option<&str>,
    #[cfg(windows)] auto_extended_display: bool,
) -> ActivePlatform {
    #[cfg(windows)]
    if !args.use_mock {
        let cfg = WindowsPlatformConfig {
            adapter_vendor_id: renderer.adapter_vendor_id(),
            adapter_device_id: renderer.adapter_device_id(),
            exclude_hwnd: extract_native_hwnd(window),
            title_filter: args.title_filter.clone(),
            max_windows: args.max_windows,
            parking_preference: args.parking,
            input_preference: args.input_mode,
            debug_input: args.debug_input,
            journal_path: None,
        };
        match WindowsPlatform::new(cfg) {
            Ok(win_platform) => {
                spawn_watchdog_if_active(&win_platform, auto_vdd_id, auto_extended_display);
                return ActivePlatform::Windows(win_platform);
            }
            Err(err) => {
                eprintln!("[spatial-app] WindowsPlatform init failed ({err}); falling back to MockPlatform");
            }
        }
    }
    #[cfg(not(windows))]
    let _ = (args, window, renderer);

    let mut mock = MockPlatform::new();
    // Keep idle mock waveform/cursor-blink redraws lightweight (10 FPS) while clicks/scrolls stay instant.
    mock.set_idle_animation_fps_cap(Some(10));
    ActivePlatform::Mock(mock)
}

fn main() {
    let args = LaunchArgs::from_env();

    #[cfg(windows)]
    {
        if let Some(parent_pid) = args.watchdog_pid {
            let journal = args.watchdog_journal.unwrap_or_else(default_journal_path);
            let _ = run_watchdog_until_parent_exits(parent_pid, &journal);
            if args.watchdog_collapse_display {
                let _ = collapse_to_primary_display();
            }
            if let Some(ref vdd_id) = args.watchdog_vdd_id {
                let _ = disable_virtual_display(vdd_id);
            }
            return;
        }
        if args.recover_only {
            let journal = args.watchdog_journal.unwrap_or_else(default_journal_path);
            let count = restore_all_from_journal(&journal);
            println!("[spatial-app] Recovered {count} window(s) from {}", journal.display());
            return;
        }
    }

    #[cfg(windows)]
    let auto_enabled_vdd = if args.auto_vdd && !args.use_mock {
        match enable_virtual_display() {
            Ok(id) => {
                println!("[VDD] Auto-enabled Virtual Display Driver ({id})");
                Some(id)
            }
            Err(err) => {
                eprintln!("[VDD] Warning: auto-enable failed ({err}); continuing without --auto-vdd");
                None
            }
        }
    } else {
        None
    };

    #[cfg(windows)]
    let auto_extended_display = if !args.use_mock
        && !args.no_auto_extend
        && matches!(
            args.parking,
            ParkingPreference::Auto | ParkingPreference::VirtualDisplayOnly
        ) {
        match extend_to_virtual_display() {
            Ok(true) => {
                println!(
                    "[VDD] Auto-extended Windows display to Virtual Display Monitor 2 (will collapse on exit)"
                );
                true
            }
            Ok(false) => false,
            Err(err) => {
                eprintln!("[VDD] Warning: auto-extend failed ({err}); continuing");
                false
            }
        }
    } else {
        false
    };

    let event_loop = EventLoop::new().expect("failed to create winit event loop");
    event_loop.set_control_flow(ControlFlow::Poll);

    let mut app = SpatialDesktopApp {
        args,
        runtime: None,
        #[cfg(windows)]
        auto_enabled_vdd,
        #[cfg(windows)]
        auto_extended_display,
    };
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("[spatial-app] event loop error: {err}");
    }
}

struct AppRuntime {
    window: Arc<Window>,
    renderer: SpatialRenderer,
    camera: OrbitCamera,
    wm: SpatialWindowManager,
    input: InputDisambiguator,
    platform: ActivePlatform,
    last_frame_seqs: HashMap<WindowSurfaceId, u64>,
    last_throttled_fps: HashMap<WindowSurfaceId, u32>,
    popped_out_windows: Vec<WindowSurfaceId>,
    current_hover: Option<DetailedPanelHit>,
    grabbed_window: Option<WindowSurfaceId>,
    pending_os_resize: Option<(WindowSurfaceId, [u32; 2])>,
    last_os_resize_sent: Instant,
    dock: SpatialDock,
    dock_visible: bool,
    dock_hover_uv: Option<(f32, f32)>,
    show_cas: bool,
    gentle_arc_mode: bool,
    invert_orbit_drag: bool,
    #[cfg(windows)]
    debug_input: bool,
    #[cfg(windows)]
    pending_wgc_click_check: Option<(WindowSurfaceId, u64, Instant)>,
    #[cfg(windows)]
    fallback_kb_passthrough: bool,
    #[cfg(windows)]
    own_hwnd: Option<isize>,
    #[cfg(windows)]
    hotkey_poller: GlobalHotkeyPoller,
    fps_ema: f32,
    frame_ms_ema: f32,
    start_instant: Instant,
    last_frame_instant: Instant,
    last_title_update: Instant,
}

impl AppRuntime {
    fn new(
        window: Arc<Window>,
        args: &LaunchArgs,
        #[cfg(windows)] auto_vdd_id: Option<&str>,
        #[cfg(windows)] auto_extended_display: bool,
    ) -> Self {
        let renderer = SpatialRenderer::new(&window, args.backend)
            .expect("failed to initialize wgpu SpatialRenderer");

        let camera = OrbitCamera::new();
        let mut wm = SpatialWindowManager::new();
        let mut platform = build_platform(
            args,
            &window,
            &renderer,
            #[cfg(windows)]
            auto_vdd_id,
            #[cfg(windows)]
            auto_extended_display,
        );

        for ev in platform.poll_window_events() {
            wm.apply_lifecycle_event(ev);
        }
        wm.apply_layout_preset(LayoutPreset::Cockpit3Slot);

        let initial_aspect = {
            let size = window.inner_size();
            size.width.max(1) as f32 / size.height.max(1) as f32
        };
        let params = camera.projection_params(initial_aspect);
        wm.update_focus_tiers(camera.yaw_rad(), params.hfov_rad);

        let mut last_throttled_fps = HashMap::new();
        for win in wm.windows() {
            let fps = win.focus_tier.recommended_capture_fps();
            if let Err(err) = platform.start_capture(win.metadata.id, fps) {
                eprintln!(
                    "[spatial-app] Warning: skipping capture for '{}' ({err})",
                    win.metadata.title
                );
            }
            let _ = platform.host_window_in_spatial_space(win.metadata.id);
            last_throttled_fps.insert(win.metadata.id, fps);
        }

        println!("========================================================================");
        println!(
            "Spatial Desktop — {} Mode (P4-03 Live Input + P4-02 Parking + P4-01 WGC)",
            platform.mode_badge()
        );
        println!(
            "  GPU Adapter  : {} ({:?})",
            renderer.adapter_name(),
            renderer.active_backend()
        );
        #[cfg(windows)]
        if let ActivePlatform::Windows(ref win_p) = platform {
            println!("  Parking      : {}", win_p.parking_summary());
            println!("  Input Router : {}", win_p.input_routing_summary());
            println!("  Journal      : {}", win_p.journal_path().display());
        }
        println!(
            "  Windows      : {} window(s) (CLI: --windows | --mock | --windowed | --auto-vdd | --debug-input | --parking auto|vdd|offscreen|none)",
            wm.windows().len()
        );
        for (i, w) in wm.windows().iter().enumerate() {
            let badge = if w.metadata.requires_2d_fallback {
                " [PROTECTED/2D]"
            } else {
                ""
            };
            println!(
                "    [{}] '{}' ({}x{}, {}){}",
                i + 1,
                w.metadata.title,
                w.metadata.pixel_size[0],
                w.metadata.pixel_size[1],
                w.metadata.app_identifier,
                badge
            );
        }
        println!("Controls:");
        println!("  [Right-Drag]           : Orbit camera (inverted by default; toggle with [Ctrl+Alt+I])");
        println!("  [Right-Click]          : Route right-click to live window (or quick menu on empty space)");
        println!("  [Left-Click]           : Full live app interaction (including tabs & close buttons)");
        println!("  [Alt + Left-Drag]      : Move | [Alt+Shift] Rotate | [Ctrl+Alt] Resize (restores on exit)");
        println!("  [Scroll]               : Hover scroll | Alt Depth | Ctrl Curve | Alt+Shift Scale | RMB FOV");
        println!("  [Ctrl+Alt+1 / 2 / 3]   : Rectilinear (68d) / Balanced (110d) / Wide Cockpit (150d)");
        println!("  [Ctrl+Alt+P / Q / E]   : Layout Cockpit 3-Slot / Side-by-Side 2-Slot / Free 3D Studio");
        println!("  [Ctrl+Alt+Arrows / 0]  : Rotate window (±5 deg) / Reset tilt | [Backspace] Reset size");
        println!("  [Ctrl+Alt+[ / ]]       : Cycle focused window backward / forward");
        println!("  [Ctrl+Alt+C / S / M]   : Toggle CAS / Curvature (1.0 vs 0.6) / Auto-Return mode");
        println!("  [Ctrl+Alt+N / Shift+N] : Pop out focused window to 2D / Restore popped window to 3D");
        println!("  [Ctrl+Alt+F / W / D]   : Toggle Fullscreen | Start Menu | Toggle 3D Dock");
        println!("  [Ctrl+Alt+I / R]       : Toggle Invert Right-Drag / Recenter camera ([Ctrl+Alt+Space])");
        println!("  [Ctrl+Alt+- / +]       : Adjust FOV ([Ctrl+Alt+F11] fallback key mode)");
        println!("  [Ctrl+Alt+Esc / F12]   : Clean Exit (restores windows + auto-vdd if enabled)");
        println!("========================================================================");

        #[cfg(windows)]
        let own_hwnd = extract_native_hwnd(&window);
        let now = Instant::now();
        let runtime = Self {
            window,
            renderer,
            camera,
            wm,
            input: InputDisambiguator::new(GestureConfig::default()),
            platform,
            last_frame_seqs: HashMap::new(),
            last_throttled_fps,
            popped_out_windows: Vec::new(),
            current_hover: None,
            grabbed_window: None,
            pending_os_resize: None,
            last_os_resize_sent: now,
            dock: SpatialDock::new(),
            dock_visible: true,
            dock_hover_uv: None,
            show_cas: true,
            gentle_arc_mode: false,
            invert_orbit_drag: true,
            #[cfg(windows)]
            debug_input: args.debug_input,
            #[cfg(windows)]
            pending_wgc_click_check: None,
            #[cfg(windows)]
            fallback_kb_passthrough: false,
            #[cfg(windows)]
            own_hwnd,
            #[cfg(windows)]
            hotkey_poller: GlobalHotkeyPoller::new(),
            fps_ema: 60.0,
            frame_ms_ema: 16.7,
            start_instant: now,
            last_frame_instant: now,
            last_title_update: now,
        };
        runtime.refresh_title();
        runtime
    }

    fn refresh_hover(&mut self) {
        let size = self.window.inner_size();
        let w = size.width.max(1) as f32;
        let h = size.height.max(1) as f32;
        let [cx, cy] = self.input.cursor_pos();
        let ray = self.camera.screen_to_ray(cx, cy, w, h);

        if self.dock_visible {
            let dock_pose = self.dock.pose(self.camera.yaw_rad());
            if let Some((_, hit)) =
                intersect_panel(DOCK_SURFACE_ID, &dock_pose, self.dock.pixel_size(), ray)
            {
                let uv = (hit.surface_hit.u, hit.surface_hit.v);
                self.dock_hover_uv = Some(uv);
                self.dock.set_hovered_uv(Some(uv));
                self.current_hover = None;
                return;
            }
        }
        self.dock_hover_uv = None;
        self.dock.set_hovered_uv(None);
        self.current_hover = self.wm.raycast(ray);
    }

    fn execute_dock_action(&mut self, action: DockAction, event_loop: &ActiveEventLoop) {
        match action {
            DockAction::OpenStartMenu => {
                #[cfg(windows)]
                {
                    open_windows_start_menu(self.own_hwnd);
                    println!("[Dock] Opened Windows Start Menu");
                }
                #[cfg(not(windows))]
                println!("[Dock] Start Menu is Windows-only");
            }
            DockAction::LaunchApp { label, target } => {
                launch_quick_app(label, target);
            }
            DockAction::SetCockpitLayout => {
                self.wm.apply_layout_preset(LayoutPreset::Cockpit3Slot);
                println!("[Dock] Layout -> Cockpit 3-Slot");
            }
            DockAction::SetSideBySideLayout => {
                self.wm.apply_layout_preset(LayoutPreset::SideBySide2Slot);
                println!("[Dock] Layout -> Side-by-Side 2-Slot");
            }
            DockAction::SetFree3dLayout => {
                self.wm.apply_layout_preset(LayoutPreset::Free3d);
                println!("[Dock] Layout -> Free 3D");
            }
            DockAction::RecenterCamera => {
                self.camera.recenter();
                println!("[Dock] Camera recentered");
            }
            DockAction::ToggleFullscreen => {
                if self.window.fullscreen().is_some() {
                    self.window.set_fullscreen(None);
                    println!("[Dock] Mode -> Windowed");
                } else {
                    self.window
                        .set_fullscreen(Some(Fullscreen::Borderless(None)));
                    println!("[Dock] Mode -> Borderless Fullscreen");
                }
            }
            DockAction::CleanExit => {
                println!("[Dock] Clean exit requested — restoring hosted windows...");
                event_loop.exit();
            }
        }
    }

    fn sync_platform_focus_and_throttles(&mut self) {
        let size = self.window.inner_size();
        let aspect = size.width.max(1) as f32 / size.height.max(1) as f32;
        let params = self.camera.projection_params(aspect);
        self.wm.update_focus_tiers(self.camera.yaw_rad(), params.hfov_rad);

        let hovered_id = self.current_hover.map(|h| h.surface_hit.window_id);
        for win in self.wm.windows() {
            let id = win.metadata.id;
            let desired_fps = if Some(id) == hovered_id
                && win.focus_tier == WindowFocusTier::PeripheralVisible
            {
                60
            } else if win.focus_tier == WindowFocusTier::PeripheralVisible {
                win.focus_tier.recommended_capture_fps().max(30)
            } else {
                win.focus_tier.recommended_capture_fps()
            };
            if self.last_throttled_fps.get(&id).copied() != Some(desired_fps) {
                let _ = self.platform.set_capture_throttle(id, desired_fps);
                self.last_throttled_fps.insert(id, desired_fps);
            }
        }
    }

    fn handle_pointer_actions(&mut self, actions: Vec<PointerAction>) {
        for action in actions {
            match action {
                PointerAction::None => {}
                PointerAction::OpenQuickMenu { cursor } => {
                    self.refresh_hover();
                    let routed_native_right_click = {
                        #[cfg(windows)]
                        {
                            matches!(self.platform, ActivePlatform::Windows(_))
                                && self.current_hover.is_some_and(|h| {
                                    h.region == PanelHitRegion::ClientArea
                                        || h.region == PanelHitRegion::ResizeEdge
                                })
                        }
                        #[cfg(not(windows))]
                        {
                            false
                        }
                    };
                    if routed_native_right_click {
                        if let Some(hit) = self.current_hover {
                            let size = self.window.inner_size();
                            let aspect = size.width.max(1) as f32 / size.height.max(1) as f32;
                            let hfov = self.camera.projection_params(aspect).hfov_rad;
                            let win_id = hit.surface_hit.window_id;
                            self.wm.focus_window(win_id, self.camera.yaw_rad(), hfov);
                            let _ = self.platform.activate_window_focus(win_id);
                            let _ = self.platform.route_pointer_button(
                                hit.surface_hit,
                                MouseButton::Right,
                                true,
                            );
                            let _ = self.platform.route_pointer_button(
                                hit.surface_hit,
                                MouseButton::Right,
                                false,
                            );
                        }
                    } else {
                        let hovered = self
                            .current_hover
                            .map(|h| format!("{:?}", h.surface_hit.window_id))
                            .unwrap_or_else(|| "None".to_string());
                        println!(
                            "[QuickMenu] Triggered at ({:.1}, {:.1}) over window {}",
                            cursor[0], cursor[1], hovered
                        );
                    }
                }
                PointerAction::BeginOrbit => {
                    self.camera.set_dragging(true);
                    self.platform.set_camera_orbit_cursor_lock(true);
                    self.window.set_cursor_visible(false);
                }
                PointerAction::UpdateOrbit { dx_px, dy_px } => {
                    let sign = if self.invert_orbit_drag { -1.0 } else { 1.0 };
                    self.camera.apply_orbit_delta(
                        dx_px * sign,
                        dy_px * sign,
                        ORBIT_SENSITIVITY_RAD_PER_PX,
                    );
                }
                PointerAction::EndOrbit => {
                    self.camera.set_dragging(false);
                    self.platform.set_camera_orbit_cursor_lock(false);
                    self.window.set_cursor_visible(true);
                }
                PointerAction::PassMove => {
                    self.refresh_hover();
                    if let Some(hit) = self.current_hover {
                        let _ = self.platform.route_pointer_move(hit.surface_hit);
                    }
                }
                PointerAction::PassButton { button, pressed } => {
                    self.refresh_hover();
                    if let Some(hit) = self.current_hover {
                        if pressed && button == MouseButton::Left {
                            let size = self.window.inner_size();
                            let aspect = size.width.max(1) as f32 / size.height.max(1) as f32;
                            let hfov = self.camera.projection_params(aspect).hfov_rad;
                            let win_id = hit.surface_hit.window_id;

                            if hit.region == PanelHitRegion::CloseButton
                                && !self.platform.is_windows_live()
                            {
                                self.wm.close_window(win_id);
                                let _ = self.platform.stop_capture(win_id);
                                self.renderer.remove_window_texture(win_id);
                                self.last_frame_seqs.remove(&win_id);
                                self.last_throttled_fps.remove(&win_id);
                                self.popped_out_windows.retain(|&id| id != win_id);
                                self.current_hover = None;
                                println!("[WM] Closed window {:?}", win_id);
                                continue;
                            }

                            self.wm.focus_window(win_id, self.camera.yaw_rad(), hfov);
                            if let Err(err) = self.platform.activate_window_focus(win_id) {
                                eprintln!("[Input] activate_window_focus({win_id:?}) error: {err}");
                            }
                        }
                        if let Err(err) = self
                            .platform
                            .route_pointer_button(hit.surface_hit, button, pressed)
                        {
                            eprintln!("[Input] route_pointer_button({win_id:?}) error: {err}", win_id = hit.surface_hit.window_id);
                        }
                        #[cfg(windows)]
                        if !pressed && self.debug_input {
                            let win_id = hit.surface_hit.window_id;
                            let seq = self.last_frame_seqs.get(&win_id).copied().unwrap_or(0);
                            self.pending_wgc_click_check = Some((win_id, seq, Instant::now()));
                        }
                    }
                }
                PointerAction::PassScroll { delta_x, delta_y } => {
                    self.refresh_hover();
                    if let Some(hit) = self.current_hover {
                        if let Err(err) = self
                            .platform
                            .route_pointer_scroll(hit.surface_hit, delta_x, delta_y)
                        {
                            eprintln!("[Input] route_pointer_scroll({win_id:?}) error: {err}", win_id = hit.surface_hit.window_id);
                        }
                    }
                }
                PointerAction::AdjustDepth { delta_steps } => {
                    self.refresh_hover();
                    if let Some(id) = self
                        .current_hover
                        .map(|h| h.surface_hit.window_id)
                        .or_else(|| self.wm.focused_id())
                    {
                        self.wm
                            .adjust_window_depth(id, -delta_steps * DEPTH_STEP_PER_SCROLL_M);
                    }
                }
                PointerAction::AdjustCurvature { delta_steps } => {
                    self.refresh_hover();
                    if let Some(id) = self
                        .current_hover
                        .map(|h| h.surface_hit.window_id)
                        .or_else(|| self.wm.focused_id())
                    {
                        self.wm
                            .adjust_window_curvature(id, delta_steps * CURVATURE_STEP_PER_SCROLL);
                    }
                }
                PointerAction::AdjustFov { delta_steps } => {
                    self.camera
                        .adjust_fov_deg(-delta_steps * FOV_STEP_PER_SCROLL_DEG);
                }
                PointerAction::AdjustWindowSize { delta_steps } => {
                    self.refresh_hover();
                    if let Some(id) = self
                        .current_hover
                        .map(|h| h.surface_hit.window_id)
                        .or_else(|| self.wm.focused_id())
                    {
                        let factor = (1.0 + delta_steps * RESIZE_SCROLL_STEP_FACTOR).clamp(0.75, 1.30);
                        if let Some((_, [w, h])) = self.wm.scale_window_uniform(id, factor) {
                            let _ = self.platform.request_pixel_resize(id, w, h);
                            self.last_os_resize_sent = Instant::now();
                        }
                    }
                }
                PointerAction::BeginWindowGrab => {
                    self.refresh_hover();
                    if let Some(hit) = self.current_hover {
                        let win_id = hit.surface_hit.window_id;
                        self.grabbed_window = Some(win_id);
                        let size = self.window.inner_size();
                        let aspect = size.width.max(1) as f32 / size.height.max(1) as f32;
                        let hfov = self.camera.projection_params(aspect).hfov_rad;
                        self.wm.focus_window(win_id, self.camera.yaw_rad(), hfov);
                    }
                }
                PointerAction::UpdateWindowGrab { dx_px, dy_px } => {
                    if let Some(id) = self.grabbed_window {
                        let mods = self.input.modifiers();
                        if mods.ctrl {
                            if let Some((_, [w, h])) = self.wm.resize_window_m(
                                id,
                                dx_px * RESIZE_SENSITIVITY_M_PER_PX,
                                dy_px * RESIZE_SENSITIVITY_M_PER_PX,
                            ) {
                                if self.last_os_resize_sent.elapsed()
                                    >= std::time::Duration::from_millis(OS_RESIZE_THROTTLE_MS)
                                {
                                    let _ = self.platform.request_pixel_resize(id, w, h);
                                    self.pending_os_resize = None;
                                    self.last_os_resize_sent = Instant::now();
                                } else {
                                    self.pending_os_resize = Some((id, [w, h]));
                                }
                            }
                        } else if mods.shift {
                            self.wm.adjust_window_tilt(
                                id,
                                -dx_px * TILT_SENSITIVITY_RAD_PER_PX,
                                dy_px * TILT_SENSITIVITY_RAD_PER_PX,
                            );
                        } else {
                            self.wm.drag_window_spherical(
                                id,
                                dx_px * GRAB_SENSITIVITY_RAD_PER_PX,
                                -dy_px * GRAB_SENSITIVITY_RAD_PER_PX,
                            );
                        }
                    }
                }
                PointerAction::EndWindowGrab => {
                    if let Some((id, [w, h])) = self.pending_os_resize.take() {
                        let _ = self.platform.request_pixel_resize(id, w, h);
                        self.last_os_resize_sent = Instant::now();
                    }
                    self.grabbed_window = None;
                }
            }
        }
    }

    fn poll_global_hotkeys(&mut self, event_loop: &ActiveEventLoop) -> bool {
        #[cfg(windows)]
        {
            if !self.platform.is_windows_live() {
                return false;
            }
            let (mods, events) = self.hotkey_poller.poll(self.own_hwnd);
            self.input.set_modifiers(ModifiersState {
                alt: mods.alt,
                ctrl: mods.ctrl,
                shift: mods.shift,
            });

            for ev in events {
                let code = match ev.hotkey {
                    GlobalHotkey::Exit => KeyCode::Escape,
                    GlobalHotkey::ToggleFullscreen => KeyCode::KeyF,
                    GlobalHotkey::OpenStartMenu => KeyCode::KeyW,
                    GlobalHotkey::ToggleDock => KeyCode::KeyD,
                    GlobalHotkey::ToggleFallbackKeyboard => KeyCode::F11,
                    GlobalHotkey::PresetRectilinear => KeyCode::Digit1,
                    GlobalHotkey::PresetBalancedPanini => KeyCode::Digit2,
                    GlobalHotkey::PresetWideCockpit => KeyCode::Digit3,
                    GlobalHotkey::LayoutCockpit => KeyCode::KeyP,
                    GlobalHotkey::LayoutSideBySide => KeyCode::KeyQ,
                    GlobalHotkey::LayoutFree3d => KeyCode::KeyE,
                    GlobalHotkey::TiltLeft => KeyCode::ArrowLeft,
                    GlobalHotkey::TiltRight => KeyCode::ArrowRight,
                    GlobalHotkey::TiltUp => KeyCode::ArrowUp,
                    GlobalHotkey::TiltDown => KeyCode::ArrowDown,
                    GlobalHotkey::ResetTilt => KeyCode::Digit0,
                    GlobalHotkey::ResetWindowSize => KeyCode::Backspace,
                    GlobalHotkey::ToggleCas => KeyCode::KeyC,
                    GlobalHotkey::ToggleCurvature => KeyCode::KeyS,
                    GlobalHotkey::CycleAutoReturn => KeyCode::KeyM,
                    GlobalHotkey::FocusPrev => KeyCode::BracketLeft,
                    GlobalHotkey::FocusNext => KeyCode::BracketRight,
                    GlobalHotkey::PopOutToggle => KeyCode::KeyN,
                    GlobalHotkey::ToggleInvertOrbit => KeyCode::KeyI,
                    GlobalHotkey::Recenter => KeyCode::KeyR,
                    GlobalHotkey::FovIncrease => KeyCode::Equal,
                    GlobalHotkey::FovDecrease => KeyCode::Minus,
                };
                self.handle_key_with_mods(
                    code,
                    ModifiersState {
                        ctrl: true,
                        alt: true,
                        shift: ev.shift,
                    },
                    event_loop,
                );
                if ev.hotkey == GlobalHotkey::Exit {
                    return true;
                }
            }
        }
        #[cfg(not(windows))]
        let _ = event_loop;
        false
    }

    fn handle_key_with_mods(
        &mut self,
        code: KeyCode,
        mods: ModifiersState,
        event_loop: &ActiveEventLoop,
    ) {
        let size = self.window.inner_size();
        let aspect = size.width.max(1) as f32 / size.height.max(1) as f32;
        let hfov = self.camera.projection_params(aspect).hfov_rad;

        // Keep Alt+Space as a quick one-hand camera recenter shortcut.
        if mods.alt && !mods.ctrl && code == KeyCode::Space {
            self.camera.recenter();
            println!("[Camera] Alt+Space Recentered");
            return;
        }

        // Gate all Spatial Desktop keyboard controls behind Ctrl+Alt so typing into focused
        // live windows never accidentally triggers cockpit shortcuts.
        if !(mods.ctrl && mods.alt) {
            return;
        }

        match code {
            KeyCode::Escape | KeyCode::F12 => {
                println!("[App] Clean exit requested — shutting down and restoring hosted windows...");
                event_loop.exit();
            }
            KeyCode::KeyF => {
                if self.window.fullscreen().is_some() {
                    self.window.set_fullscreen(None);
                    println!("[Window] Mode -> Windowed");
                } else {
                    self.window
                        .set_fullscreen(Some(Fullscreen::Borderless(None)));
                    println!("[Window] Mode -> Borderless Fullscreen");
                }
            }
            #[cfg(windows)]
            KeyCode::KeyW => {
                open_windows_start_menu(self.own_hwnd);
                println!("[Shell] Opened Windows Start Menu");
            }
            KeyCode::KeyD => {
                self.dock_visible = !self.dock_visible;
                if !self.dock_visible {
                    self.dock_hover_uv = None;
                    self.dock.set_hovered_uv(None);
                }
                println!(
                    "[Dock] 3D Quick Launcher -> {}",
                    if self.dock_visible { "VISIBLE" } else { "HIDDEN" }
                );
            }
            #[cfg(windows)]
            KeyCode::F11 => {
                if self.platform.is_windows_live() {
                    self.fallback_kb_passthrough = !self.fallback_kb_passthrough;
                    println!(
                        "[Input] Fallback PostMessage keyboard passthrough -> {}",
                        if self.fallback_kb_passthrough { "ON" } else { "OFF" }
                    );
                }
            }
            KeyCode::Digit1 => {
                self.camera.apply_preset(ProjectionPreset::Rectilinear);
                println!("[Camera] Preset -> Rectilinear (68 deg, d=0.00)");
            }
            KeyCode::Digit2 => {
                self.camera.apply_preset(ProjectionPreset::BalancedPanini);
                println!("[Camera] Preset -> Balanced Panini (110 deg, d=0.75)");
            }
            KeyCode::Digit3 => {
                self.camera.apply_preset(ProjectionPreset::WideCockpitPanini);
                println!("[Camera] Preset -> Wide Cockpit Panini (150 deg, d=1.00)");
            }
            KeyCode::KeyP => {
                self.wm.apply_layout_preset(LayoutPreset::Cockpit3Slot);
                println!("[WM] Layout -> Cockpit 3-Slot (-52 / 0 / +52 deg)");
            }
            KeyCode::KeyQ => {
                self.wm.apply_layout_preset(LayoutPreset::SideBySide2Slot);
                println!("[WM] Layout -> Side-by-Side 2-Slot (-28 / +28 deg)");
            }
            KeyCode::KeyE => {
                self.wm.apply_layout_preset(LayoutPreset::Free3d);
                println!("[WM] Layout -> Free 3D (Aligned)");
            }
            KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::ArrowUp | KeyCode::ArrowDown => {
                self.refresh_hover();
                if let Some(id) = self
                    .current_hover
                    .map(|h| h.surface_hit.window_id)
                    .or_else(|| self.wm.focused_id())
                {
                    let step = TILT_STEP_DEG.to_radians();
                    let (d_yaw, d_pitch) = match code {
                        KeyCode::ArrowLeft => (step, 0.0),
                        KeyCode::ArrowRight => (-step, 0.0),
                        KeyCode::ArrowUp => (0.0, -step),
                        KeyCode::ArrowDown => (0.0, step),
                        _ => (0.0, 0.0),
                    };
                    if let Some((yaw_rad, pitch_rad)) =
                        self.wm.adjust_window_tilt(id, d_yaw, d_pitch)
                    {
                        println!(
                            "[WM] Tilt {:?} -> yaw {:.1} deg, pitch {:.1} deg",
                            id,
                            yaw_rad.to_degrees(),
                            pitch_rad.to_degrees()
                        );
                    }
                }
            }
            KeyCode::Digit0 => {
                self.refresh_hover();
                if let Some(id) = self
                    .current_hover
                    .map(|h| h.surface_hit.window_id)
                    .or_else(|| self.wm.focused_id())
                {
                    if self.wm.reset_window_tilt(id) {
                        println!("[WM] Reset tilt -> {:?} (0.0 deg)", id);
                    }
                }
            }
            KeyCode::Backspace => {
                self.refresh_hover();
                if let Some(id) = self
                    .current_hover
                    .map(|h| h.surface_hit.window_id)
                    .or_else(|| self.wm.focused_id())
                {
                    if let Some((_, [orig_w, orig_h])) = self.wm.reset_window_size(id) {
                        let _ = self.platform.request_pixel_resize(id, orig_w, orig_h);
                        self.last_os_resize_sent = Instant::now();
                        println!("[WM] Reset spatial size -> {:?} ({}x{})", id, orig_w, orig_h);
                    }
                }
            }
            KeyCode::KeyC => {
                self.show_cas = !self.show_cas;
                println!("[Renderer] CAS sharpening -> {}", if self.show_cas { "ON" } else { "OFF" });
            }
            KeyCode::KeyS => {
                self.gentle_arc_mode = !self.gentle_arc_mode;
                let k = if self.gentle_arc_mode { 0.60 } else { 1.00 };
                self.wm.set_global_curvature(k);
                println!("[WM] Global Curvature -> {:.2}", k);
            }
            KeyCode::KeyM => {
                let next = match self.camera.auto_return_mode() {
                    CameraAutoReturnMode::Persistent => CameraAutoReturnMode::ElasticTether,
                    CameraAutoReturnMode::ElasticTether => {
                        CameraAutoReturnMode::TimeoutReturn { delay_secs: 2.5 }
                    }
                    CameraAutoReturnMode::TimeoutReturn { .. } => CameraAutoReturnMode::Persistent,
                };
                self.camera.set_auto_return_mode(next);
                println!("[Camera] Auto-Return -> {next:?}");
            }
            KeyCode::BracketLeft => {
                if let Some(id) = self.wm.cycle_focus(-1, self.camera.yaw_rad(), hfov) {
                    let _ = self.platform.activate_window_focus(id);
                    println!("[WM] Focused -> {:?}", id);
                }
            }
            KeyCode::BracketRight => {
                if let Some(id) = self.wm.cycle_focus(1, self.camera.yaw_rad(), hfov) {
                    let _ = self.platform.activate_window_focus(id);
                    println!("[WM] Focused -> {:?}", id);
                }
            }
            KeyCode::KeyN => {
                if mods.shift {
                    let to_restore = std::mem::take(&mut self.popped_out_windows);
                    let mut last_restored = None;
                    for id in to_restore {
                        if self.wm.toggle_native_2d_popout(id) == Some(false) {
                            let _ = self.platform.set_native_2d_popout(id, false);
                            last_restored = Some(id);
                        }
                    }
                    if let Some(id) = last_restored {
                        self.wm.focus_window(id, self.camera.yaw_rad(), hfov);
                        let _ = self.platform.activate_window_focus(id);
                        println!("[WM] Restored popped-out windows back into 3D (focused {:?})", id);
                    }
                } else if let Some(id) = self.wm.focused_id() {
                    if let Some(popped) = self.wm.toggle_native_2d_popout(id) {
                        let _ = self.platform.set_native_2d_popout(id, popped);
                        if popped {
                            self.popped_out_windows.push(id);
                            println!(
                                "[WM] Window {:?} popped to Native 2D (press [Ctrl+Alt+N] again or [Ctrl+Alt+Shift+N] to restore to 3D)",
                                id
                            );
                        }
                    }
                } else if let Some(id) = self.popped_out_windows.pop() {
                    if self.wm.toggle_native_2d_popout(id) == Some(false) {
                        let _ = self.platform.set_native_2d_popout(id, false);
                        self.wm.focus_window(id, self.camera.yaw_rad(), hfov);
                        let _ = self.platform.activate_window_focus(id);
                        println!("[WM] Restored window {:?} from Native 2D back into 3D", id);
                    }
                } else if let Some(id) = self.wm.cycle_focus(1, self.camera.yaw_rad(), hfov) {
                    let _ = self.platform.activate_window_focus(id);
                    println!("[WM] Focused -> {:?}", id);
                }
            }
            KeyCode::KeyI => {
                self.invert_orbit_drag = !self.invert_orbit_drag;
                println!(
                    "[Input] Invert Right-Drag Orbit -> {}",
                    if self.invert_orbit_drag { "ON" } else { "OFF" }
                );
            }
            KeyCode::KeyR | KeyCode::Space => {
                self.camera.recenter();
                println!("[Camera] Recentered");
            }
            KeyCode::Equal | KeyCode::NumpadAdd => {
                self.camera.adjust_fov_deg(5.0);
            }
            KeyCode::Minus | KeyCode::NumpadSubtract => {
                self.camera.adjust_fov_deg(-5.0);
            }
            _ => {}
        }
    }

    fn render_tick(&mut self) {
        let now = Instant::now();
        let raw_dt = now.duration_since(self.last_frame_instant).as_secs_f32();
        let dt = raw_dt.min(0.1);
        self.last_frame_instant = now;

        if raw_dt > 1e-4 {
            let inst_ms = raw_dt * 1000.0;
            let inst_fps = (1.0 / raw_dt).min(1000.0);
            self.frame_ms_ema = self.frame_ms_ema * 0.90 + inst_ms * 0.10;
            self.fps_ema = self.fps_ema * 0.90 + inst_fps * 0.10;
        }

        self.camera.update(dt);
        self.platform.tick_elapsed();

        for ev in self.platform.poll_window_events() {
            match ev {
                OsWindowLifecycleEvent::Closed(id) => {
                    self.renderer.remove_window_texture(id);
                    self.last_frame_seqs.remove(&id);
                    self.last_throttled_fps.remove(&id);
                    self.popped_out_windows.retain(|&p| p != id);
                    self.wm.apply_lifecycle_event(OsWindowLifecycleEvent::Closed(id));
                }
                OsWindowLifecycleEvent::Created(meta) => {
                    let id = meta.id;
                    self.wm
                        .apply_lifecycle_event(OsWindowLifecycleEvent::Created(meta));
                    if self.wm.layout_preset() != LayoutPreset::Free3d {
                        self.wm.apply_layout_preset(self.wm.layout_preset());
                    }
                    self.sync_platform_focus_and_throttles();
                    if let Some(win) = self.wm.get(id) {
                        let fps = win.focus_tier.recommended_capture_fps();
                        let _ = self.platform.start_capture(id, fps);
                        let _ = self.platform.host_window_in_spatial_space(id);
                        self.last_throttled_fps.insert(id, fps);
                    }
                }
                other => {
                    self.wm.apply_lifecycle_event(other);
                }
            }
        }

        self.sync_platform_focus_and_throttles();

        // Sync dirty/updated frames only when `frame_seq` advances.
        let active_ids: Vec<WindowSurfaceId> = self
            .wm
            .windows()
            .iter()
            .filter(|w| w.focus_tier.is_rendered_in_3d())
            .map(|w| w.metadata.id)
            .collect();

        for id in active_ids {
            let last_seq = self.last_frame_seqs.get(&id).copied().unwrap_or(0);
            if let Ok(Some(frame)) = self.platform.acquire_latest_frame(id, last_seq) {
                let seq = match &frame {
                    spatial_core::ExternalGpuTexture::MockRgba8 { frame_seq, .. }
                    | spatial_core::ExternalGpuTexture::WindowsDxgiShared { frame_seq, .. } => {
                        *frame_seq
                    }
                };
                self.renderer.sync_window_texture(id, &frame);
                self.last_frame_seqs.insert(id, seq);
            }
        }

        #[cfg(windows)]
        if let Some((cid, seq_before, clicked_at)) = self.pending_wgc_click_check {
            if clicked_at.elapsed() >= std::time::Duration::from_millis(300) {
                self.pending_wgc_click_check = None;
                let seq_after = self.last_frame_seqs.get(&cid).copied().unwrap_or(0);
                let title = self
                    .wm
                    .get(cid)
                    .map(|w| w.metadata.title.as_str())
                    .unwrap_or("Unknown");
                println!(
                    "[Debug-WGC] Click repaint check for '{}' ({:?}): frame_seq {} -> {} (+{})",
                    title,
                    cid,
                    seq_before,
                    seq_after,
                    seq_after.saturating_sub(seq_before)
                );
            }
        }

        if !self.input.is_orbiting() {
            self.refresh_hover();
        } else {
            self.current_hover = None;
            self.dock_hover_uv = None;
        }

        let layout_idx = match self.wm.layout_preset() {
            LayoutPreset::Cockpit3Slot => 0,
            LayoutPreset::SideBySide2Slot => 1,
            LayoutPreset::Free3d => 2,
        };
        self.dock.set_active_layout(layout_idx);

        if self.dock_visible {
            if let Some((pixels, dw, dh, seq)) = self.dock.render_if_dirty() {
                self.renderer.sync_window_texture(
                    DOCK_SURFACE_ID,
                    &ExternalGpuTexture::MockRgba8 {
                        width: dw,
                        height: dh,
                        format: TexturePixelFormat::Rgba8UnormSrgb,
                        frame_seq: seq,
                        pixels,
                    },
                );
            }
        }

        let dock_pose = self.dock.pose(self.camera.yaw_rad());
        let focused_id = self.wm.focused_id();
        let hovered_id = self.current_hover.map(|h| h.surface_hit.window_id);
        let mut panels: Vec<RenderPanelInput<'_>> = self
            .wm
            .windows()
            .iter()
            .map(|w| RenderPanelInput {
                id: w.metadata.id,
                pose: &w.pose,
                focus_tier: w.focus_tier,
                hovered: hovered_id == Some(w.metadata.id),
                focused: focused_id == Some(w.metadata.id),
                cas_strength: w.cas_strength,
            })
            .collect();

        if self.dock_visible {
            panels.push(RenderPanelInput {
                id: DOCK_SURFACE_ID,
                pose: &dock_pose,
                focus_tier: WindowFocusTier::FocusedPrimary,
                hovered: self.dock_hover_uv.is_some(),
                focused: true,
                cas_strength: 0.20,
            });
        }

        let dock_hit_for_cursor = if self.dock_visible {
            self.dock_hover_uv.map(|(u, v)| {
                WindowSurfaceHit::from_uv(DOCK_SURFACE_ID, u, v, self.dock.pixel_size(), 1.06)
            })
        } else {
            None
        };

        let (cursor_hit_ref, cursor_pose): (Option<&WindowSurfaceHit>, Option<&SpatialWindowPose>) =
            if let Some(ref dh) = dock_hit_for_cursor {
                (Some(dh), Some(&dock_pose))
            } else {
                let pose = self
                    .current_hover
                    .and_then(|h| self.wm.get(h.surface_hit.window_id))
                    .map(|w| &w.pose);
                (self.current_hover.as_ref().map(|h| &h.surface_hit), pose)
            };

        match self.renderer.render_frame(
            &self.camera,
            &panels,
            cursor_hit_ref,
            cursor_pose,
            self.show_cas,
        ) {
            Ok(()) => {}
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                let sz = self.window.inner_size();
                self.renderer.resize(sz.width, sz.height);
            }
            Err(wgpu::SurfaceError::Timeout) => {}
            Err(wgpu::SurfaceError::OutOfMemory) => {
                eprintln!("[Renderer] OutOfMemory surface error");
            }
        }

        if now.duration_since(self.last_title_update).as_secs_f32() >= 0.15 {
            self.last_title_update = now;
            self.refresh_title();
        }
    }

    fn refresh_title(&self) {
        let focused_title = self
            .wm
            .focused_id()
            .and_then(|id| self.wm.get(id))
            .map(|w| w.metadata.title.as_str())
            .unwrap_or("None");
        let _uptime = self.start_instant.elapsed().as_secs();
        let pop_suffix = if self.popped_out_windows.is_empty() {
            String::new()
        } else {
            format!(" | Popped2D: {}", self.popped_out_windows.len())
        };
        self.window.set_title(&format!(
            "Spatial Desktop [{}] | {:.0} FPS ({:.1} ms) | {:?} | FOV {:.0}° | d={:.2} | CAS {} | Curve {:.2} | Focus: {}{}",
            self.platform.mode_badge(),
            self.fps_ema,
            self.frame_ms_ema,
            self.renderer.active_backend(),
            self.camera.fov_deg(),
            self.camera.panini_d(),
            if self.show_cas { "ON" } else { "OFF" },
            self.wm.global_curvature(),
            focused_title,
            pop_suffix
        ));
    }
}

#[cfg(windows)]
fn launch_quick_app(label: &str, target: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if let Err(err) = std::process::Command::new("cmd")
        .args(["/C", "start", "", target])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        eprintln!("[Dock] Failed to launch '{label}' ({target}): {err}");
    } else {
        println!("[Dock] Launched '{label}' ({target})");
    }
}

#[cfg(not(windows))]
fn launch_quick_app(label: &str, target: &str) {
    println!("[Dock] Quick launch '{label}' ({target})");
}

struct SpatialDesktopApp {
    args: LaunchArgs,
    runtime: Option<AppRuntime>,
    #[cfg(windows)]
    auto_enabled_vdd: Option<String>,
    #[cfg(windows)]
    auto_extended_display: bool,
}

#[cfg(windows)]
fn keycode_to_win32_vk(code: KeyCode) -> Option<(u16, u16)> {
    let vk: u16 = match code {
        KeyCode::Backspace => 0x08,
        KeyCode::Tab => 0x09,
        KeyCode::Enter | KeyCode::NumpadEnter => 0x0D,
        KeyCode::Space => 0x20,
        KeyCode::Escape => 0x1B,
        KeyCode::Delete => 0x2E,
        KeyCode::Home => 0x24,
        KeyCode::End => 0x23,
        KeyCode::PageUp => 0x21,
        KeyCode::PageDown => 0x22,
        KeyCode::ArrowLeft => 0x25,
        KeyCode::ArrowUp => 0x26,
        KeyCode::ArrowRight => 0x27,
        KeyCode::ArrowDown => 0x28,
        KeyCode::Digit0 => 0x30,
        KeyCode::Digit1 => 0x31,
        KeyCode::Digit2 => 0x32,
        KeyCode::Digit3 => 0x33,
        KeyCode::Digit4 => 0x34,
        KeyCode::Digit5 => 0x35,
        KeyCode::Digit6 => 0x36,
        KeyCode::Digit7 => 0x37,
        KeyCode::Digit8 => 0x38,
        KeyCode::Digit9 => 0x39,
        KeyCode::KeyA => 0x41,
        KeyCode::KeyB => 0x42,
        KeyCode::KeyC => 0x43,
        KeyCode::KeyD => 0x44,
        KeyCode::KeyE => 0x45,
        KeyCode::KeyF => 0x46,
        KeyCode::KeyG => 0x47,
        KeyCode::KeyH => 0x48,
        KeyCode::KeyI => 0x49,
        KeyCode::KeyJ => 0x4A,
        KeyCode::KeyK => 0x4B,
        KeyCode::KeyL => 0x4C,
        KeyCode::KeyM => 0x4D,
        KeyCode::KeyN => 0x4E,
        KeyCode::KeyO => 0x4F,
        KeyCode::KeyP => 0x50,
        KeyCode::KeyQ => 0x51,
        KeyCode::KeyR => 0x52,
        KeyCode::KeyS => 0x53,
        KeyCode::KeyT => 0x54,
        KeyCode::KeyU => 0x55,
        KeyCode::KeyV => 0x56,
        KeyCode::KeyW => 0x57,
        KeyCode::KeyX => 0x58,
        KeyCode::KeyY => 0x59,
        KeyCode::KeyZ => 0x5A,
        _ => return None,
    };
    Some((vk, 0))
}

impl ApplicationHandler for SpatialDesktopApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.runtime.is_some() {
            return;
        }
        let mut attrs = WindowAttributes::default()
            .with_title("Spatial Desktop — Initializing...")
            .with_inner_size(LogicalSize::new(1600.0, 960.0));
        if self.args.fullscreen {
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create main window"),
        );
        self.runtime = Some(AppRuntime::new(
            window,
            &self.args,
            #[cfg(windows)]
            self.auto_enabled_vdd.as_deref(),
            #[cfg(windows)]
            self.auto_extended_display,
        ));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = self.runtime.as_mut() else {
            return;
        };

        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(new_size) => {
                rt.renderer.resize(new_size.width, new_size.height);
            }
            WindowEvent::ModifiersChanged(mods) => {
                let state: WinitModifiers = mods.state();
                rt.input.set_modifiers(ModifiersState {
                    alt: state.alt_key(),
                    ctrl: state.control_key(),
                    shift: state.shift_key(),
                });
            }
            WindowEvent::CursorMoved { position, .. } => {
                let actions = rt
                    .input
                    .on_pointer_move([position.x as f32, position.y as f32]);
                rt.handle_pointer_actions(actions);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                let pos = rt.input.cursor_pos();
                let actions = match button {
                    WinitMouseButton::Right => rt.input.on_right_button(pressed, pos),
                    WinitMouseButton::Left => {
                        rt.refresh_hover();
                        if rt.dock_visible {
                            if let Some((u, v)) = rt.dock_hover_uv {
                                if pressed {
                                    if let Some((_, action)) = rt.dock.hit_test(u, v) {
                                        rt.execute_dock_action(action, event_loop);
                                    }
                                }
                                return;
                            }
                        }
                        let mods = rt.input.modifiers();
                        let can_grab = if rt.platform.is_windows_live() {
                            rt.current_hover.is_some() && mods.alt
                        } else {
                            rt.current_hover
                                .is_some_and(|h| h.region == PanelHitRegion::GrabBar || mods.alt)
                        };
                        rt.input.on_left_button(pressed, can_grab, pos)
                    }
                    WinitMouseButton::Middle => {
                        rt.input.on_middle_or_side_button(MouseButton::Middle, pressed)
                    }
                    WinitMouseButton::Back => {
                        rt.input.on_middle_or_side_button(MouseButton::Back, pressed)
                    }
                    WinitMouseButton::Forward => {
                        rt.input.on_middle_or_side_button(MouseButton::Forward, pressed)
                    }
                    _ => Vec::new(),
                };
                rt.handle_pointer_actions(actions);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x, y),
                    MouseScrollDelta::PixelDelta(pos) => {
                        (pos.x as f32 / 32.0, pos.y as f32 / 32.0)
                    }
                };
                let action = rt.input.on_scroll(dx, dy);
                rt.handle_pointer_actions(vec![action]);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    let pressed = event.state == ElementState::Pressed;
                    #[cfg(windows)]
                    if rt.platform.is_windows_live() {
                        let mods = rt.input.modifiers();
                        if rt.fallback_kb_passthrough
                            && !rt.platform.is_parking_active()
                            && !(mods.ctrl && mods.alt)
                        {
                            if let Some(focused_id) = rt.wm.focused_id() {
                                if let Some((vk, scancode)) = keycode_to_win32_vk(code) {
                                    let txt = event.text.as_ref().map(|t| t.as_str());
                                    rt.platform.forward_fallback_key(
                                        focused_id,
                                        vk,
                                        scancode,
                                        pressed,
                                        txt,
                                    );
                                }
                            }
                        }
                        return;
                    }
                    if pressed {
                        let mods = rt.input.modifiers();
                        rt.handle_key_with_mods(code, mods, event_loop);
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                if rt.poll_global_hotkeys(event_loop) {
                    return;
                }
                rt.render_tick();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(rt) = self.runtime.as_ref() {
            rt.window.request_redraw();
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(rt) = self.runtime.take() {
            let AppRuntime {
                window,
                renderer,
                platform,
                ..
            } = rt;
            window.set_cursor_visible(true);
            // Release all imported Vulkan/DX12 shared resources before WGC drops NT handles.
            renderer.shutdown();
            drop(platform);
        }
        #[cfg(windows)]
        if self.auto_extended_display {
            if let Err(err) = collapse_to_primary_display() {
                eprintln!("[VDD] Warning: could not collapse Virtual Display ({err})");
            } else {
                println!("[VDD] Collapsed back to Primary Display (PC screen only)");
            }
            self.auto_extended_display = false;
        }
        #[cfg(windows)]
        if let Some(vdd_id) = self.auto_enabled_vdd.take() {
            if let Err(err) = disable_virtual_display(&vdd_id) {
                eprintln!("[VDD] Warning: could not auto-disable Virtual Display ({err})");
            } else {
                println!("[VDD] Auto-disabled Virtual Display Driver ({vdd_id})");
            }
        }
    }
}
