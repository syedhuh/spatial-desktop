//! Procedural desktop window state and high-DPI sRGB RGBA8 framebuffer rendering.

use std::sync::Arc;

use spatial_core::{MouseButton, OsWindowMetadata, WindowSurfaceId};

use crate::text::{Canvas, TextRenderer};

/// Default high-DPI pixel dimensions for mock workspace windows (16:9).
pub const DEFAULT_WINDOW_SIZE: [u32; 2] = [1280, 720];

/// Visual archetype of a procedural mock window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MockWindowKind {
    CodeEditor,
    DocsBrowser,
    Terminal,
    ActivityChat,
}

/// Visual ripple recorded when a pointer button is pressed inside a window.
#[derive(Debug, Clone, Copy)]
pub struct ClickHighlight {
    pub px: [i32; 2],
    pub button: MouseButton,
    pub age_secs: f32,
}

/// Interactive procedural window surface backed by an sRGB RGBA8 pixel buffer.
pub struct MockWindow {
    pub metadata: OsWindowMetadata,
    pub kind: MockWindowKind,
    pub frame_seq: u64,
    pub pixels: Arc<[u8]>,
    pub capturing: bool,
    pub target_fps: u32,
    pub capture_accum_secs: f32,
    pub hosted_in_spatial_space: bool,
    pub popped_out: bool,
    pub dirty: bool,

    // Interactive & animated state.
    pub scroll_lines: f32,
    pub horiz_scroll_px: f32,
    pub selected_index: usize,
    pub hover_px: Option<[i32; 2]>,
    pub last_click: Option<ClickHighlight>,
    pub anim_time_secs: f32,
    pub tick_count: u64,
    pub last_interaction_note: String,
}

impl MockWindow {
    /// Creates a new procedural mock window with initial interactive state.
    pub fn new(
        id: WindowSurfaceId,
        title: impl Into<String>,
        app_identifier: impl Into<String>,
        pixel_size: [u32; 2],
        kind: MockWindowKind,
    ) -> Self {
        let initial_scroll = match kind {
            MockWindowKind::CodeEditor => 2.0,
            MockWindowKind::DocsBrowser => 1.0,
            MockWindowKind::Terminal => 1.0,
            MockWindowKind::ActivityChat => 0.0,
        };
        Self {
            metadata: OsWindowMetadata {
                id,
                title: title.into(),
                app_identifier: app_identifier.into(),
                pixel_size,
                parent_id: None,
                relative_offset_px: [0, 0],
                requires_2d_fallback: false,
            },
            kind,
            frame_seq: 0,
            pixels: Arc::from([]),
            capturing: false,
            target_fps: 0,
            capture_accum_secs: 0.0,
            hosted_in_spatial_space: false,
            popped_out: false,
            dirty: true,
            scroll_lines: initial_scroll,
            horiz_scroll_px: 0.0,
            selected_index: 2,
            hover_px: None,
            last_click: None,
            anim_time_secs: 0.0,
            tick_count: 0,
            last_interaction_note: String::from("Ready"),
        }
    }

    /// Re-renders the window contents into `canvas`, stores the `Arc<[u8]>`, and bumps `frame_seq`.
    pub fn render(&mut self, canvas: &mut Canvas, text: &mut TextRenderer, is_focused: bool) {
        let [w, h] = self.metadata.pixel_size;
        let bg = match self.kind {
            MockWindowKind::CodeEditor => [28, 30, 36, 255],
            MockWindowKind::DocsBrowser => [20, 24, 33, 255],
            MockWindowKind::Terminal => [14, 17, 23, 255],
            MockWindowKind::ActivityChat => [26, 28, 35, 255],
        };
        canvas.reset(w, h, bg);

        let header_h = header_height_px(h);
        match self.kind {
            MockWindowKind::CodeEditor => self.render_code_editor(canvas, text, header_h),
            MockWindowKind::DocsBrowser => self.render_docs_browser(canvas, text, header_h),
            MockWindowKind::Terminal => self.render_terminal(canvas, text, header_h),
            MockWindowKind::ActivityChat => self.render_activity_chat(canvas, text, header_h),
        }

        self.render_chrome_header(canvas, text, header_h, is_focused);
        self.render_pointer_overlay(canvas, text);

        self.pixels = Arc::from(canvas.pixels.as_slice());
        self.dirty = false;
        self.frame_seq = self.frame_seq.saturating_add(1);
    }

    /// Handles a pointer click inside the window and updates interactive selection state.
    pub fn apply_click(&mut self, px: i32, py: i32, button: MouseButton) {
        self.hover_px = Some([px, py]);
        self.last_click = Some(ClickHighlight {
            px: [px, py],
            button,
            age_secs: 0.0,
        });

        let header_h = header_height_px(self.metadata.pixel_size[1]);
        if py > header_h {
            match self.kind {
                MockWindowKind::CodeEditor => {
                    let row_h = 26;
                    let rel = ((py - (header_h + 44)).max(0) / row_h) as usize;
                    let line_idx = rel + self.scroll_lines.floor() as usize;
                    self.selected_index = line_idx.min(CODE_LINES.len().saturating_sub(1));
                }
                MockWindowKind::DocsBrowser => {
                    let item = ((py - (header_h + 64)).max(0) / 42) as usize;
                    self.selected_index = item.min(DOC_SECTIONS.len().saturating_sub(1));
                }
                MockWindowKind::Terminal => {
                    let row = ((py - (header_h + 24)).max(0) / 28) as usize;
                    self.selected_index = row + self.scroll_lines.floor() as usize;
                }
                MockWindowKind::ActivityChat => {
                    let chan = ((py - (header_h + 52)).max(0) / 38) as usize;
                    self.selected_index = chan.min(CHAT_CHANNELS.len().saturating_sub(1));
                }
            }
        }

        self.last_interaction_note = format!("{button:?} @ ({px}, {py})");
        self.dirty = true;
    }

    /// Handles vertical/horizontal scroll wheel input inside the window.
    pub fn apply_scroll(&mut self, delta_x: f32, delta_y: f32) {
        let max_lines = match self.kind {
            MockWindowKind::CodeEditor => (CODE_LINES.len().saturating_sub(10)) as f32,
            MockWindowKind::DocsBrowser => 12.0,
            MockWindowKind::Terminal => 18.0,
            MockWindowKind::ActivityChat => 10.0,
        };
        self.scroll_lines = (self.scroll_lines - delta_y).clamp(0.0, max_lines.max(1.0));
        self.horiz_scroll_px = (self.horiz_scroll_px + delta_x * 24.0).clamp(-180.0, 180.0);
        self.last_interaction_note = format!("Scroll ({delta_x:.1}, {delta_y:.1})");
        self.dirty = true;
    }

    fn render_chrome_header(
        &self,
        canvas: &mut Canvas,
        text: &mut TextRenderer,
        header_h: i32,
        is_focused: bool,
    ) {
        let w = self.metadata.pixel_size[0] as i32;
        let bar_bg = if is_focused {
            [38, 44, 58, 255]
        } else {
            [29, 33, 42, 255]
        };
        canvas.fill_rect(0, 0, w, header_h, bar_bg);

        let accent = if is_focused {
            [86, 176, 255, 255]
        } else {
            [70, 78, 96, 255]
        };
        canvas.fill_rect(0, header_h - 2, w, 2, accent);

        // Window accent dot + title.
        let dot_col = match self.kind {
            MockWindowKind::CodeEditor => [86, 156, 214, 255],
            MockWindowKind::DocsBrowser => [56, 189, 248, 255],
            MockWindowKind::Terminal => [52, 211, 153, 255],
            MockWindowKind::ActivityChat => [192, 132, 252, 255],
        };
        canvas.fill_rect(14, header_h / 2 - 6, 12, 12, dot_col);
        canvas.draw_text(
            text,
            36,
            (header_h - 16) / 2,
            15.0,
            if is_focused {
                [238, 242, 248]
            } else {
                [175, 185, 200]
            },
            &self.metadata.title,
        );

        // Status badge right of title.
        let badge = if self.popped_out {
            "2D POPOUT"
        } else if is_focused {
            "FOCUSED"
        } else {
            "LIVE"
        };
        let badge_x = (w as f32 * 0.78) as i32;
        if badge_x > 360 {
            canvas.fill_rect(badge_x, 7, 108, header_h - 14, [accent[0], accent[1], accent[2], 55]);
            canvas.draw_text(
                text,
                badge_x + 10,
                (header_h - 13) / 2,
                12.0,
                [accent[0], accent[1], accent[2]],
                badge,
            );
        }

        // Top-right red [X] close button matching `u > 0.94 && v < 0.055`.
        let close_x0 = (w as f32 * 0.945).round() as i32;
        let close_w = (w - 6 - close_x0).max(20);
        let close_y0 = 4;
        let close_h = (header_h - 8).max(16);
        let close_hovered = self
            .hover_px
            .map(|[hx, hy]| hx >= close_x0 && hx <= close_x0 + close_w && hy >= 0 && hy <= header_h)
            .unwrap_or(false);
        let close_bg = if close_hovered {
            [239, 68, 68, 255]
        } else {
            [185, 45, 52, 255]
        };
        canvas.fill_rect(close_x0, close_y0, close_w, close_h, close_bg);
        canvas.stroke_rect(close_x0, close_y0, close_w, close_h, 1, [248, 113, 113, 255]);
        let label_x = close_x0 + (close_w / 2) - 10;
        let label_y = close_y0 + ((close_h - 13) / 2).max(1);
        canvas.draw_text(text, label_x, label_y, 13.0, [255, 245, 245], "[X]");
    }

    fn render_code_editor(&self, canvas: &mut Canvas, text: &mut TextRenderer, header_h: i32) {
        let w = self.metadata.pixel_size[0] as i32;
        let h = self.metadata.pixel_size[1] as i32;
        let sidebar_w = (w / 5).clamp(180, 260);
        let status_h = 28;
        let tab_h = 34;

        // Sidebar explorer.
        canvas.fill_rect(0, header_h, sidebar_w, h - header_h - status_h, [35, 37, 45, 255]);
        canvas.fill_rect(sidebar_w, header_h, 1, h - header_h - status_h, [58, 62, 74, 255]);

        let tree = [
            ("SPATIAL-DESKTOP", [210, 218, 230]),
            ("  crates/", [170, 180, 196]),
            ("    spatial-core", [150, 165, 185]),
            ("    spatial-camera", [150, 165, 185]),
            ("    spatial-renderer", [150, 165, 185]),
            ("    spatial-wm", [150, 165, 185]),
            ("    spatial-app", [125, 211, 252]),
            ("      * main.rs", [110, 231, 183]),
            ("    spatial-platform-mock", [150, 165, 185]),
            ("  assets/shaders/", [170, 180, 196]),
            ("    panel.wgsl", [253, 224, 71]),
            ("    grid.wgsl", [253, 224, 71]),
        ];
        for (i, (label, col)) in tree.iter().enumerate() {
            let y = header_h + 14 + i as i32 * 26;
            if y + 20 > h - status_h {
                break;
            }
            canvas.draw_text(text, 14, y, 13.0, *col, label);
        }

        // Editor tabs.
        let ed_x = sidebar_w + 1;
        canvas.fill_rect(ed_x, header_h, w - ed_x, tab_h, [38, 41, 50, 255]);
        canvas.fill_rect(ed_x, header_h, 210, tab_h, [28, 30, 36, 255]);
        canvas.fill_rect(ed_x, header_h, 210, 2, [86, 156, 214, 255]);
        canvas.draw_text(text, ed_x + 16, header_h + 9, 14.0, [240, 244, 250], "main.rs");
        canvas.draw_text(
            text,
            ed_x + 226,
            header_h + 9,
            14.0,
            [140, 150, 166],
            "panel.wgsl",
        );

        // Code lines with scroll offset + active selection + cursor blink.
        let code_y0 = header_h + tab_h + 10;
        let row_h = 26;
        let scroll = self.scroll_lines.floor() as usize;
        let visible_rows = ((h - status_h - code_y0) / row_h).max(1) as usize;
        let cursor_on = ((self.anim_time_secs * 2.0) as u64) % 2 == 0;

        for row in 0..visible_rows {
            let line_idx = scroll + row;
            if line_idx >= CODE_LINES.len() {
                break;
            }
            let y = code_y0 + row as i32 * row_h;
            let (txt, col) = CODE_LINES[line_idx];
            if line_idx == self.selected_index {
                canvas.fill_rect(ed_x, y - 3, w - ed_x - 14, row_h, [44, 52, 68, 255]);
                if cursor_on {
                    let cx = ed_x + 58 + (txt.len().min(64) as i32 * 9) + self.horiz_scroll_px as i32;
                    if cx > ed_x + 48 && cx < w - 18 {
                        canvas.fill_rect(cx, y, 2, 18, [125, 211, 252, 255]);
                    }
                }
            }
            let ln = format!("{:>2}", line_idx + 1);
            canvas.draw_text(text, ed_x + 12, y, 14.0, [105, 115, 130], &ln);
            canvas.draw_text(
                text,
                ed_x + 54 + self.horiz_scroll_px as i32,
                y,
                14.0,
                col,
                txt,
            );
        }

        // Scrollbar on the right edge.
        let track_h = (h - status_h - code_y0).max(20);
        let thumb_h = (track_h / 3).max(24);
        let max_scroll = (CODE_LINES.len().saturating_sub(10)) as f32;
        let frac = if max_scroll > 0.0 {
            (self.scroll_lines / max_scroll).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let thumb_y = code_y0 + ((track_h - thumb_h) as f32 * frac) as i32;
        canvas.fill_rect(w - 10, code_y0, 8, track_h, [22, 24, 30, 255]);
        canvas.fill_rect(w - 9, thumb_y, 6, thumb_h, [86, 156, 214, 210]);

        // Status bar.
        canvas.fill_rect(0, h - status_h, w, status_h, [0, 114, 188, 255]);
        let status = format!(
            "Ln {}  Scroll {:.1}  Tick {}  {}",
            self.selected_index + 1,
            self.scroll_lines,
            self.tick_count,
            self.last_interaction_note
        );
        canvas.draw_text(text, 14, h - status_h + 6, 13.0, [248, 250, 252], &status);
    }

    fn render_docs_browser(&self, canvas: &mut Canvas, text: &mut TextRenderer, header_h: i32) {
        let w = self.metadata.pixel_size[0] as i32;
        let h = self.metadata.pixel_size[1] as i32;
        let addr_h = 44;
        let nav_w = (w / 4).clamp(210, 300);

        // Address bar.
        canvas.fill_rect(0, header_h, w, addr_h, [29, 35, 48, 255]);
        canvas.fill_rect(24, header_h + 7, w - 48, 30, [16, 20, 28, 255]);
        canvas.stroke_rect(24, header_h + 7, w - 48, 30, 1, [60, 76, 104, 255]);
        canvas.draw_text(
            text,
            38,
            header_h + 13,
            14.0,
            [175, 205, 238],
            "https://spatial.local/docs/architecture#panini-cockpit",
        );

        let body_y = header_h + addr_h;
        // Left nav sidebar.
        canvas.fill_rect(0, body_y, nav_w, h - body_y, [24, 29, 40, 255]);
        canvas.fill_rect(nav_w, body_y, 2, h - body_y, [66, 86, 118, 255]);

        for (i, sec) in DOC_SECTIONS.iter().enumerate() {
            let iy = body_y + 18 + i as i32 * 42;
            if iy + 32 > h {
                break;
            }
            let active = i == self.selected_index % DOC_SECTIONS.len();
            if active {
                canvas.fill_rect(12, iy - 4, nav_w - 24, 32, [44, 74, 118, 255]);
            }
            canvas.draw_text(
                text,
                22,
                iy + 4,
                14.0,
                if active { [255, 255, 255] } else { [170, 185, 208] },
                sec,
            );
        }

        // Article body with scroll + interactive links.
        let art_x = nav_w + 36;
        let scroll_px = (self.scroll_lines * 28.0) as i32;
        let title_y = body_y + 24 - scroll_px;
        if title_y >= body_y {
            canvas.draw_text(
                text,
                art_x,
                title_y,
                24.0,
                [240, 245, 252],
                "Spatial Desktop — Architecture Overview",
            );
            canvas.fill_rect(art_x, title_y + 34, w - art_x - 36, 2, [58, 74, 102, 255]);
        }

        let paragraphs = [
            "General Panini (d=1.0) maps wide-FOV peripheral panels onto a vertical cylinder",
            "before stereographic projection, keeping vertical window borders strictly straight.",
            "",
            "1. Stationary Virtual Camera: Right-Click + Drag orbits smoothly via critical damping.",
            "2. Analytical Inverse Raycasting: Clicks unproject through General Panini to < 1 px.",
            "3. Contrast Adaptive Sharpening: Screen-space luma sharpening preserves crisp code.",
            "4. Adaptive LOD Throttling: Focused 60+ FPS, Peripheral 15-30 FPS, Off-Frustum 0-1 FPS.",
        ];
        for (i, line) in paragraphs.iter().enumerate() {
            let py = body_y + 78 + i as i32 * 30 - scroll_px;
            if py > body_y + 8 && py < h - 120 {
                canvas.draw_text(text, art_x, py, 15.0, [205, 215, 232], line);
            }
        }

        // Interactive link buttons at bottom of article.
        let links = [
            ("Read Panini Math Spec ->", art_x, h - 98, 250),
            ("Inspect WGC Pipeline ->", art_x + 274, h - 98, 250),
            ("Open Hotkey Guide ->", art_x + 548, h - 98, 220),
        ];
        for (idx, &(label, lx, ly, lw)) in links.iter().enumerate() {
            if lx + lw > w - 16 {
                continue;
            }
            let hovered = self
                .hover_px
                .map(|[hx, hy]| hx >= lx && hx <= lx + lw && hy >= ly && hy <= ly + 36)
                .unwrap_or(false);
            let bg = if hovered {
                [56, 112, 180, 255]
            } else if idx == self.selected_index % links.len() {
                [36, 62, 98, 255]
            } else {
                [28, 39, 58, 255]
            };
            canvas.fill_rect(lx, ly, lw, 36, bg);
            canvas.stroke_rect(lx, ly, lw, 36, 1, [96, 165, 250, 255]);
            canvas.draw_text(text, lx + 14, ly + 10, 14.0, [147, 210, 255], label);
        }

        // Footer bar.
        let note = format!(
            "Section: {}  |  Scroll {:.1}  |  {}",
            DOC_SECTIONS[self.selected_index % DOC_SECTIONS.len()],
            self.scroll_lines,
            self.last_interaction_note
        );
        canvas.draw_text(text, art_x, h - 34, 13.0, [140, 165, 195], &note);
    }

    fn render_terminal(&self, canvas: &mut Canvas, text: &mut TextRenderer, header_h: i32) {
        let w = self.metadata.pixel_size[0] as i32;
        let h = self.metadata.pixel_size[1] as i32;
        let status_h = 30;

        // Live telemetry header strip.
        canvas.fill_rect(0, header_h, w, 34, [20, 25, 34, 255]);
        let tele = format!(
            "pwsh 7.4  |  tick #{}  |  elapsed {:.2}s  |  scroll {:.1}  |  {}",
            self.tick_count,
            self.anim_time_secs,
            self.scroll_lines,
            self.last_interaction_note
        );
        canvas.draw_text(text, 20, header_h + 9, 13.0, [110, 231, 183], &tele);

        let log_y0 = header_h + 46;
        let row_h = 26;
        let visible_rows = ((h - status_h - log_y0) / row_h).max(1) as usize;
        let scroll = self.scroll_lines.floor() as usize;

        for row in 0..visible_rows {
            let idx = scroll + row;
            if idx >= TERMINAL_LOGS.len() {
                break;
            }
            let y = log_y0 + row as i32 * row_h;
            let (msg, col) = TERMINAL_LOGS[idx];
            if idx == self.selected_index {
                canvas.fill_rect(12, y - 3, w - 24, row_h, [28, 38, 52, 255]);
            }
            canvas.draw_text(text, 22, y, 14.0, col, msg);
        }

        // Live rolling telemetry row at the bottom.
        let prompt_y = h - status_h - 32;
        let cursor_on = ((self.anim_time_secs * 2.0) as u64) % 2 == 0;
        let prompt = format!(
            "PS C:\\spatial-desktop> [live tick={}] cargo build --release{}",
            self.tick_count,
            if cursor_on { " _" } else { "" }
        );
        canvas.draw_text(text, 22, prompt_y, 14.0, [125, 211, 252], &prompt);

        canvas.fill_rect(0, h - status_h, w, status_h, [20, 26, 36, 255]);
        canvas.draw_text(
            text,
            20,
            h - status_h + 7,
            13.0,
            [148, 163, 184],
            "PROFILE: release | TARGET: x86_64-pc-windows-msvc | BACKEND: Vulkan + DX12",
        );
    }

    fn render_activity_chat(&self, canvas: &mut Canvas, text: &mut TextRenderer, header_h: i32) {
        let w = self.metadata.pixel_size[0] as i32;
        let h = self.metadata.pixel_size[1] as i32;
        let chan_w = (w / 5).clamp(170, 240);

        // Channel list sidebar.
        canvas.fill_rect(0, header_h, chan_w, h - header_h, [33, 36, 46, 255]);
        canvas.draw_text(text, 16, header_h + 14, 13.0, [148, 163, 184], "SPATIAL CHANNELS");
        for (i, ch) in CHAT_CHANNELS.iter().enumerate() {
            let cy = header_h + 44 + i as i32 * 38;
            let active = i == self.selected_index % CHAT_CHANNELS.len();
            if active {
                canvas.fill_rect(10, cy - 4, chan_w - 20, 30, [56, 62, 82, 255]);
            }
            canvas.draw_text(
                text,
                20,
                cy + 3,
                14.0,
                if active { [248, 250, 252] } else { [160, 172, 190] },
                ch,
            );
        }

        // Right top: Live Telemetry Waveform / Activity Bars.
        let main_x = chan_w + 20;
        let main_w = (w - main_x - 24).max(100);
        let wave_y = header_h + 16;
        let wave_h = 200;
        canvas.fill_rect(main_x, wave_y, main_w, wave_h, [18, 22, 29, 255]);
        canvas.stroke_rect(main_x, wave_y, main_w, wave_h, 1, [54, 66, 88, 255]);
        canvas.draw_text(
            text,
            main_x + 16,
            wave_y + 12,
            15.0,
            [192, 132, 252],
            &format!(
                "GPU & Capture Telemetry Waveform (tick #{}, {:.2}s)",
                self.tick_count, self.anim_time_secs
            ),
        );

        let bar_count = 28;
        let bar_area_w = (main_w - 36).max(bar_count * 4);
        let step = bar_area_w / bar_count;
        let bar_w = (step - 4).max(4);
        let baseline_y = wave_y + wave_h - 22;
        for i in 0..bar_count {
            let phase = self.anim_time_secs * 3.2 + i as f32 * 0.42;
            let amp = (phase.sin() * 0.5 + 0.5) * 0.7 + ((phase * 0.37).cos() * 0.5 + 0.5) * 0.3;
            let bh = (amp * 116.0).round() as i32;
            let bx = main_x + 18 + i * step;
            let col = if i % 3 == 0 {
                [56, 189, 248, 235]
            } else if i % 3 == 1 {
                [167, 139, 250, 235]
            } else {
                [52, 211, 153, 235]
            };
            canvas.fill_rect(bx, baseline_y - bh, bar_w, bh, col);
        }

        // Right bottom: Chat messages feed.
        let chat_y0 = wave_y + wave_h + 22;
        let scroll = self.scroll_lines.floor() as usize;
        for (row, (author, msg, col)) in CHAT_MESSAGES.iter().skip(scroll).enumerate() {
            let y = chat_y0 + row as i32 * 52;
            if y + 40 > h - 18 {
                break;
            }
            canvas.draw_text(text, main_x, y, 14.0, *col, author);
            canvas.draw_text(text, main_x + 140, y, 14.0, [215, 222, 234], msg);
            canvas.fill_rect(main_x, y + 30, main_w, 1, [40, 44, 56, 255]);
        }
    }

    fn render_pointer_overlay(&self, canvas: &mut Canvas, text: &mut TextRenderer) {
        if let Some([hx, hy]) = self.hover_px {
            let header_h = header_height_px(self.metadata.pixel_size[1]);
            if hy > header_h {
                let w = self.metadata.pixel_size[0] as i32;
                canvas.fill_rect(0, (hy - 12).max(header_h), w, 24, [125, 211, 252, 18]);
            }
            canvas.stroke_circle(hx, hy, 10, [125, 211, 252, 220]);
            canvas.fill_rect(hx - 2, hy - 2, 5, 5, [255, 255, 255, 255]);
        }

        if let Some(click) = self.last_click {
            if click.age_secs < 0.75 {
                let t = (1.0 - click.age_secs / 0.75).clamp(0.0, 1.0);
                let radius = 12 + (click.age_secs * 28.0) as i32;
                let alpha = (t * 240.0) as u8;
                let [cx, cy] = click.px;
                canvas.stroke_circle(cx, cy, radius, [253, 224, 71, alpha]);
                let tag = format!("{:?}", click.button);
                canvas.draw_text(text, cx + 14, cy - 10, 12.0, [253, 224, 71], &tag);
            }
        }
    }
}

/// Computes the top chrome header height (~40px) matching `v < 0.055`.
#[inline]
pub fn header_height_px(window_height_px: u32) -> i32 {
    ((window_height_px as f32 * 0.052).round() as i32).clamp(28, 46)
}

const CODE_LINES: [(&str, [u8; 3]); 28] = [
    ("//! Spatial Desktop compositor entrypoint.", [106, 153, 85]),
    ("use spatial_camera::{OrbitCamera, ProjectionPreset};", [197, 134, 192]),
    ("use spatial_core::{WindowCaptureProvider, WindowFocusTier};", [197, 134, 192]),
    ("use spatial_wm::{LayoutPreset, SpatialWindowManager};", [197, 134, 192]),
    ("", [212, 212, 212]),
    ("pub struct CockpitApp {", [86, 156, 214]),
    ("    camera: OrbitCamera,", [156, 220, 254]),
    ("    wm: SpatialWindowManager,", [156, 220, 254]),
    ("    platform: Box<dyn WindowCaptureProvider>,", [156, 220, 254]),
    ("}", [212, 212, 212]),
    ("", [212, 212, 212]),
    ("impl CockpitApp {", [86, 156, 214]),
    ("    pub fn step_frame(&mut self, dt_secs: f32) {", [220, 220, 170]),
    ("        self.camera.update(dt_secs);", [212, 212, 212]),
    ("        let yaw = self.camera.yaw_rad();", [212, 212, 212]),
    ("        let hfov = self.camera.fov_deg().to_radians();", [212, 212, 212]),
    ("        self.wm.update_focus_tiers(yaw, hfov);", [78, 201, 176]),
    ("        for win in self.wm.windows() {", [197, 134, 192]),
    ("            let fps = win.focus_tier.recommended_capture_fps();", [212, 212, 212]),
    ("            let _ = self.platform.set_capture_throttle(win.metadata.id, fps);", [206, 145, 120]),
    ("        }", [212, 212, 212]),
    ("    }", [212, 212, 212]),
    ("}", [212, 212, 212]),
    ("", [212, 212, 212]),
    ("fn main() {", [86, 156, 214]),
    ("    // Launch 150-deg wide-FOV curved cockpit.", [106, 153, 85]),
    ("    println!(\"Spatial Desktop online\");", [206, 145, 120]),
    ("}", [212, 212, 212]),
];

const DOC_SECTIONS: [&str; 6] = [
    "1. Wide-FOV Cockpit",
    "2. General Panini Math",
    "3. Curved Panel Mesh",
    "4. Analytical Raycast",
    "5. WGC Zero-Copy Capture",
    "6. CAS Text Sharpening",
];

const TERMINAL_LOGS: [(&str, [u8; 3]); 22] = [
    ("PS C:\\Projects\\spatial-desktop> cargo build --release", [125, 211, 252]),
    ("   Compiling spatial-core v0.1.0", [160, 174, 192]),
    ("   Compiling spatial-camera v0.1.0", [160, 174, 192]),
    ("   Compiling spatial-scene v0.1.0", [160, 174, 192]),
    ("   Compiling spatial-renderer v0.1.0", [160, 174, 192]),
    ("   Compiling spatial-platform-mock v0.1.0", [160, 174, 192]),
    ("    Finished `release` profile [optimized] in 2.38s", [110, 231, 183]),
    ("[INFO] Vulkan primary adapter selected: RTX 2060 (wgpu 22.1)", [203, 213, 225]),
    ("[INFO] Surface configured: Bgra8UnormSrgb (16x Aniso + Mips)", [203, 213, 225]),
    ("[INFO] Spawned 4 mock surfaces across semicircular cockpit", [203, 213, 225]),
    ("[LOD]  win#1 FocusedPrimary     -> 60 FPS", [110, 231, 183]),
    ("[LOD]  win#2 PeripheralVisible  -> 30 FPS", [253, 224, 71]),
    ("[LOD]  win#3 PeripheralVisible  -> 30 FPS", [253, 224, 71]),
    ("[LOD]  win#4 OffFrustumParked   ->  0 FPS (paused)", [148, 163, 184]),
    ("[PASS] Panini roundtrip error < 1e-4 rad across 55..160 deg", [110, 231, 183]),
    ("[PASS] CAS luma sharpening active on focused panel", [110, 231, 183]),
    ("[INPUT] Right-Click + Drag -> Orbit camera", [190, 205, 220]),
    ("[INPUT] Alt + Scroll       -> Adjust panel depth", [190, 205, 220]),
    ("[INPUT] Ctrl + Scroll      -> Adjust panel curvature", [190, 205, 220]),
    ("[INPUT] Drag top grab bar  -> Reposition panel", [190, 205, 220]),
    ("[INPUT] Click [X] button   -> Close window surface", [190, 205, 220]),
    ("[OK]   Zero warnings, zero frame drops.", [134, 239, 172]),
];

const CHAT_CHANNELS: [&str; 4] = [
    "# general",
    "# panini-tuning",
    "# wgc-capture",
    "# telemetry-alerts",
];

const CHAT_MESSAGES: [(&str, &str, [u8; 3]); 7] = [
    ("@render-bot", "Panini d=1.0 vertical straightness verified at 150 deg FOV.", [56, 189, 248]),
    ("@wm-core", "Magnetic slot snap aligned 3 panels at -52 / 0 / +52 deg.", [167, 139, 250]),
    ("@perf-mon", "Frame time steady at 4.1 ms; 0 duplicate texture uploads.", [52, 211, 153]),
    ("@input-mux", "4 px right-drag hysteresis prevents accidental orbit jumps.", [253, 224, 71]),
    ("@render-bot", "16x anisotropic mipmaps + CAS keep 12px Rust code crisp.", [56, 189, 248]),
    ("@qa-mock", "All 4 procedural RGBA8 surfaces responding to hover/click/scroll.", [244, 114, 182]),
    ("@system", "Ready for Phase 4 Windows Graphics Capture zero-copy swap.", [148, 163, 184]),
];
