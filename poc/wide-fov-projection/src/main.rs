mod math;
mod mesh;
mod mockup;
mod renderer;

use std::sync::Arc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::math::{default_cockpit_panels, run_accuracy_benchmark, CameraState, PanelHit, PanelSpec};
use crate::renderer::{PanelRuntimeState, Renderer};

const CURVATURE_LEVELS: [f32; 3] = [0.0, 0.60, 1.0];
const PANINI_LEVELS: [f32; 4] = [0.0, 0.50, 0.75, 1.0];
const CAS_LEVELS: [f32; 3] = [0.0, 0.55, 0.90];

struct App {
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    cam: CameraState,
    panels: Vec<PanelSpec>,
    panel_states: Vec<PanelRuntimeState>,
    focused_idx: usize,
    curvature_step: usize,
    panini_step: usize,
    cas_step: usize,
    use_aniso_mips: bool,
    orbit_dragging: bool,
    cursor_pos: [f32; 2],
    last_hover_info: Option<(usize, PanelHit)>,
    last_frame: Instant,
    fps_timer: Instant,
    fps_frames: u32,
    current_fps: f32,
}

impl App {
    fn new() -> Self {
        let panels = default_cockpit_panels();
        let panel_states = (0..panels.len())
            .map(|i| PanelRuntimeState {
                hover_uv: None,
                click_uv: None,
                is_focused: i == 0,
            })
            .collect();

        let mut cam = CameraState::default();
        cam.apply_preset(120.0, PANINI_LEVELS[2]);
        cam.fov_deg = 120.0;
        cam.panini_d = PANINI_LEVELS[2];

        Self {
            window: None,
            renderer: None,
            cam,
            panels,
            panel_states,
            focused_idx: 0,
            curvature_step: 1,
            panini_step: 2,
            cas_step: 1,
            use_aniso_mips: true,
            orbit_dragging: false,
            cursor_pos: [720.0, 450.0],
            last_hover_info: None,
            last_frame: Instant::now(),
            fps_timer: Instant::now(),
            fps_frames: 0,
            current_fps: 0.0,
        }
    }

    fn curvature(&self) -> f32 {
        CURVATURE_LEVELS[self.curvature_step]
    }

    fn cas_strength(&self) -> f32 {
        CAS_LEVELS[self.cas_step]
    }

    fn update_hover(&mut self) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        if self.orbit_dragging {
            for state in &mut self.panel_states {
                state.hover_uv = None;
            }
            self.last_hover_info = None;
            return;
        }

        let (vw, vh) = renderer.viewport_size();
        let ray = self
            .cam
            .unproject_pixel_to_world_ray(self.cursor_pos[0], self.cursor_pos[1], vw, vh);
        let curv = self.curvature();

        let mut closest: Option<(usize, PanelHit)> = None;
        for (idx, panel) in self.panels.iter().enumerate() {
            if let Some(hit) = panel.intersect_ray(ray, curv) {
                if closest.map_or(true, |(_, best)| hit.distance < best.distance) {
                    closest = Some((idx, hit));
                }
            }
        }

        for (idx, state) in self.panel_states.iter_mut().enumerate() {
            state.hover_uv = match closest {
                Some((hit_idx, hit)) if hit_idx == idx => Some([hit.u, hit.v]),
                _ => None,
            };
            state.is_focused = idx == self.focused_idx;
        }
        self.last_hover_info = closest;
    }

    fn handle_left_click(&mut self) {
        self.update_hover();
        let Some((hit_idx, hit)) = self.last_hover_info else {
            return;
        };
        let Some(renderer) = &self.renderer else {
            return;
        };

        self.focused_idx = hit_idx;
        for (idx, state) in self.panel_states.iter_mut().enumerate() {
            state.is_focused = idx == hit_idx;
            if idx == hit_idx {
                state.click_uv = Some([hit.u, hit.v]);
            }
        }

        let panel = &self.panels[hit_idx];
        let (vw, vh) = renderer.viewport_size();
        let world_pt = panel.surface_point_world(hit.u, hit.v, self.curvature());
        let roundtrip_err_px = match self.cam.project_world_to_ndc(world_pt) {
            Some(ndc) => {
                let px = (ndc.x + 1.0) * 0.5 * vw;
                let py = (1.0 - ndc.y) * 0.5 * vh;
                ((px - self.cursor_pos[0]).powi(2) + (py - self.cursor_pos[1]).powi(2)).sqrt()
            }
            None => 0.0,
        };

        println!(
            "[Click] Panel=\"{}\" | UV=({:.4}, {:.4}) | TexPx=({:.1}, {:.1}) | ScreenRoundtripErr={:.4} px",
            panel.name, hit.u, hit.v, hit.pixel_x, hit.pixel_y, roundtrip_err_px
        );
    }

    fn update_window_title(&self) {
        let Some(window) = &self.window else {
            return;
        };
        let filter_lbl = if self.use_aniso_mips {
            "16x Aniso+Mips"
        } else {
            "Basic Bilinear"
        };
        let hover_lbl = match self.last_hover_info {
            Some((idx, hit)) => format!(
                "{} ({:.0}, {:.0})",
                self.panels[idx].name, hit.pixel_x, hit.pixel_y
            ),
            None => "Empty Space".to_string(),
        };
        let title = format!(
            "POC-02 | FOV: {:.0} deg | Panini d: {:.2} | Curv: {:.2} | CAS: {:.2} | {} | {:.0} FPS | Hover: {}",
            self.cam.fov_deg,
            self.cam.panini_d,
            self.curvature(),
            self.cas_strength(),
            filter_lbl,
            self.current_fps,
            hover_lbl
        );
        window.set_title(&title);
    }

    fn print_accuracy_report(&self) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        let (vw, vh) = renderer.viewport_size();
        let report =
            run_accuracy_benchmark(&self.cam, &self.panels, self.curvature(), vw, vh);
        println!(
            "[Bench] Tested {} pts at FOV={:.1} deg, d={:.2}, curv={:.2} -> mean_err={:.5} px, max_err={:.5} px",
            report.samples_tested,
            self.cam.fov_deg,
            self.cam.panini_d,
            self.curvature(),
            report.mean_error_px,
            report.max_error_px
        );
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("POC-02: Wide-FOV Projection & Text Readability Testbed")
            .with_inner_size(LogicalSize::new(1440.0, 900.0));
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));

        let size = window.inner_size();
        self.cam.aspect = size.width as f32 / size.height.max(1) as f32;
        let renderer = Renderer::new(window.clone(), &self.panels, self.curvature());

        println!("================================================================");
        println!("POC-02: Wide-FOV Projection & Text Readability Testbed");
        println!("GPU Adapter: {} ({})", renderer.adapter_name, renderer.backend_name);
        println!("Controls:");
        println!("  Right-Click + Drag : Orbit virtual camera");
        println!("  Left-Click         : Raycast hit-test & focus panel");
        println!("  Mouse Wheel / +/-  : Adjust horizontal FOV (75 - 155 deg)");
        println!("  [1] / [2] / [3]    : Presets (95 Focused / 120 Cockpit / 148 Wide)");
        println!("  [P] / [Q] / [E]    : Cycle or adjust Panini compression d (0.0..1.0)");
        println!("  [C]                : Cycle Panel Curvature (0.0 Flat / 0.60 / 1.00)");
        println!("  [F]                : Toggle 16x Anisotropic+Mips vs Basic Bilinear");
        println!("  [S]                : Cycle CAS text sharpening (0.00 / 0.55 / 0.90)");
        println!("  [T]                : Run analytical inverse-raycast accuracy test");
        println!("  [R] / [Space]      : Reset camera to center");
        println!("================================================================");

        self.window = Some(window);
        self.renderer = Some(renderer);
        self.print_accuracy_report();
        self.update_window_title();
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: DeviceId,
        event: DeviceEvent,
    ) {
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event {
            if self.orbit_dragging {
                self.cam.add_orbit_delta(dx as f32, dy as f32, 0.0022);
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(new_size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(new_size);
                }
                self.cam.aspect = new_size.width as f32 / new_size.height.max(1) as f32;
            }
            WindowEvent::Focused(false) => {
                if self.orbit_dragging {
                    self.orbit_dragging = false;
                    if let Some(window) = &self.window {
                        let _ = window.set_cursor_grab(CursorGrabMode::None);
                        window.set_cursor_visible(true);
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_pos = [position.x as f32, position.y as f32];
                if !self.orbit_dragging {
                    self.update_hover();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => match button {
                MouseButton::Right => {
                    let pressed = state == ElementState::Pressed;
                    self.orbit_dragging = pressed;
                    if let Some(window) = &self.window {
                        if pressed {
                            let _ = window
                                .set_cursor_grab(CursorGrabMode::Locked)
                                .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
                            window.set_cursor_visible(false);
                        } else {
                            let _ = window.set_cursor_grab(CursorGrabMode::None);
                            window.set_cursor_visible(true);
                        }
                    }
                    if !pressed {
                        self.update_hover();
                    }
                }
                MouseButton::Left if state == ElementState::Pressed => {
                    self.handle_left_click();
                }
                _ => {}
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let scroll = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y * 5.0,
                    MouseScrollDelta::PixelDelta(pos) => (pos.y as f32) * 0.08,
                };
                self.cam.adjust_fov(-scroll);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return;
                }
                if let PhysicalKey::Code(code) = event.physical_key {
                    match code {
                        KeyCode::Escape => event_loop.exit(),
                        KeyCode::KeyQ => self.cam.adjust_panini_d(-0.05),
                        KeyCode::KeyE => self.cam.adjust_panini_d(0.05),
                        KeyCode::Equal | KeyCode::NumpadAdd => self.cam.adjust_fov(-4.0),
                        KeyCode::Minus | KeyCode::NumpadSubtract => self.cam.adjust_fov(4.0),
                        _ if !event.repeat => match code {
                            KeyCode::Digit1 => {
                                self.cam.apply_preset(95.0, 0.25);
                                println!("[Preset 1] Focused Work Mode: FOV=95 deg, Panini d=0.25");
                            }
                            KeyCode::Digit2 => {
                                self.cam.apply_preset(120.0, 0.65);
                                println!("[Preset 2] Balanced Cockpit: FOV=120 deg, Panini d=0.65");
                            }
                            KeyCode::Digit3 => {
                                self.cam.apply_preset(148.0, 0.90);
                                println!("[Preset 3] Wide Overview: FOV=148 deg, Panini d=0.90");
                            }
                            KeyCode::KeyP => {
                                self.panini_step = (self.panini_step + 1) % PANINI_LEVELS.len();
                                let d = PANINI_LEVELS[self.panini_step];
                                self.cam.target_panini_d = d;
                                println!("[Panini] d = {d:.2}");
                            }
                            KeyCode::KeyC => {
                                self.curvature_step =
                                    (self.curvature_step + 1) % CURVATURE_LEVELS.len();
                                let curv = self.curvature();
                                if let Some(renderer) = &self.renderer {
                                    renderer.rebuild_panel_meshes(&self.panels, curv);
                                }
                                self.update_hover();
                                println!("[Curvature] k = {curv:.2}");
                            }
                            KeyCode::KeyF => {
                                self.use_aniso_mips = !self.use_aniso_mips;
                                println!(
                                    "[Filter] {}",
                                    if self.use_aniso_mips {
                                        "16x Anisotropic + Gamma-Correct Mipmaps"
                                    } else {
                                        "Basic Bilinear (Mip 0 only)"
                                    }
                                );
                            }
                            KeyCode::KeyS => {
                                self.cas_step = (self.cas_step + 1) % CAS_LEVELS.len();
                                println!("[CAS Sharpening] strength = {:.2}", self.cas_strength());
                            }
                            KeyCode::KeyT => self.print_accuracy_report(),
                            KeyCode::KeyR | KeyCode::Space => {
                                self.cam.reset_view();
                                println!("[Camera] Reset view to center (0, 0)");
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = (now - self.last_frame).as_secs_f32();
                self.last_frame = now;

                self.cam.update(dt);
                if !self.orbit_dragging {
                    self.update_hover();
                }

                self.fps_frames += 1;
                let elapsed = (now - self.fps_timer).as_secs_f32();
                if elapsed >= 0.20 {
                    self.current_fps = self.fps_frames as f32 / elapsed;
                    self.fps_frames = 0;
                    self.fps_timer = now;
                    self.update_window_title();
                }

                let curv_cas = self.cas_strength();
                let use_aniso = self.use_aniso_mips;
                if let Some(renderer) = &mut self.renderer {
                    renderer.render(&self.cam, curv_cas, use_aniso, &self.panels, &self.panel_states);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

fn main() {
    let event_loop = EventLoop::new().expect("Failed to create winit event loop");
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App::new();
    event_loop
        .run_app(&mut app)
        .expect("winit event loop exited with error");
}
