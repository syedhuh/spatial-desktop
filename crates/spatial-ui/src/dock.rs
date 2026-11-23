//! Spatial 3D frosted-glass Quick Launcher Dock (`P2-04`, `P6-01`).
//!
//! Renders a translucent visionOS-inspired glass pill bar curved gently below the
//! user's horizon, following `camera_yaw_rad` around 360 degrees with pinned app
//! launchers, Windows Start Menu access, layout switchers, fullscreen, and clean exit.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use fontdue::{Font, FontSettings};
use spatial_core::{SpatialWindowPose, WindowSurfaceId};

/// Reserved virtual surface ID for the in-3D Quick Launcher Dock texture/panel.
pub const DOCK_SURFACE_ID: WindowSurfaceId = WindowSurfaceId(0xD0CC_0001);

const DOCK_WIDTH: u32 = 1360;
const DOCK_HEIGHT: u32 = 116;
const BTN_TOP_PX: i32 = 18;
const BTN_BOTTOM_PX: i32 = 98;
const TEXT_PX_SIZE: f32 = 22.0;

/// Interactive action triggered by clicking a pill button on [`SpatialDock`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockAction {
    OpenStartMenu,
    LaunchApp {
        label: &'static str,
        target: &'static str,
    },
    SetCockpitLayout,
    SetSideBySideLayout,
    SetFree3dLayout,
    RecenterCamera,
    ToggleFullscreen,
    CleanExit,
}

#[derive(Debug, Clone, Copy)]
struct DockButtonDef {
    label: &'static str,
    accent: [u8; 3],
    group_divider_before: bool,
    layout_idx: Option<usize>,
    action: DockActionSpec,
}

#[derive(Debug, Clone, Copy)]
enum DockActionSpec {
    OpenStartMenu,
    LaunchApp(&'static str),
    SetCockpitLayout,
    SetSideBySideLayout,
    SetFree3dLayout,
    RecenterCamera,
    ToggleFullscreen,
    CleanExit,
}

impl DockActionSpec {
    fn to_action(self, label: &'static str) -> DockAction {
        match self {
            Self::OpenStartMenu => DockAction::OpenStartMenu,
            Self::LaunchApp(target) => DockAction::LaunchApp { label, target },
            Self::SetCockpitLayout => DockAction::SetCockpitLayout,
            Self::SetSideBySideLayout => DockAction::SetSideBySideLayout,
            Self::SetFree3dLayout => DockAction::SetFree3dLayout,
            Self::RecenterCamera => DockAction::RecenterCamera,
            Self::ToggleFullscreen => DockAction::ToggleFullscreen,
            Self::CleanExit => DockAction::CleanExit,
        }
    }
}

const DEFAULT_BUTTONS: &[DockButtonDef] = &[
    DockButtonDef {
        label: "Start",
        accent: [56, 189, 248],
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::OpenStartMenu,
    },
    DockButtonDef {
        label: "Vivaldi",
        accent: [244, 63, 94],
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::LaunchApp("vivaldi"),
    },
    DockButtonDef {
        label: "Spotify",
        accent: [34, 197, 94],
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::LaunchApp("spotify"),
    },
    DockButtonDef {
        label: "Files",
        accent: [245, 158, 11],
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::LaunchApp("explorer.exe"),
    },
    DockButtonDef {
        label: "Terminal",
        accent: [129, 140, 248],
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::LaunchApp("wt.exe"),
    },
    DockButtonDef {
        label: "Settings",
        accent: [148, 163, 184],
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::LaunchApp("ms-settings:"),
    },
    DockButtonDef {
        label: "Cockpit",
        accent: [56, 189, 248],
        group_divider_before: true,
        layout_idx: Some(0),
        action: DockActionSpec::SetCockpitLayout,
    },
    DockButtonDef {
        label: "2-Slot",
        accent: [56, 189, 248],
        group_divider_before: false,
        layout_idx: Some(1),
        action: DockActionSpec::SetSideBySideLayout,
    },
    DockButtonDef {
        label: "Free 3D",
        accent: [56, 189, 248],
        group_divider_before: false,
        layout_idx: Some(2),
        action: DockActionSpec::SetFree3dLayout,
    },
    DockButtonDef {
        label: "Center",
        accent: [167, 139, 250],
        group_divider_before: true,
        layout_idx: None,
        action: DockActionSpec::RecenterCamera,
    },
    DockButtonDef {
        label: "Full",
        accent: [96, 165, 250],
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::ToggleFullscreen,
    },
    DockButtonDef {
        label: "Exit",
        accent: [239, 68, 68],
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::CleanExit,
    },
];

struct DockButtonRect {
    x0: i32,
    x1: i32,
    def: DockButtonDef,
}

fn compute_button_rects() -> (Vec<DockButtonRect>, Vec<i32>) {
    let mut rects = Vec::with_capacity(DEFAULT_BUTTONS.len());
    let mut dividers = Vec::new();
    let pad_x = 24;
    let gap = 10;
    let divider_extra = 16;

    let count = DEFAULT_BUTTONS.len() as i32;
    let divider_count = DEFAULT_BUTTONS
        .iter()
        .filter(|b| b.group_divider_before)
        .count() as i32;
    let total_gaps = (count - 1) * gap + divider_count * divider_extra;
    let avail = (DOCK_WIDTH as i32) - 2 * pad_x - total_gaps;
    let btn_w = avail / count;

    let mut x = pad_x;
    for def in DEFAULT_BUTTONS {
        if def.group_divider_before {
            dividers.push(x + (gap + divider_extra) / 2 - gap / 2);
            x += divider_extra;
        }
        rects.push(DockButtonRect {
            x0: x,
            x1: x + btn_w,
            def: *def,
        });
        x += btn_w + gap;
    }
    (rects, dividers)
}

struct CachedGlyph {
    width: usize,
    height: usize,
    xmin: i32,
    ymin: i32,
    advance_width: f32,
    bitmap: Vec<u8>,
}

struct DockTextRasterizer {
    font: Option<Font>,
    glyphs: HashMap<char, CachedGlyph>,
}

impl DockTextRasterizer {
    fn load() -> Self {
        let candidates = [
            "C:/Windows/Fonts/segoeuib.ttf",
            "C:/Windows/Fonts/segoeui.ttf",
            "C:/Windows/Fonts/consolab.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
        ];
        for path in candidates {
            if Path::new(path).exists() {
                if let Ok(bytes) = fs::read(path) {
                    if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                        return Self {
                            font: Some(font),
                            glyphs: HashMap::new(),
                        };
                    }
                }
            }
        }
        Self {
            font: None,
            glyphs: HashMap::new(),
        }
    }

    fn measure_width(&mut self, text: &str) -> i32 {
        let Some(ref font) = self.font else {
            return (text.chars().count() as i32) * 14;
        };
        let mut w = 0.0f32;
        for ch in text.chars() {
            let glyph = self.glyphs.entry(ch).or_insert_with(|| {
                let (metrics, bitmap) = font.rasterize(ch, TEXT_PX_SIZE);
                CachedGlyph {
                    width: metrics.width,
                    height: metrics.height,
                    xmin: metrics.xmin,
                    ymin: metrics.ymin,
                    advance_width: metrics.advance_width,
                    bitmap,
                }
            });
            w += glyph.advance_width;
        }
        w.round() as i32
    }

    fn draw_centered(&mut self, buf: &mut [u8], w: u32, h: u32, cx: i32, cy: i32, text: &str, color: [u8; 3]) {
        let text_w = self.measure_width(text);
        let start_x = cx - text_w / 2;

        let Some(ref font) = self.font else {
            draw_bitmap_fallback(buf, w, h, start_x, cy - 7, text, color);
            return;
        };

        let baseline_y = cy + (TEXT_PX_SIZE * 0.34) as i32;
        let mut cursor_x = start_x as f32;

        for ch in text.chars() {
            let glyph = self.glyphs.entry(ch).or_insert_with(|| {
                let (metrics, bitmap) = font.rasterize(ch, TEXT_PX_SIZE);
                CachedGlyph {
                    width: metrics.width,
                    height: metrics.height,
                    xmin: metrics.xmin,
                    ymin: metrics.ymin,
                    advance_width: metrics.advance_width,
                    bitmap,
                }
            });

            let gx0 = cursor_x.round() as i32 + glyph.xmin;
            let gy0 = baseline_y - (glyph.height as i32) - glyph.ymin;

            for row in 0..glyph.height {
                let py = gy0 + row as i32;
                if py < 0 || py >= h as i32 {
                    continue;
                }
                for col in 0..glyph.width {
                    let px = gx0 + col as i32;
                    if px < 0 || px >= w as i32 {
                        continue;
                    }
                    let cov = glyph.bitmap[row * glyph.width + col];
                    if cov == 0 {
                        continue;
                    }
                    blend_pixel(buf, w, px as u32, py as u32, color, cov);
                }
            }
            cursor_x += glyph.advance_width;
        }
    }
}

#[inline]
fn blend_pixel(buf: &mut [u8], w: u32, x: u32, y: u32, rgb: [u8; 3], alpha: u8) {
    let idx = ((y * w + x) * 4) as usize;
    let a = alpha as u16;
    let inv = 255 - a;
    buf[idx] = ((buf[idx] as u16 * inv + rgb[0] as u16 * a) / 255) as u8;
    buf[idx + 1] = ((buf[idx + 1] as u16 * inv + rgb[1] as u16 * a) / 255) as u8;
    buf[idx + 2] = ((buf[idx + 2] as u16 * inv + rgb[2] as u16 * a) / 255) as u8;
    buf[idx + 3] = buf[idx + 3].max(alpha);
}

fn fill_rounded_rect_rgba(
    buf: &mut [u8],
    buf_w: u32,
    buf_h: u32,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    radius: f32,
    color: [u8; 4],
) {
    let cx = 0.5 * (x0 + x1) as f32;
    let cy = 0.5 * (y0 + y1) as f32;
    let hx = 0.5 * (x1 - x0) as f32;
    let hy = 0.5 * (y1 - y0) as f32;
    let r = radius.min(hx).min(hy);

    let px0 = x0.max(0);
    let py0 = y0.max(0);
    let px1 = x1.min(buf_w as i32);
    let py1 = y1.min(buf_h as i32);

    for py in py0..py1 {
        let dy = (py as f32 + 0.5 - cy).abs() - (hy - r);
        for px in px0..px1 {
            let dx = (px as f32 + 0.5 - cx).abs() - (hx - r);
            let outside = dx.max(0.0).hypot(dy.max(0.0));
            let inside = dx.max(dy).min(0.0);
            let sd = outside + inside - r;
            if sd > 0.75 {
                continue;
            }
            let cov = (0.75 - sd).clamp(0.0, 1.0);
            let a = ((color[3] as f32) * cov).round() as u8;
            if a == 0 {
                continue;
            }
            let idx = ((py as u32 * buf_w + px as u32) * 4) as usize;
            let src_a = a as u16;
            let inv_a = 255 - src_a;
            buf[idx] = ((buf[idx] as u16 * inv_a + color[0] as u16 * src_a) / 255) as u8;
            buf[idx + 1] = ((buf[idx + 1] as u16 * inv_a + color[1] as u16 * src_a) / 255) as u8;
            buf[idx + 2] = ((buf[idx + 2] as u16 * inv_a + color[2] as u16 * src_a) / 255) as u8;
            buf[idx + 3] = buf[idx + 3].saturating_add(((inv_a * src_a) / 255) as u8).max(a);
        }
    }
}

fn draw_bitmap_fallback(buf: &mut [u8], w: u32, h: u32, x0: i32, y0: i32, text: &str, color: [u8; 3]) {
    let mut cx = x0;
    for _ch in text.chars() {
        for dy in 0..10 {
            let py = y0 + dy;
            if py < 0 || py >= h as i32 {
                continue;
            }
            for dx in 0..8 {
                let px = cx + dx;
                if px < 0 || px >= w as i32 {
                    continue;
                }
                if dy == 0 || dy == 9 || dx == 0 || dx == 7 {
                    blend_pixel(buf, w, px as u32, py as u32, color, 200);
                }
            }
        }
        cx += 12;
    }
}

/// Interactive frosted-glass 3D Quick Launcher & Workspace Control Dock (`P2-04`, `P6-01`).
pub struct SpatialDock {
    buttons: Vec<DockButtonRect>,
    dividers: Vec<i32>,
    hovered_index: Option<usize>,
    active_layout_idx: usize,
    pixels: Vec<u8>,
    cached_arc: Arc<[u8]>,
    rasterizer: DockTextRasterizer,
    frame_seq: u64,
    dirty: bool,
}

impl Default for SpatialDock {
    fn default() -> Self {
        Self::new()
    }
}

impl SpatialDock {
    /// Creates a new frosted-glass 3D Dock at `1360x116` resolution.
    pub fn new() -> Self {
        let (buttons, dividers) = compute_button_rects();
        let len = (DOCK_WIDTH * DOCK_HEIGHT * 4) as usize;
        Self {
            buttons,
            dividers,
            hovered_index: None,
            active_layout_idx: 0,
            pixels: vec![0u8; len],
            cached_arc: Arc::from(vec![0u8; len].into_boxed_slice()),
            rasterizer: DockTextRasterizer::load(),
            frame_seq: 0,
            dirty: true,
        }
    }

    /// Texture pixel dimensions `[width, height]`.
    pub fn pixel_size(&self) -> [u32; 2] {
        [DOCK_WIDTH, DOCK_HEIGHT]
    }

    /// Returns the world-space spherical pose anchored gently below the user's current view yaw.
    pub fn pose(&self, camera_yaw_rad: f32) -> SpatialWindowPose {
        SpatialWindowPose {
            azimuth_rad: camera_yaw_rad,
            elevation_rad: (-22.0_f32).to_radians(),
            radius_m: 1.06,
            local_yaw_tilt_rad: 0.0,
            local_pitch_tilt_rad: -0.18,
            size_m: [0.88, 0.075],
            curvature: 0.32,
        }
        .clamped()
    }

    /// Updates which layout pill (`0=Cockpit`, `1=2-Slot`, `2=Free3d`) is highlighted.
    pub fn set_active_layout(&mut self, idx: usize) {
        if self.active_layout_idx != idx {
            self.active_layout_idx = idx;
            self.dirty = true;
        }
    }

    /// Maps a panel UV hit in `[0, 1]^2` onto a Dock button index and [`DockAction`].
    pub fn hit_test(&self, u: f32, v: f32) -> Option<(usize, DockAction)> {
        let px = (u * DOCK_WIDTH as f32) as i32;
        let py = (v * DOCK_HEIGHT as f32) as i32;
        if !(8..(DOCK_HEIGHT as i32 - 8)).contains(&py) {
            return None;
        }
        for (idx, btn) in self.buttons.iter().enumerate() {
            if px >= btn.x0 && px <= btn.x1 {
                return Some((idx, btn.def.action.to_action(btn.def.label)));
            }
        }
        None
    }

    /// Updates hover highlight from current normalized Dock UV (if pointed at), marking dirty only on change.
    pub fn set_hovered_uv(&mut self, uv: Option<(f32, f32)>) -> Option<usize> {
        let next = uv.and_then(|(u, v)| self.hit_test(u, v).map(|(idx, _)| idx));
        if self.hovered_index != next {
            self.hovered_index = next;
            self.dirty = true;
        }
        self.hovered_index
    }

    /// Re-rasterizes the frosted-glass Dock texture only when state (`hover`, `layout`) changed.
    pub fn render_if_dirty(&mut self) -> Option<(Arc<[u8]>, u32, u32, u64)> {
        if !self.dirty {
            return None;
        }

        let buf = &mut self.pixels;
        buf.fill(0);

        // Translucent visionOS-style slate glass backdrop.
        fill_rounded_rect_rgba(
            buf,
            DOCK_WIDTH,
            DOCK_HEIGHT,
            0,
            0,
            DOCK_WIDTH as i32,
            DOCK_HEIGHT as i32,
            26.0,
            [12, 18, 30, 214],
        );

        // Subtle inner top specular rim along the glass pill.
        fill_rounded_rect_rgba(
            buf,
            DOCK_WIDTH,
            DOCK_HEIGHT,
            10,
            4,
            DOCK_WIDTH as i32 - 10,
            10,
            3.0,
            [180, 220, 255, 34],
        );

        // Category dividers separating Apps / Layouts / Controls.
        for &dx in &self.dividers {
            fill_rounded_rect_rgba(
                buf,
                DOCK_WIDTH,
                DOCK_HEIGHT,
                dx,
                26,
                dx + 2,
                DOCK_HEIGHT as i32 - 26,
                1.0,
                [148, 163, 184, 70],
            );
        }

        for (idx, btn) in self.buttons.iter().enumerate() {
            let hovered = self.hovered_index == Some(idx);
            let active_layout = btn.def.layout_idx == Some(self.active_layout_idx);
            let fill = if hovered {
                [38, 60, 96, 238]
            } else if active_layout {
                [26, 48, 82, 228]
            } else {
                [20, 30, 48, 198]
            };

            fill_rounded_rect_rgba(
                buf,
                DOCK_WIDTH,
                DOCK_HEIGHT,
                btn.x0,
                BTN_TOP_PX,
                btn.x1,
                BTN_BOTTOM_PX,
                14.0,
                fill,
            );

            // Top accent indicator bar on each frosted button.
            let acc = btn.def.accent;
            let bar_alpha = if hovered || active_layout { 255 } else { 185 };
            fill_rounded_rect_rgba(
                buf,
                DOCK_WIDTH,
                DOCK_HEIGHT,
                btn.x0 + 14,
                BTN_TOP_PX + 6,
                btn.x1 - 14,
                BTN_TOP_PX + 10,
                2.0,
                [acc[0], acc[1], acc[2], bar_alpha],
            );

            let text_col = if hovered || active_layout {
                [248, 250, 252]
            } else {
                [214, 224, 238]
            };
            let cx = (btn.x0 + btn.x1) / 2;
            let cy = (BTN_TOP_PX + BTN_BOTTOM_PX) / 2 + 4;
            self.rasterizer
                .draw_centered(buf, DOCK_WIDTH, DOCK_HEIGHT, cx, cy, btn.def.label, text_col);
        }

        self.frame_seq = self.frame_seq.wrapping_add(1).max(1);
        self.dirty = false;
        self.cached_arc = Arc::from(self.pixels.as_slice());
        Some((Arc::clone(&self.cached_arc), DOCK_WIDTH, DOCK_HEIGHT, self.frame_seq))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_hit_tests_all_buttons_and_tracks_dirty_hover() {
        let mut dock = SpatialDock::new();
        assert_eq!(dock.pixel_size(), [DOCK_WIDTH, DOCK_HEIGHT]);

        // Hit Start (leftmost pill) and Exit (rightmost pill).
        let (first_idx, first_act) = dock.hit_test(0.05, 0.5).expect("should hit Start button");
        assert_eq!(first_idx, 0);
        assert_eq!(first_act, DockAction::OpenStartMenu);

        let (last_idx, last_act) = dock.hit_test(0.95, 0.5).expect("should hit Exit button");
        assert_eq!(last_idx, DEFAULT_BUTTONS.len() - 1);
        assert_eq!(last_act, DockAction::CleanExit);

        // Hover triggers dirty flag only when changed.
        let first_render = dock.render_if_dirty();
        assert!(first_render.is_some());
        assert!(dock.render_if_dirty().is_none());

        assert_eq!(dock.set_hovered_uv(Some((0.05, 0.5))), Some(0));
        assert!(dock.render_if_dirty().is_some());
        assert_eq!(dock.set_hovered_uv(Some((0.05, 0.5))), Some(0));
        assert!(dock.render_if_dirty().is_none());
    }

    #[test]
    fn dock_renders_translucent_frosted_rgba_buffer() {
        let mut dock = SpatialDock::new();
        let (pixels, w, h, seq) = dock.render_if_dirty().expect("initial dock render");
        assert_eq!(w, DOCK_WIDTH);
        assert_eq!(h, DOCK_HEIGHT);
        assert_eq!(seq, 1);
        assert_eq!(pixels.len(), (w * h * 4) as usize);

        // Rounded outer corner pixel at (0, 0) should be transparent (alpha 0),
        // while center glass pixel should be translucent (alpha ~ 198..230).
        assert_eq!(pixels[3], 0);
        let center_idx = (((h / 2) * w + (w / 2)) * 4) as usize;
        assert!(pixels[center_idx + 3] >= 180 && pixels[center_idx + 3] <= 245);
    }
}
