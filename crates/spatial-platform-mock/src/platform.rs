//! `MockPlatform` implementation of `WindowCaptureProvider`, `OsWindowController`, and `OsInputRouter`.

use std::collections::BTreeMap;
use std::time::Instant;

use spatial_core::{
    CaptureError, ExternalGpuTexture, MouseButton, OsInputRouter, OsWindowController,
    OsWindowLifecycleEvent, OsWindowMetadata, PlatformError, TexturePixelFormat,
    WindowCaptureProvider, WindowSurfaceHit, WindowSurfaceId,
};

use crate::text::{Canvas, TextRenderer};
use crate::windows::{MockWindow, MockWindowKind, DEFAULT_WINDOW_SIZE};

/// Deterministic, interactive CPU-rendered mock platform implementing all `spatial-core` HAL traits.
pub struct MockPlatform {
    windows: BTreeMap<WindowSurfaceId, MockWindow>,
    next_id: u64,
    focused_id: Option<WindowSurfaceId>,
    pending_events: Vec<OsWindowLifecycleEvent>,
    text_renderer: TextRenderer,
    scratch_canvas: Canvas,
    cursor_locked: bool,
    cursor_lock_transitions: usize,
    routed_event_count: usize,
    last_tick_instant: Instant,
}

impl Default for MockPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl MockPlatform {
    /// Creates a new `MockPlatform` pre-populated with 4 realistic desktop workspace windows.
    pub fn new() -> Self {
        let mut platform = Self {
            windows: BTreeMap::new(),
            next_id: 1,
            focused_id: None,
            pending_events: Vec::new(),
            text_renderer: TextRenderer::load_system_monospace(),
            scratch_canvas: Canvas::new(DEFAULT_WINDOW_SIZE[0], DEFAULT_WINDOW_SIZE[1], [0; 4]),
            cursor_locked: false,
            cursor_lock_transitions: 0,
            routed_event_count: 0,
            last_tick_instant: Instant::now(),
        };

        let win1 = platform.spawn_window(
            "main.rs — spatial-desktop",
            "code.exe",
            DEFAULT_WINDOW_SIZE,
            MockWindowKind::CodeEditor,
        );
        platform.spawn_window(
            "Spatial Desktop Docs — Architecture",
            "vivaldi.exe",
            DEFAULT_WINDOW_SIZE,
            MockWindowKind::DocsBrowser,
        );
        platform.spawn_window(
            "pwsh — cargo build --release",
            "pwsh.exe",
            DEFAULT_WINDOW_SIZE,
            MockWindowKind::Terminal,
        );
        platform.spawn_window(
            "Telemetry & Discord",
            "discord.exe",
            DEFAULT_WINDOW_SIZE,
            MockWindowKind::ActivityChat,
        );

        platform.focused_id = Some(win1);
        if let Some(w) = platform.windows.get_mut(&win1) {
            w.render(&mut platform.scratch_canvas, &mut platform.text_renderer, true);
        }
        platform
            .pending_events
            .push(OsWindowLifecycleEvent::FocusChanged(Some(win1)));

        platform
    }

    /// Spawns a new mock window, renders its initial frame, and queues `OsWindowLifecycleEvent::Created`.
    pub fn spawn_window(
        &mut self,
        title: impl Into<String>,
        app_identifier: impl Into<String>,
        pixel_size: [u32; 2],
        kind: MockWindowKind,
    ) -> WindowSurfaceId {
        let id = WindowSurfaceId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);

        let clamped_size = [pixel_size[0].clamp(64, 4096), pixel_size[1].clamp(64, 4096)];
        let mut win = MockWindow::new(id, title, app_identifier, clamped_size, kind);
        let is_focused = self.focused_id == Some(id);
        win.render(&mut self.scratch_canvas, &mut self.text_renderer, is_focused);

        self.pending_events
            .push(OsWindowLifecycleEvent::Created(win.metadata.clone()));
        self.windows.insert(id, win);
        id
    }

    /// Updates a window's title and queues `OsWindowLifecycleEvent::Updated`.
    pub fn update_window_title(
        &mut self,
        id: WindowSurfaceId,
        title: impl Into<String>,
    ) -> Result<(), PlatformError> {
        let is_focused = self.focused_id == Some(id);
        let win = self
            .windows
            .get_mut(&id)
            .ok_or(PlatformError::WindowNotFound(id))?;
        win.metadata.title = title.into();
        win.render(&mut self.scratch_canvas, &mut self.text_renderer, is_focused);
        self.pending_events
            .push(OsWindowLifecycleEvent::Updated(win.metadata.clone()));
        Ok(())
    }

    /// Closes and removes a mock window, emitting `OsWindowLifecycleEvent::Closed`.
    pub fn close_window(&mut self, id: WindowSurfaceId) -> Result<(), PlatformError> {
        let removed = self
            .windows
            .remove(&id)
            .ok_or(PlatformError::WindowNotFound(id))?;
        drop(removed);
        self.pending_events
            .push(OsWindowLifecycleEvent::Closed(id));

        if self.focused_id == Some(id) {
            let next_focus = self.windows.keys().next().copied();
            self.focused_id = next_focus;
            if let Some(next_id) = next_focus {
                if let Some(win) = self.windows.get_mut(&next_id) {
                    win.render(&mut self.scratch_canvas, &mut self.text_renderer, true);
                }
            }
            self.pending_events
                .push(OsWindowLifecycleEvent::FocusChanged(next_focus));
        }

        Ok(())
    }

    /// Deterministically advances live window animations and throttled frame capture by `dt_secs`.
    pub fn tick(&mut self, dt_secs: f32) {
        let dt = dt_secs.max(0.0);
        if dt == 0.0 {
            return;
        }
        let focused_id = self.focused_id;
        for (&id, win) in &mut self.windows {
            if let Some(ref mut click) = win.last_click {
                click.age_secs += dt;
            }
            if !win.capturing || win.target_fps == 0 {
                continue;
            }
            win.anim_time_secs += dt;
            let interval = 1.0 / win.target_fps as f32;
            win.capture_accum_secs += dt;
            if win.capture_accum_secs + 1e-5 >= interval {
                win.capture_accum_secs = (win.capture_accum_secs - interval).rem_euclid(interval);
                win.tick_count = win.tick_count.saturating_add(1);
                win.render(
                    &mut self.scratch_canvas,
                    &mut self.text_renderer,
                    focused_id == Some(id),
                );
            }
        }
    }

    /// Advances procedural mock windows using wall-clock elapsed time since the previous call.
    pub fn tick_elapsed(&mut self) {
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_tick_instant)
            .as_secs_f32()
            .min(0.1);
        self.last_tick_instant = now;
        self.tick(dt);
    }

    /// Returns `true` if raw camera-orbit cursor lock is currently engaged.
    pub fn cursor_locked(&self) -> bool {
        self.cursor_locked
    }

    /// Returns the total number of cursor lock transitions recorded.
    pub fn cursor_lock_transitions(&self) -> usize {
        self.cursor_lock_transitions
    }

    /// Returns the total number of pointer move/button/scroll events routed into windows.
    pub fn routed_event_count(&self) -> usize {
        self.routed_event_count
    }

    /// Returns the active capture target FPS for `id`, or `None` if `id` is not capturing / missing.
    pub fn capture_fps(&self, id: WindowSurfaceId) -> Option<u32> {
        self.windows
            .get(&id)
            .filter(|w| w.capturing)
            .map(|w| w.target_fps)
    }

    /// Returns the currently focused window ID, if any.
    pub fn focused_window(&self) -> Option<WindowSurfaceId> {
        self.focused_id
    }

    /// Returns the number of live windows managed by this mock platform.
    pub fn window_count(&self) -> usize {
        self.windows.len()
    }

    /// Returns metadata for `id` if it exists.
    pub fn window_metadata(&self, id: WindowSurfaceId) -> Option<&OsWindowMetadata> {
        self.windows.get(&id).map(|w| &w.metadata)
    }

    /// Returns whether `id` is currently popped out to a native 2D window.
    pub fn is_popped_out(&self, id: WindowSurfaceId) -> Option<bool> {
        self.windows.get(&id).map(|w| w.popped_out)
    }

    /// Returns whether `id` has been hosted into spatial space via `host_window_in_spatial_space`.
    pub fn is_hosted_in_spatial_space(&self, id: WindowSurfaceId) -> Option<bool> {
        self.windows.get(&id).map(|w| w.hosted_in_spatial_space)
    }

    /// Returns the current rendered `frame_seq` for `id`.
    pub fn frame_seq(&self, id: WindowSurfaceId) -> Option<u64> {
        self.windows.get(&id).map(|w| w.frame_seq)
    }

    /// Returns the current vertical scroll offset (in lines) for `id`.
    pub fn window_scroll_lines(&self, id: WindowSurfaceId) -> Option<f32> {
        self.windows.get(&id).map(|w| w.scroll_lines)
    }

    fn clamp_hit_px(win: &MockWindow, hit: WindowSurfaceHit) -> [i32; 2] {
        let [w, h] = win.metadata.pixel_size;
        let max_x = w.saturating_sub(1) as i32;
        let max_y = h.saturating_sub(1) as i32;
        [hit.pixel_x.clamp(0, max_x), hit.pixel_y.clamp(0, max_y)]
    }
}

impl WindowCaptureProvider for MockPlatform {
    fn start_capture(&mut self, id: WindowSurfaceId, target_fps: u32) -> Result<(), CaptureError> {
        let is_focused = self.focused_id == Some(id);
        let win = self
            .windows
            .get_mut(&id)
            .ok_or(CaptureError::WindowNotFound(id))?;
        win.capturing = true;
        win.target_fps = target_fps;
        win.capture_accum_secs = 0.0;
        if win.dirty || win.frame_seq == 0 {
            win.render(&mut self.scratch_canvas, &mut self.text_renderer, is_focused);
        }
        Ok(())
    }

    fn set_capture_throttle(
        &mut self,
        id: WindowSurfaceId,
        target_fps: u32,
    ) -> Result<(), CaptureError> {
        let win = self
            .windows
            .get_mut(&id)
            .ok_or(CaptureError::WindowNotFound(id))?;
        win.target_fps = target_fps;
        if target_fps == 0 {
            win.capture_accum_secs = 0.0;
        }
        Ok(())
    }

    fn acquire_latest_frame(
        &mut self,
        id: WindowSurfaceId,
        last_seq: u64,
    ) -> Result<Option<ExternalGpuTexture>, CaptureError> {
        let is_focused = self.focused_id == Some(id);
        let win = self
            .windows
            .get_mut(&id)
            .ok_or(CaptureError::WindowNotFound(id))?;
        if !win.capturing {
            return Ok(None);
        }
        if win.dirty {
            win.render(&mut self.scratch_canvas, &mut self.text_renderer, is_focused);
        }
        if win.frame_seq == last_seq {
            return Ok(None);
        }
        Ok(Some(ExternalGpuTexture::MockRgba8 {
            width: win.metadata.pixel_size[0],
            height: win.metadata.pixel_size[1],
            pixels: win.pixels.clone(),
            format: TexturePixelFormat::Rgba8UnormSrgb,
            frame_seq: win.frame_seq,
        }))
    }

    fn stop_capture(&mut self, id: WindowSurfaceId) {
        if let Some(win) = self.windows.get_mut(&id) {
            win.capturing = false;
            win.target_fps = 0;
            win.capture_accum_secs = 0.0;
        }
    }
}

impl OsWindowController for MockPlatform {
    fn poll_window_events(&mut self) -> Vec<OsWindowLifecycleEvent> {
        std::mem::take(&mut self.pending_events)
    }

    fn host_window_in_spatial_space(&mut self, id: WindowSurfaceId) -> Result<(), PlatformError> {
        let win = self
            .windows
            .get_mut(&id)
            .ok_or(PlatformError::WindowNotFound(id))?;
        win.hosted_in_spatial_space = true;
        Ok(())
    }

    fn request_pixel_resize(
        &mut self,
        id: WindowSurfaceId,
        width_px: u32,
        height_px: u32,
    ) -> Result<(), PlatformError> {
        let is_focused = self.focused_id == Some(id);
        let win = self
            .windows
            .get_mut(&id)
            .ok_or(PlatformError::WindowNotFound(id))?;
        let new_size = [width_px.clamp(64, 4096), height_px.clamp(64, 4096)];
        if win.metadata.pixel_size != new_size {
            win.metadata.pixel_size = new_size;
            win.render(&mut self.scratch_canvas, &mut self.text_renderer, is_focused);
            self.pending_events
                .push(OsWindowLifecycleEvent::Updated(win.metadata.clone()));
        }
        Ok(())
    }

    fn activate_window_focus(&mut self, id: WindowSurfaceId) -> Result<(), PlatformError> {
        if !self.windows.contains_key(&id) {
            return Err(PlatformError::WindowNotFound(id));
        }
        if self.focused_id != Some(id) {
            let prev = self.focused_id;
            self.focused_id = Some(id);
            if let Some(prev_id) = prev {
                if let Some(prev_win) = self.windows.get_mut(&prev_id) {
                    prev_win.render(&mut self.scratch_canvas, &mut self.text_renderer, false);
                }
            }
            if let Some(next_win) = self.windows.get_mut(&id) {
                next_win.render(&mut self.scratch_canvas, &mut self.text_renderer, true);
            }
            self.pending_events
                .push(OsWindowLifecycleEvent::FocusChanged(Some(id)));
        }
        Ok(())
    }

    fn set_native_2d_popout(
        &mut self,
        id: WindowSurfaceId,
        popped_out: bool,
    ) -> Result<(), PlatformError> {
        let is_focused = self.focused_id == Some(id);
        let win = self
            .windows
            .get_mut(&id)
            .ok_or(PlatformError::WindowNotFound(id))?;
        win.popped_out = popped_out;
        win.metadata.requires_2d_fallback = popped_out;
        win.render(&mut self.scratch_canvas, &mut self.text_renderer, is_focused);
        self.pending_events
            .push(OsWindowLifecycleEvent::Updated(win.metadata.clone()));
        Ok(())
    }
}

impl OsInputRouter for MockPlatform {
    fn route_pointer_move(&mut self, hit: WindowSurfaceHit) -> Result<(), PlatformError> {
        let is_focused = self.focused_id == Some(hit.window_id);
        let win = self
            .windows
            .get_mut(&hit.window_id)
            .ok_or(PlatformError::WindowNotFound(hit.window_id))?;
        self.routed_event_count += 1;
        let px = Self::clamp_hit_px(win, hit);
        win.hover_px = Some(px);
        win.dirty = true;
        win.render(&mut self.scratch_canvas, &mut self.text_renderer, is_focused);
        Ok(())
    }

    fn route_pointer_button(
        &mut self,
        hit: WindowSurfaceHit,
        button: MouseButton,
        pressed: bool,
    ) -> Result<(), PlatformError> {
        let is_focused = self.focused_id == Some(hit.window_id);
        let win = self
            .windows
            .get_mut(&hit.window_id)
            .ok_or(PlatformError::WindowNotFound(hit.window_id))?;
        self.routed_event_count += 1;
        let px = Self::clamp_hit_px(win, hit);
        if pressed {
            win.apply_click(px[0], px[1], button);
        } else {
            win.hover_px = Some(px);
            win.dirty = true;
        }
        win.render(&mut self.scratch_canvas, &mut self.text_renderer, is_focused);
        Ok(())
    }

    fn route_pointer_scroll(
        &mut self,
        hit: WindowSurfaceHit,
        delta_x: f32,
        delta_y: f32,
    ) -> Result<(), PlatformError> {
        let is_focused = self.focused_id == Some(hit.window_id);
        let win = self
            .windows
            .get_mut(&hit.window_id)
            .ok_or(PlatformError::WindowNotFound(hit.window_id))?;
        self.routed_event_count += 1;
        let px = Self::clamp_hit_px(win, hit);
        win.hover_px = Some(px);
        win.apply_scroll(delta_x, delta_y);
        win.render(&mut self.scratch_canvas, &mut self.text_renderer, is_focused);
        Ok(())
    }

    fn set_camera_orbit_cursor_lock(&mut self, locked: bool) {
        if self.cursor_locked != locked {
            self.cursor_locked = locked;
            self.cursor_lock_transitions += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extract_rgba(tex: ExternalGpuTexture) -> (u32, u32, std::sync::Arc<[u8]>, TexturePixelFormat, u64) {
        match tex {
            ExternalGpuTexture::MockRgba8 {
                width,
                height,
                pixels,
                format,
                frame_seq,
            } => (width, height, pixels, format, frame_seq),
            ExternalGpuTexture::WindowsDxgiShared { .. } => {
                panic!("expected MockRgba8 texture from MockPlatform")
            }
        }
    }

    #[test]
    fn initial_lifecycle_events_yield_four_windows_and_focus() {
        let mut platform = MockPlatform::new();
        let events = platform.poll_window_events();
        assert_eq!(platform.window_count(), 4);

        let created: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                OsWindowLifecycleEvent::Created(m) => Some(m.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(created.len(), 4);
        assert_eq!(created[0].title, "main.rs — spatial-desktop");
        assert_eq!(created[1].title, "Spatial Desktop Docs — Architecture");
        assert_eq!(created[2].title, "pwsh — cargo build --release");
        assert_eq!(created[3].title, "Telemetry & Discord");
        assert!(!created[0].requires_2d_fallback);
        assert!(!created[1].requires_2d_fallback);
        assert!(!created[2].requires_2d_fallback);

        assert!(events.contains(&OsWindowLifecycleEvent::FocusChanged(Some(created[0].id))));
        assert!(platform.poll_window_events().is_empty());
    }

    #[test]
    fn acquire_latest_frame_respects_frame_seq_dedup_and_zero_fps_pause() {
        let mut platform = MockPlatform::new();
        let events = platform.poll_window_events();
        let win1 = match &events[0] {
            OsWindowLifecycleEvent::Created(m) => m.id,
            _ => unreachable!(),
        };

        // Not capturing yet -> returns None.
        assert!(platform.acquire_latest_frame(win1, 0).unwrap().is_none());

        platform.start_capture(win1, 60).unwrap();
        assert_eq!(platform.capture_fps(win1), Some(60));

        // First acquire returns initial frame_seq >= 1 with valid sRGB RGBA8 payload.
        let frame1 = platform
            .acquire_latest_frame(win1, 0)
            .unwrap()
            .expect("initial frame must be returned");
        let (w, h, pixels, fmt, seq1) = extract_rgba(frame1);
        assert_eq!([w, h], DEFAULT_WINDOW_SIZE);
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        assert_eq!(fmt, TexturePixelFormat::Rgba8UnormSrgb);
        assert!(seq1 >= 1);

        // Same sequence -> deduplicated (Ok(None)).
        assert!(platform.acquire_latest_frame(win1, seq1).unwrap().is_none());

        // One 60 FPS tick advances frame_seq.
        platform.tick(1.0 / 60.0);
        let frame2 = platform
            .acquire_latest_frame(win1, seq1)
            .unwrap()
            .expect("tick at 60 FPS must produce a new frame");
        let (_, _, _, _, seq2) = extract_rgba(frame2);
        assert_eq!(seq2, seq1 + 1);

        // Throttling to 0 FPS pauses periodic capture ticks.
        platform.set_capture_throttle(win1, 0).unwrap();
        assert_eq!(platform.capture_fps(win1), Some(0));
        platform.tick(1.0);
        assert!(platform.acquire_latest_frame(win1, seq2).unwrap().is_none());

        // Throttling to 15 FPS resumes capture cleanly when interval elapses.
        platform.set_capture_throttle(win1, 15).unwrap();
        platform.tick(0.02);
        assert!(platform.acquire_latest_frame(win1, seq2).unwrap().is_none());
        platform.tick(0.05);
        let frame3 = platform
            .acquire_latest_frame(win1, seq2)
            .unwrap()
            .expect("15 FPS interval elapsed must produce a new frame");
        let (_, _, _, _, seq3) = extract_rgba(frame3);
        assert_eq!(seq3, seq2 + 1);

        // Stopping capture clears active FPS and returns Ok(None).
        platform.stop_capture(win1);
        assert_eq!(platform.capture_fps(win1), None);
        assert!(platform.acquire_latest_frame(win1, 0).unwrap().is_none());
    }

    #[test]
    fn pointer_move_button_scroll_and_cursor_lock_update_pixels_and_counters() {
        let mut platform = MockPlatform::new();
        let win1 = WindowSurfaceId(1);
        platform.start_capture(win1, 60).unwrap();

        let (_, _, px0, _, seq0) =
            extract_rgba(platform.acquire_latest_frame(win1, 0).unwrap().unwrap());

        let hit_move = WindowSurfaceHit::from_uv(win1, 0.5, 0.5, DEFAULT_WINDOW_SIZE, 1.25);
        platform.route_pointer_move(hit_move).unwrap();
        assert_eq!(platform.routed_event_count(), 1);
        let (_, _, px1, _, seq1) =
            extract_rgba(platform.acquire_latest_frame(win1, seq0).unwrap().unwrap());
        assert!(seq1 > seq0);
        assert_ne!(&*px0, &*px1);

        let hit_click = WindowSurfaceHit::from_uv(win1, 0.6, 0.4, DEFAULT_WINDOW_SIZE, 1.25);
        platform
            .route_pointer_button(hit_click, MouseButton::Left, true)
            .unwrap();
        assert_eq!(platform.routed_event_count(), 2);
        let (_, _, px2, _, seq2) =
            extract_rgba(platform.acquire_latest_frame(win1, seq1).unwrap().unwrap());
        assert!(seq2 > seq1);
        assert_ne!(&*px1, &*px2);

        let scroll_before = platform.window_scroll_lines(win1).unwrap();
        platform.route_pointer_scroll(hit_click, 0.0, -2.0).unwrap();
        assert_eq!(platform.routed_event_count(), 3);
        assert!(platform.window_scroll_lines(win1).unwrap() > scroll_before);
        let (_, _, px3, _, seq3) =
            extract_rgba(platform.acquire_latest_frame(win1, seq2).unwrap().unwrap());
        assert!(seq3 > seq2);
        assert_ne!(&*px2, &*px3);

        assert!(!platform.cursor_locked());
        platform.set_camera_orbit_cursor_lock(true);
        assert!(platform.cursor_locked());
        platform.set_camera_orbit_cursor_lock(false);
        assert!(!platform.cursor_locked());
        assert_eq!(platform.cursor_lock_transitions(), 2);
    }

    #[test]
    fn resize_focus_popout_and_close_emit_lifecycle_events() {
        let mut platform = MockPlatform::new();
        let _initial = platform.poll_window_events();
        let win1 = WindowSurfaceId(1);
        let win2 = WindowSurfaceId(2);

        platform.host_window_in_spatial_space(win2).unwrap();
        assert_eq!(platform.is_hosted_in_spatial_space(win2), Some(true));

        platform.request_pixel_resize(win2, 1600, 900).unwrap();
        assert_eq!(platform.window_metadata(win2).unwrap().pixel_size, [1600, 900]);

        platform.activate_window_focus(win2).unwrap();
        assert_eq!(platform.focused_window(), Some(win2));

        platform.set_native_2d_popout(win2, true).unwrap();
        assert_eq!(platform.is_popped_out(win2), Some(true));
        assert!(platform.window_metadata(win2).unwrap().requires_2d_fallback);

        platform.close_window(win1).unwrap();
        assert_eq!(platform.window_count(), 3);

        let events = platform.poll_window_events();
        assert!(events.iter().any(|e| matches!(
            e,
            OsWindowLifecycleEvent::Updated(m) if m.id == win2 && m.pixel_size == [1600, 900]
        )));
        assert!(events.contains(&OsWindowLifecycleEvent::FocusChanged(Some(win2))));
        assert!(events.iter().any(|e| matches!(
            e,
            OsWindowLifecycleEvent::Updated(m) if m.id == win2 && m.requires_2d_fallback
        )));
        assert!(events.contains(&OsWindowLifecycleEvent::Closed(win1)));

        // Operations on missing/closed windows return WindowNotFound errors.
        assert_eq!(
            platform.request_pixel_resize(win1, 800, 600),
            Err(PlatformError::WindowNotFound(win1))
        );
        assert_eq!(
            platform.start_capture(win1, 60),
            Err(CaptureError::WindowNotFound(win1))
        );
    }

    #[test]
    fn hal_traits_are_send_sync_and_wall_clock_tick_elapsed_works() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<MockPlatform>();

        let mut platform = MockPlatform::new();
        platform.start_capture(WindowSurfaceId(1), 60).unwrap();
        platform.tick_elapsed();
        assert!(platform.frame_seq(WindowSurfaceId(1)).unwrap() >= 1);
    }

    #[test]
    fn close_button_chrome_and_bitmap_fallback_render_cleanly() {
        let mut platform = MockPlatform::new();
        let win1 = WindowSurfaceId(1);
        platform.start_capture(win1, 60).unwrap();
        let (w, h, pixels, _, _) =
            extract_rgba(platform.acquire_latest_frame(win1, 0).unwrap().unwrap());

        // Top-right close button region (u > 0.94, v < 0.055) should have red channel dominant.
        let cx = ((w as f32) * 0.965) as u32;
        let cy = ((h as f32) * 0.025) as u32;
        let idx = ((cy * w + cx) * 4) as usize;
        assert!(
            pixels[idx] > pixels[idx + 1] && pixels[idx] > pixels[idx + 2],
            "expected red close button pixel at ({cx}, {cy}), got {:?}",
            &pixels[idx..idx + 4]
        );

        // Verify 5x7 bitmap fallback renders non-empty pixels without panicking.
        let mut fallback = TextRenderer::bitmap_fallback();
        assert!(!fallback.uses_truetype());
        let mut canvas = Canvas::new(240, 64, [10, 12, 18, 255]);
        canvas.draw_text(&mut fallback, 8, 12, 16.0, [255, 255, 255], "Spatial 123!");
        let has_lit = canvas.pixels.chunks_exact(4).any(|px| px[0] > 200);
        assert!(has_lit);
    }
}
