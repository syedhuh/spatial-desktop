mod benchmark;
mod capture;
mod interop;
mod renderer;
mod window_enum;

use std::sync::Arc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use crate::benchmark::{BenchmarkTracker, FrameSample};
use crate::capture::{close_nt_handle, CaptureUpdate, D3d11SharedCapture};
use crate::interop::{
    create_wgpu_context, import_shared_texture, select_present_mode, BackendChoice, SharedGpuSync,
    WgpuContext,
};
use crate::renderer::Renderer;
use crate::window_enum::{enumerate_capturable_windows, select_window, CapturedWindowInfo};

struct CliArgs {
    backend: BackendChoice,
    window_query: Option<String>,
    list_windows: bool,
    benchmark_frames: Option<usize>,
    vsync: bool,
}

fn parse_cli() -> Result<CliArgs, String> {
    let mut args = CliArgs {
        backend: BackendChoice::Dx12,
        window_query: None,
        list_windows: false,
        benchmark_frames: None,
        vsync: true,
    };

    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--backend" | "-b" => {
                let val = it
                    .next()
                    .ok_or_else(|| "--backend requires 'dx12' or 'vulkan'".to_string())?;
                args.backend = match val.to_ascii_lowercase().as_str() {
                    "dx12" | "d3d12" => BackendChoice::Dx12,
                    "vulkan" | "vk" => BackendChoice::Vulkan,
                    other => return Err(format!("Unsupported backend '{other}'. Use dx12 or vulkan.")),
                };
            }
            "--window" | "-w" => {
                let val = it
                    .next()
                    .ok_or_else(|| "--window requires a title substring".to_string())?;
                args.window_query = Some(val);
            }
            "--list-windows" | "-l" => {
                args.list_windows = true;
            }
            "--benchmark" | "-n" => {
                let val = it
                    .next()
                    .ok_or_else(|| "--benchmark requires a frame count (e.g. 1000)".to_string())?;
                let count: usize = val
                    .parse()
                    .map_err(|_| format!("Invalid --benchmark frame count '{val}'"))?;
                args.benchmark_frames = Some(count.max(1));
            }
            "--no-vsync" => {
                args.vsync = false;
            }
            "--help" | "-h" => {
                print_help();
                std::process::exit(0);
            }
            other => return Err(format!("Unknown argument '{other}'. Run with --help for usage.")),
        }
    }

    Ok(args)
}

fn print_help() {
    println!(
        "POC-01: Zero-Copy WGC -> wgpu (DX12 vs. Vulkan) Texture Benchmark\n\
         Usage: poc-wgc-zero-copy.exe [OPTIONS]\n\n\
         Options:\n\
           --backend <dx12|vulkan>   Select wgpu backend (default: dx12)\n\
           --window <substring>      Capture first visible window matching title substring\n\
           --list-windows            Print visible capturable windows and exit\n\
           --benchmark <N>           Measure N WGC-updated frames with GPU sync wait & exit\n\
           --no-vsync                Disable VSync (Immediate/Mailbox) for uncapped pacing\n\
           --help                    Show this help message"
    );
}

struct ActiveTarget {
    info: CapturedWindowInfo,
    capture: D3d11SharedCapture,
    sync: SharedGpuSync,
}

struct App {
    cli: CliArgs,
    // Drop order matters: release GPU textures & sync handles before WgpuContext, and WgpuContext before Window.
    renderer: Option<Renderer>,
    target: Option<ActiveTarget>,
    ctx: Option<WgpuContext>,
    window: Option<Arc<Window>>,
    self_hwnd: Option<isize>,
    tracker: BenchmarkTracker,
    vsync: bool,
    rotating: bool,
    angle_rad: f32,
    last_frame: Instant,
    fps_timer: Instant,
    fps_frames: u32,
    current_fps: f32,
    last_wgc_callbacks: u64,
    current_wgc_hz: f32,
    last_copy_ms: f64,
    last_sync_ms: f64,
    last_render_ms: f64,
    window_index_offset: usize,
    benchmark_exit_on_done: bool,
    reported_once: bool,
}

impl App {
    fn new(cli: CliArgs) -> Self {
        let tracker = BenchmarkTracker::new(cli.benchmark_frames);
        let benchmark_exit_on_done = cli.benchmark_frames.is_some();
        let vsync = if cli.benchmark_frames.is_some() {
            false
        } else {
            cli.vsync
        };
        Self {
            cli,
            renderer: None,
            target: None,
            ctx: None,
            window: None,
            self_hwnd: None,
            tracker,
            vsync,
            rotating: true,
            angle_rad: 0.0,
            last_frame: Instant::now(),
            fps_timer: Instant::now(),
            fps_frames: 0,
            current_fps: 0.0,
            last_wgc_callbacks: 0,
            current_wgc_hz: 0.0,
            last_copy_ms: 0.0,
            last_sync_ms: 0.0,
            last_render_ms: 0.0,
            window_index_offset: 0,
            benchmark_exit_on_done,
            reported_once: false,
        }
    }

    fn shutdown(&mut self) {
        if let Some(ctx) = &self.ctx {
            ctx.device.poll(wgpu::Maintain::Wait);
        }
        self.renderer = None;
        self.target = None;
        self.ctx = None;
        self.window = None;
    }

    fn start_capture_for_window(&mut self, info: CapturedWindowInfo) -> Result<(), String> {
        let Some(ctx) = &self.ctx else {
            return Err("wgpu context not initialized".to_string());
        };
        let Some(renderer) = &mut self.renderer else {
            return Err("renderer not initialized".to_string());
        };

        // Ensure GPU finishes referencing any previous imported shared texture before dropping it.
        ctx.device.poll(wgpu::Maintain::Wait);
        renderer.release_captured_texture();
        self.target = None;

        let capture = D3d11SharedCapture::start(
            info.hwnd,
            info.width.max(1) as u32,
            info.height.max(1) as u32,
            ctx.adapter_info.vendor,
            ctx.adapter_info.device,
        )?;
        let (w, h) = capture.dimensions();
        let tex = import_shared_texture(
            &ctx.device,
            ctx.backend,
            capture.shared_texture_handle(),
            w,
            h,
        )?;
        let sync = SharedGpuSync::init(ctx, capture.shared_fence_handle());
        renderer.set_captured_texture(ctx, tex, (w as f32) / (h.max(1) as f32));

        self.last_wgc_callbacks = capture.total_wgc_callbacks();
        self.target = Some(ActiveTarget {
            info,
            capture,
            sync,
        });
        Ok(())
    }

    fn cycle_next_window(&mut self) {
        let all: Vec<CapturedWindowInfo> = enumerate_capturable_windows()
            .into_iter()
            .filter(|w| Some(w.hwnd) != self.self_hwnd)
            .collect();
        if all.is_empty() {
            println!("[POC-01] No other capturable windows found.");
            return;
        }
        self.window_index_offset = (self.window_index_offset + 1) % all.len();
        let next = all[self.window_index_offset].clone();
        let title = next.title.clone();
        match self.start_capture_for_window(next) {
            Ok(()) => println!("[POC-01] Switched capture target -> \"{title}\""),
            Err(e) => eprintln!("[POC-01] Failed to switch target \"{title}\": {e}"),
        }
    }

    fn toggle_vsync(&mut self) {
        self.vsync = !self.vsync;
        if let Some(ctx) = &mut self.ctx {
            let desired = select_present_mode(&ctx.available_present_modes, self.vsync);
            ctx.config.present_mode = desired;
            ctx.surface.configure(&ctx.device, &ctx.config);
            println!("[POC-01] VSync={} (present_mode={:?})", self.vsync, desired);
        }
    }

    fn print_final_report(&mut self) {
        if self.reported_once {
            return;
        }
        self.reported_once = true;
        if let (Some(ctx), Some(target)) = (&self.ctx, &self.target) {
            let report = self.tracker.format_report(
                ctx.backend.as_str(),
                &ctx.adapter_info.name,
                target.sync.mode_name(),
                target.capture.dimensions(),
            );
            println!("{report}");
        }
    }

    fn update_title(&self) {
        let (Some(window), Some(ctx), Some(target)) = (&self.window, &self.ctx, &self.target) else {
            return;
        };
        let bench_str = match self.tracker.target_samples() {
            Some(goal) => format!(" | Bench {}/{}", self.tracker.wgc_updated_count(), goal),
            None => String::new(),
        };
        let title = format!(
            "POC-01 [{}] {} | {:.0} FPS | WGC {:.0} Hz | Copy {:.3} ms | Sync {:.3} ms | Render {:.3} ms{} | Target: {}",
            ctx.backend.as_str(),
            target.sync.mode_name(),
            self.current_fps,
            self.current_wgc_hz,
            self.last_copy_ms,
            self.last_sync_ms,
            self.last_render_ms,
            bench_str,
            target.info.title
        );
        window.set_title(&title);
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let attrs = Window::default_attributes()
            .with_title("POC-01: Zero-Copy WGC -> wgpu Benchmark")
            .with_inner_size(LogicalSize::new(1280.0, 800.0));
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));

        self.self_hwnd = window.window_handle().ok().and_then(|h| match h.as_raw() {
            RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
            _ => None,
        });

        let ctx = match create_wgpu_context(window.clone(), self.cli.backend, self.vsync) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[POC-01] Graphics init error: {e}");
                event_loop.exit();
                return;
            }
        };
        let renderer = Renderer::new(&ctx);

        self.window = Some(window);
        self.ctx = Some(ctx);
        self.renderer = Some(renderer);

        let all_windows = enumerate_capturable_windows();
        let Some(picked) = select_window(
            &all_windows,
            self.cli.window_query.as_deref(),
            self.self_hwnd,
        ) else {
            eprintln!(
                "[POC-01] No matching visible window found (query={:?}). Run --list-windows to inspect candidates.",
                self.cli.window_query
            );
            event_loop.exit();
            return;
        };

        if let Err(e) = self.start_capture_for_window(picked) {
            eprintln!("[POC-01] Failed to start WGC zero-copy capture: {e}");
            event_loop.exit();
            return;
        }

        if let (Some(ctx), Some(target)) = (&self.ctx, &self.target) {
            let (w, h) = target.capture.dimensions();
            println!("========================================================================");
            println!("POC-01: Zero-Copy WGC -> wgpu Benchmark ({})", ctx.backend.as_str());
            println!("GPU Adapter       : {} (vendor=0x{:04x}, dev=0x{:04x})", ctx.adapter_info.name, ctx.adapter_info.vendor, ctx.adapter_info.device);
            println!("Cross-API Sync    : {}", target.sync.mode_name());
            if ctx.backend == BackendChoice::Vulkan {
                println!(
                    "Vulkan Ext        : external_memory_win32={}, external_semaphore_win32={}",
                    ctx.vulkan_ext_mem_enabled, ctx.vulkan_ext_sem_enabled
                );
            }
            println!(
                "Captured Window   : \"{}\" ({}x{}, borderless={})",
                target.info.title,
                w,
                h,
                target.capture.borderless_enabled()
            );
            if let Some(goal) = self.cli.benchmark_frames {
                println!(
                    "Benchmark Mode    : Measuring {goal} WGC-updated frames (keep target window updating, e.g. video/scroll)..."
                );
            }
            println!("Controls:");
            println!("  [Space] : Pause / resume gentle 3D quad rotation");
            println!("  [Tab]   : Cycle to next visible desktop window");
            println!("  [V]     : Toggle VSync on/off");
            println!("  [B]     : Run 1,000-frame benchmark burst");
            println!("  [Esc]   : Print summary report and exit");
            println!("========================================================================");
        }
        self.update_title();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                self.print_final_report();
                self.shutdown();
                event_loop.exit();
            }
            WindowEvent::Resized(new_size) => {
                if let (Some(ctx), Some(renderer)) = (&mut self.ctx, &mut self.renderer) {
                    renderer.resize(ctx, new_size);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed || event.repeat {
                    return;
                }
                if let PhysicalKey::Code(code) = event.physical_key {
                    match code {
                        KeyCode::Escape => {
                            self.print_final_report();
                            self.shutdown();
                            event_loop.exit();
                        }
                        KeyCode::Space => {
                            self.rotating = !self.rotating;
                            println!("[POC-01] 3D rotation {}", if self.rotating { "resumed" } else { "paused" });
                        }
                        KeyCode::Tab => self.cycle_next_window(),
                        KeyCode::KeyV => self.toggle_vsync(),
                        KeyCode::KeyB => {
                            self.reported_once = false;
                            self.benchmark_exit_on_done = false;
                            self.tracker.reset_target(Some(1000));
                            println!("[POC-01] Started 1,000-frame WGC benchmark burst (keep target window updating, e.g. video/scroll)...");
                        }
                        _ => {}
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = (now - self.last_frame).as_secs_f32().clamp(0.0, 0.1);
                self.last_frame = now;
                if self.rotating {
                    self.angle_rad += dt;
                }

                let wait_gpu = self.tracker.target_samples().is_some();
                let mut sample_opt: Option<FrameSample> = None;

                if let (Some(ctx), Some(renderer), Some(target)) =
                    (&mut self.ctx, &mut self.renderer, &mut self.target)
                {
                    match target.capture.poll_and_copy_latest_frame() {
                        Ok(CaptureUpdate::Updated {
                            width,
                            height,
                            resized,
                            shared_tex_handle,
                            old_handle_to_close,
                            fence_value,
                            copy_submit_us,
                        }) => {
                            if resized || old_handle_to_close.is_some() {
                                ctx.device.poll(wgpu::Maintain::Wait);
                                renderer.release_captured_texture();
                                if let Some(old_h) = old_handle_to_close {
                                    close_nt_handle(old_h);
                                }
                                match import_shared_texture(
                                    &ctx.device,
                                    ctx.backend,
                                    shared_tex_handle,
                                    width,
                                    height,
                                ) {
                                    Ok(new_tex) => renderer.set_captured_texture(
                                        ctx,
                                        new_tex,
                                        (width as f32) / (height.max(1) as f32),
                                    ),
                                    Err(e) => {
                                        eprintln!("[POC-01] Resize texture import failed: {e}");
                                    }
                                }
                            }

                            let sync_wait_us = match target.sync.wait_before_render(
                                ctx,
                                &target.capture,
                                fence_value,
                            ) {
                                Ok(us) => us,
                                Err(e) => {
                                    eprintln!("[POC-01] Sync wait error: {e}");
                                    0.0
                                }
                            };

                            let (w, h) = target.capture.dimensions();
                            let tex_aspect = (w as f32) / (h.max(1) as f32);
                            let wgpu_render_us = renderer
                                .render_frame(ctx, self.angle_rad, tex_aspect, wait_gpu)
                                .unwrap_or(0.0);

                            self.last_copy_ms = copy_submit_us / 1000.0;
                            self.last_sync_ms = sync_wait_us / 1000.0;
                            self.last_render_ms = wgpu_render_us / 1000.0;

                            sample_opt = Some(FrameSample {
                                wgc_updated: true,
                                d3d11_copy_us: copy_submit_us,
                                sync_wait_us,
                                wgpu_render_us,
                                total_pipeline_us: copy_submit_us + sync_wait_us + wgpu_render_us,
                            });
                        }
                        Ok(CaptureUpdate::NoNewFrame) => {
                            let (w, h) = target.capture.dimensions();
                            let tex_aspect = (w as f32) / (h.max(1) as f32);
                            let wgpu_render_us = renderer
                                .render_frame(ctx, self.angle_rad, tex_aspect, false)
                                .unwrap_or(0.0);
                            self.last_render_ms = wgpu_render_us / 1000.0;

                            sample_opt = Some(FrameSample {
                                wgc_updated: false,
                                d3d11_copy_us: 0.0,
                                sync_wait_us: 0.0,
                                wgpu_render_us,
                                total_pipeline_us: wgpu_render_us,
                            });
                            if wait_gpu {
                                std::thread::sleep(std::time::Duration::from_millis(1));
                            }
                        }
                        Err(e) => {
                            eprintln!("[POC-01] Capture poll error: {e}");
                        }
                    }
                }

                if let Some(sample) = sample_opt {
                    let was_updated = sample.wgc_updated;
                    self.tracker.record(sample);
                    if was_updated {
                        if let Some(goal) = self.tracker.target_samples() {
                            let done = self.tracker.wgc_updated_count();
                            if done > 0 && (done % 100 == 0 || done == goal) {
                                println!(
                                    "[Bench] {done}/{goal} WGC frames | mean total={:.3} ms",
                                    self.tracker.recent_mean_total_ms()
                                );
                            }
                        }
                    }
                }

                self.fps_frames += 1;
                let elapsed = (now - self.fps_timer).as_secs_f32();
                if elapsed >= 0.25 {
                    self.current_fps = (self.fps_frames as f32) / elapsed;
                    self.fps_frames = 0;
                    self.fps_timer = now;
                    if let Some(target) = &self.target {
                        let cb_now = target.capture.total_wgc_callbacks();
                        let delta_cb = cb_now.saturating_sub(self.last_wgc_callbacks);
                        self.last_wgc_callbacks = cb_now;
                        self.current_wgc_hz = (delta_cb as f32) / elapsed;
                    }
                    self.update_title();
                }

                if self.tracker.is_complete() {
                    if let Some(ctx) = &self.ctx {
                        ctx.device.poll(wgpu::Maintain::Wait);
                    }
                    self.print_final_report();
                    if self.benchmark_exit_on_done {
                        self.shutdown();
                        event_loop.exit();
                    } else {
                        self.tracker.reset_target(None);
                        self.reported_once = false;
                    }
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

impl Drop for App {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn main() {
    let cli = match parse_cli() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::exit(2);
        }
    };

    if cli.list_windows {
        let windows = enumerate_capturable_windows();
        println!("Capturable windows ({}):", windows.len());
        for (idx, w) in windows.iter().enumerate() {
            println!("  [{idx}] {}x{} | hwnd=0x{:X} | {}", w.width, w.height, w.hwnd, w.title);
        }
        return;
    }

    let event_loop = EventLoop::new().expect("Failed to create winit event loop");
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App::new(cli);
    event_loop
        .run_app(&mut app)
        .expect("winit event loop exited with error");
}
