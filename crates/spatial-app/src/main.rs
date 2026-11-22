//! Spatial Desktop main application binary wiring camera, renderer, WM, input, and mock platform.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use spatial_camera::{OrbitCamera, ProjectionPreset};
use spatial_core::{
    CameraAutoReturnMode, GpuBackendPreference, MouseButton, OsInputRouter, OsWindowController,
    OsWindowLifecycleEvent, SpatialWindowPose, WindowCaptureProvider, WindowSurfaceId,
};
use spatial_input::{GestureConfig, InputDisambiguator, ModifiersState, PointerAction};
use spatial_platform_mock::MockPlatform;
use spatial_renderer::{RenderPanelInput, SpatialRenderer};
use spatial_wm::{DetailedPanelHit, LayoutPreset, PanelHitRegion, SpatialWindowManager};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton as WinitMouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState as WinitModifiers, PhysicalKey};
use winit::window::{Window, WindowAttributes, WindowId};

/// Orbit camera mouse sensitivity in radians per pixel.
const ORBIT_SENSITIVITY_RAD_PER_PX: f32 = 0.0028;
/// Window grab-bar drag sensitivity in radians per pixel.
const GRAB_SENSITIVITY_RAD_PER_PX: f32 = 0.0022;
/// Depth step per scroll wheel detent when `Alt + Scroll` is held.
const DEPTH_STEP_PER_SCROLL_M: f32 = 0.08;
/// Curvature step per scroll wheel detent when `Ctrl + Scroll` is held.
const CURVATURE_STEP_PER_SCROLL: f32 = 0.10;
/// Camera FOV step in degrees per scroll wheel detent when `Right-Hold + Scroll` or `Ctrl+Shift+Scroll` is used.
const FOV_STEP_PER_SCROLL_DEG: f32 = 5.0;

fn main() {
    let event_loop = EventLoop::new().expect("failed to create winit event loop");
    event_loop.set_control_flow(ControlFlow::Poll);

    let mut app = SpatialDesktopApp::default();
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
    platform: MockPlatform,
    last_frame_seqs: HashMap<WindowSurfaceId, u64>,
    last_throttled_fps: HashMap<WindowSurfaceId, u32>,
    popped_out_windows: Vec<WindowSurfaceId>,
    current_hover: Option<DetailedPanelHit>,
    grabbed_window: Option<WindowSurfaceId>,
    show_cas: bool,
    gentle_arc_mode: bool,
    invert_orbit_drag: bool,
    fps_ema: f32,
    frame_ms_ema: f32,
    start_instant: Instant,
    last_frame_instant: Instant,
    last_title_update: Instant,
}

impl AppRuntime {
    fn new(window: Arc<Window>) -> Self {
        let renderer = SpatialRenderer::new(&window, GpuBackendPreference::VulkanPrimaryWithDx12Fallback)
            .expect("failed to initialize wgpu SpatialRenderer");

        let camera = OrbitCamera::new();
        let mut wm = SpatialWindowManager::new();
        let mut platform = MockPlatform::new();
        // Keep idle mock waveform/cursor-blink redraws lightweight (10 FPS) while clicks/scrolls stay instant.
        platform.set_idle_animation_fps_cap(Some(10));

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
            let _ = platform.start_capture(win.metadata.id, fps);
            let _ = platform.host_window_in_spatial_space(win.metadata.id);
            last_throttled_fps.insert(win.metadata.id, fps);
        }

        println!("========================================================================");
        println!("Spatial Desktop — Core Engine (Phase 1-2 Mock Workspace)");
        println!(
            "  GPU Adapter  : {} ({:?})",
            renderer.adapter_name(),
            renderer.active_backend()
        );
        println!("  Windows      : {} mock windows loaded", wm.windows().len());
        println!("Controls:");
        println!("  [Right-Drag]       : Orbit camera (inverted by default; toggle with [I])");
        println!("  [Right-Click]      : Context quick menu trigger (<= 4 px release)");
        println!("  [Left-Click]       : Focus/click window client | Drag top bar | Click [X]");
        println!("  [Scroll]           : Window scroll | Alt Depth | Ctrl Curve | RMB/Ctrl+Shift FOV");
        println!("  [1 / 2 / 3]        : Rectilinear (68d) / Balanced (110d) / Wide Cockpit (150d)");
        println!("  [P / Q / E]        : Layout Cockpit 3-Slot / Side-by-Side 2-Slot / Free 3D Studio");
        println!("  [ [ / ] ]          : Cycle focused window backward / forward");
        println!("  [C] / [S] / [M]    : Toggle CAS / Curvature (1.0 vs 0.6) / Auto-Return mode");
        println!("  [N] / [Shift+N]    : Pop out focused window to 2D / Restore popped window to 3D");
        println!("  [I] / [R]          : Toggle Invert Right-Drag / Recenter camera ([Alt+Space])");
        println!("  [- / +] / [Esc]    : Adjust FOV / Exit");
        println!("========================================================================");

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
            show_cas: true,
            gentle_arc_mode: false,
            invert_orbit_drag: true,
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
        self.current_hover = self.wm.raycast(ray);
    }

    fn sync_platform_focus_and_throttles(&mut self) {
        let size = self.window.inner_size();
        let aspect = size.width.max(1) as f32 / size.height.max(1) as f32;
        let params = self.camera.projection_params(aspect);
        self.wm.update_focus_tiers(self.camera.yaw_rad(), params.hfov_rad);

        for win in self.wm.windows() {
            let id = win.metadata.id;
            let desired_fps = win.focus_tier.recommended_capture_fps();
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
                    let hovered = self
                        .current_hover
                        .map(|h| format!("{:?}", h.surface_hit.window_id))
                        .unwrap_or_else(|| "None".to_string());
                    println!(
                        "[QuickMenu] Triggered at ({:.1}, {:.1}) over window {}",
                        cursor[0], cursor[1], hovered
                    );
                }
                PointerAction::BeginOrbit => {
                    self.camera.set_dragging(true);
                    self.platform.set_camera_orbit_cursor_lock(true);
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

                            if hit.region == PanelHitRegion::CloseButton {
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
                            let _ = self.platform.activate_window_focus(win_id);
                        }
                        let _ = self.platform.route_pointer_button(hit.surface_hit, button, pressed);
                    }
                }
                PointerAction::PassScroll { delta_x, delta_y } => {
                    self.refresh_hover();
                    if let Some(hit) = self.current_hover {
                        let _ = self
                            .platform
                            .route_pointer_scroll(hit.surface_hit, delta_x, delta_y);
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
                PointerAction::BeginWindowGrab => {
                    self.refresh_hover();
                    if let Some(hit) = self.current_hover {
                        let win_id = hit.surface_hit.window_id;
                        self.grabbed_window = Some(win_id);
                        let size = self.window.inner_size();
                        let aspect = size.width.max(1) as f32 / size.height.max(1) as f32;
                        let hfov = self.camera.projection_params(aspect).hfov_rad;
                        self.wm.focus_window(win_id, self.camera.yaw_rad(), hfov);
                        let _ = self.platform.activate_window_focus(win_id);
                    }
                }
                PointerAction::UpdateWindowGrab { dx_px, dy_px } => {
                    if let Some(id) = self.grabbed_window {
                        self.wm.drag_window_spherical(
                            id,
                            dx_px * GRAB_SENSITIVITY_RAD_PER_PX,
                            -dy_px * GRAB_SENSITIVITY_RAD_PER_PX,
                        );
                    }
                }
                PointerAction::EndWindowGrab => {
                    self.grabbed_window = None;
                }
            }
        }
    }

    fn handle_key(&mut self, code: KeyCode, event_loop: &ActiveEventLoop) {
        let size = self.window.inner_size();
        let aspect = size.width.max(1) as f32 / size.height.max(1) as f32;
        let hfov = self.camera.projection_params(aspect).hfov_rad;
        let mods = self.input.modifiers();

        match code {
            KeyCode::Escape => {
                event_loop.exit();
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
                println!("[WM] Layout -> Free 3D");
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
                                "[WM] Window {:?} popped to Native 2D (press [N] again or [Shift+N] to restore to 3D)",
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
            KeyCode::KeyR => {
                self.camera.recenter();
                println!("[Camera] Recentered");
            }
            KeyCode::Space if mods.alt => {
                self.camera.recenter();
                println!("[Camera] Alt+Space Recentered");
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
            if let OsWindowLifecycleEvent::Closed(id) = ev {
                self.renderer.remove_window_texture(id);
                self.last_frame_seqs.remove(&id);
                self.last_throttled_fps.remove(&id);
                self.popped_out_windows.retain(|&p| p != id);
            }
            self.wm.apply_lifecycle_event(ev);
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

        if !self.input.is_orbiting() {
            self.refresh_hover();
        } else {
            self.current_hover = None;
        }

        let focused_id = self.wm.focused_id();
        let hovered_id = self.current_hover.map(|h| h.surface_hit.window_id);
        let panels: Vec<RenderPanelInput<'_>> = self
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

        let cursor_pose: Option<&SpatialWindowPose> = self
            .current_hover
            .and_then(|h| self.wm.get(h.surface_hit.window_id))
            .map(|w| &w.pose);

        match self.renderer.render_frame(
            &self.camera,
            &panels,
            self.current_hover.as_ref().map(|h| &h.surface_hit),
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
            "Spatial Desktop | {:.0} FPS ({:.1} ms) | {:?} | FOV {:.0}° | d={:.2} | CAS {} | Curve {:.2} | Focus: {}{}",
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

#[derive(Default)]
struct SpatialDesktopApp {
    runtime: Option<AppRuntime>,
}

impl ApplicationHandler for SpatialDesktopApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.runtime.is_some() {
            return;
        }
        let attrs = WindowAttributes::default()
            .with_title("Spatial Desktop — Initializing...")
            .with_inner_size(LogicalSize::new(1600.0, 960.0));
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create main window"),
        );
        self.runtime = Some(AppRuntime::new(window));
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
                        let can_grab = rt
                            .current_hover
                            .is_some_and(|h| h.region == PanelHitRegion::GrabBar);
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
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    rt.handle_key(code, event_loop);
                }
            }
            WindowEvent::RedrawRequested => {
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
            rt.renderer.shutdown();
        }
    }
}
