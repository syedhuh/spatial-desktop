//! Spatial 3D visionOS-inspired frosted-glass Quick Launcher Dock (`P2-04`, `P6-01`).
//!
//! Renders a translucent floating glass capsule gently curved below the user's gaze,
//! tracking `camera_yaw_rad` around 360 degrees with crisp vector icon glyphs, pinned
//! app launchers, Windows Start Menu access, layout pills, fullscreen toggle, and clean exit.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use fontdue::{Font, FontSettings};
use spatial_core::{SpatialWindowPose, WindowSurfaceId};

/// Reserved virtual surface ID for the in-3D Quick Launcher Dock texture/panel.
pub const DOCK_SURFACE_ID: WindowSurfaceId = WindowSurfaceId(0xD0CC_0001);

const DOCK_WIDTH: u32 = 1440;
const DOCK_HEIGHT: u32 = 200;
const CAPSULE_TOP: i32 = 56;
const CAPSULE_BOTTOM: i32 = 144;
const PILL_TOP_PX: i32 = 66;
const PILL_BOTTOM_PX: i32 = 134;
const TEXT_PX_SIZE: f32 = 20.0;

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
enum IconKind {
    StartGrid,
    BrowserRing,
    AudioWaves,
    Folder,
    TerminalPrompt,
    SettingsGear,
    Layout3Slot,
    Layout2Slot,
    LayoutFree3d,
    Reticle,
    FullscreenFrame,
    PowerExit,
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

#[derive(Debug, Clone, Copy)]
struct DockButtonDef {
    label: &'static str,
    accent: [u8; 3],
    icon: IconKind,
    group_divider_before: bool,
    layout_idx: Option<usize>,
    action: DockActionSpec,
}

const DEFAULT_BUTTONS: &[DockButtonDef] = &[
    DockButtonDef {
        label: "Start",
        accent: [56, 189, 248],
        icon: IconKind::StartGrid,
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::OpenStartMenu,
    },
    DockButtonDef {
        label: "Vivaldi",
        accent: [251, 113, 133],
        icon: IconKind::BrowserRing,
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::LaunchApp("vivaldi"),
    },
    DockButtonDef {
        label: "Spotify",
        accent: [74, 222, 128],
        icon: IconKind::AudioWaves,
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::LaunchApp("spotify:"),
    },
    DockButtonDef {
        label: "Files",
        accent: [251, 191, 36],
        icon: IconKind::Folder,
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::LaunchApp("explorer.exe"),
    },
    DockButtonDef {
        label: "Term",
        accent: [165, 180, 252],
        icon: IconKind::TerminalPrompt,
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::LaunchApp("wt.exe"),
    },
    DockButtonDef {
        label: "Settings",
        accent: [148, 163, 184],
        icon: IconKind::SettingsGear,
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::LaunchApp("ms-settings:"),
    },
    DockButtonDef {
        label: "Cockpit",
        accent: [56, 189, 248],
        icon: IconKind::Layout3Slot,
        group_divider_before: true,
        layout_idx: Some(0),
        action: DockActionSpec::SetCockpitLayout,
    },
    DockButtonDef {
        label: "2-Slot",
        accent: [56, 189, 248],
        icon: IconKind::Layout2Slot,
        group_divider_before: false,
        layout_idx: Some(1),
        action: DockActionSpec::SetSideBySideLayout,
    },
    DockButtonDef {
        label: "Free 3D",
        accent: [56, 189, 248],
        icon: IconKind::LayoutFree3d,
        group_divider_before: false,
        layout_idx: Some(2),
        action: DockActionSpec::SetFree3dLayout,
    },
    DockButtonDef {
        label: "Center",
        accent: [192, 132, 252],
        icon: IconKind::Reticle,
        group_divider_before: true,
        layout_idx: None,
        action: DockActionSpec::RecenterCamera,
    },
    DockButtonDef {
        label: "Full",
        accent: [96, 165, 250],
        icon: IconKind::FullscreenFrame,
        group_divider_before: false,
        layout_idx: None,
        action: DockActionSpec::ToggleFullscreen,
    },
    DockButtonDef {
        label: "Exit",
        accent: [248, 113, 113],
        icon: IconKind::PowerExit,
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
    let pad_x = 26;
    let gap = 6;
    let divider_extra = 20;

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
            dividers.push(x + divider_extra / 2 - gap / 2);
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
            "C:/Windows/Fonts/seguisb.ttf",
            "C:/Windows/Fonts/segoeui.ttf",
            "C:/Windows/Fonts/segoeuib.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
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
            return (text.chars().count() as i32) * 11;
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

    fn draw_text_left(
        &mut self,
        buf: &mut [u8],
        w: u32,
        h: u32,
        start_x: i32,
        cy: i32,
        text: &str,
        color: [u8; 3],
    ) {
        let Some(ref font) = self.font else {
            draw_bitmap_fallback(buf, w, h, start_x, cy - 6, text, color);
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
                    if cov > 0 {
                        blend_pixel(buf, w, px as u32, py as u32, color, cov);
                    }
                }
            }
            cursor_x += glyph.advance_width;
        }
    }
}

#[inline]
fn blend_pixel(buf: &mut [u8], w: u32, x: u32, y: u32, rgb: [u8; 3], alpha: u8) {
    if alpha == 0 {
        return;
    }
    let idx = ((y * w + x) * 4) as usize;
    let a = alpha as u16;
    let inv = 255 - a;
    buf[idx] = ((buf[idx] as u16 * inv + rgb[0] as u16 * a) / 255) as u8;
    buf[idx + 1] = ((buf[idx + 1] as u16 * inv + rgb[1] as u16 * a) / 255) as u8;
    buf[idx + 2] = ((buf[idx + 2] as u16 * inv + rgb[2] as u16 * a) / 255) as u8;
    buf[idx + 3] = buf[idx + 3].max(alpha);
}

fn fill_glass_capsule(
    buf: &mut [u8],
    buf_w: u32,
    y0: u32,
    y1: u32,
    top_col: [u8; 4],
    bot_col: [u8; 4],
    rim_col: [u8; 4],
) {
    let cap_h = y1.saturating_sub(y0).max(1);
    let cx = 0.5 * buf_w as f32;
    let cy = 0.5 * (y0 + y1) as f32;
    let hx = cx - 2.0;
    let hy = 0.5 * cap_h as f32 - 1.0;
    let r = hy;

    for py in y0..y1 {
        let rel_y = py - y0;
        let t = rel_y as f32 / cap_h.saturating_sub(1).max(1) as f32;
        let base_r = top_col[0] as f32 * (1.0 - t) + bot_col[0] as f32 * t;
        let base_g = top_col[1] as f32 * (1.0 - t) + bot_col[1] as f32 * t;
        let base_b = top_col[2] as f32 * (1.0 - t) + bot_col[2] as f32 * t;
        let base_a = top_col[3] as f32 * (1.0 - t) + bot_col[3] as f32 * t;
        let sheen = if rel_y < 20 { (1.0 - rel_y as f32 / 20.0) * 16.0 } else { 0.0 };

        let dy = (py as f32 + 0.5 - cy).abs() - (hy - r);
        for px in 0..buf_w {
            let dx = (px as f32 + 0.5 - cx).abs() - (hx - r);
            let sd = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
            if sd > 1.0 {
                continue;
            }
            let edge_cov = (1.0 - sd).clamp(0.0, 1.0);
            let rim_factor = if sd > -2.0 {
                ((sd + 2.0) / 1.5).clamp(0.0, 1.0) * (rim_col[3] as f32 / 255.0)
            } else {
                0.0
            };

            let r_out = (base_r + sheen) * (1.0 - rim_factor) + rim_col[0] as f32 * rim_factor;
            let g_out = (base_g + sheen) * (1.0 - rim_factor) + rim_col[1] as f32 * rim_factor;
            let b_out = (base_b + sheen) * (1.0 - rim_factor) + rim_col[2] as f32 * rim_factor;
            let a_out = (base_a + rim_factor * 40.0).min(242.0) * edge_cov;

            let idx = ((py * buf_w + px) * 4) as usize;
            buf[idx] = r_out.clamp(0.0, 255.0) as u8;
            buf[idx + 1] = g_out.clamp(0.0, 255.0) as u8;
            buf[idx + 2] = b_out.clamp(0.0, 255.0) as u8;
            buf[idx + 3] = a_out.clamp(0.0, 255.0) as u8;
        }
    }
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

    for py in y0.max(0)..y1.min(buf_h as i32) {
        let dy = (py as f32 + 0.5 - cy).abs() - (hy - r);
        for px in x0.max(0)..x1.min(buf_w as i32) {
            let dx = (px as f32 + 0.5 - cx).abs() - (hx - r);
            let sd = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
            if sd > 0.75 {
                continue;
            }
            let cov = (0.75 - sd).clamp(0.0, 1.0);
            let a = ((color[3] as f32) * cov).round() as u8;
            blend_pixel(buf, buf_w, px as u32, py as u32, [color[0], color[1], color[2]], a);
        }
    }
}

fn fill_disc(buf: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, radius: f32, color: [u8; 3], alpha: u8) {
    let x0 = (cx - radius - 1.0).floor().max(0.0) as i32;
    let y0 = (cy - radius - 1.0).floor().max(0.0) as i32;
    let x1 = (cx + radius + 1.5).ceil().min(w as f32) as i32;
    let y1 = (cy + radius + 1.5).ceil().min(h as f32) as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            let dist = ((px as f32 + 0.5) - cx).hypot((py as f32 + 0.5) - cy);
            let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(buf, w, px as u32, py as u32, color, ((alpha as f32) * cov) as u8);
            }
        }
    }
}

fn fill_ring(
    buf: &mut [u8],
    w: u32,
    h: u32,
    cx: f32,
    cy: f32,
    r_mid: f32,
    half_thick: f32,
    color: [u8; 3],
    alpha: u8,
) {
    let outer = r_mid + half_thick + 1.5;
    let x0 = (cx - outer).floor().max(0.0) as i32;
    let y0 = (cy - outer).floor().max(0.0) as i32;
    let x1 = (cx + outer).ceil().min(w as f32) as i32;
    let y1 = (cy + outer).ceil().min(h as f32) as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            let dist = ((px as f32 + 0.5) - cx).hypot((py as f32 + 0.5) - cy);
            let cov = (half_thick + 0.5 - (dist - r_mid).abs()).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(buf, w, px as u32, py as u32, color, ((alpha as f32) * cov) as u8);
            }
        }
    }
}

fn draw_icon_glyph(buf: &mut [u8], w: u32, h: u32, kind: IconKind, cx: i32, cy: i32, accent: [u8; 3]) {
    let fcx = cx as f32;
    let fcy = cy as f32;
    match kind {
        IconKind::StartGrid => {
            for r in [(-7, -1), (1, 7)] {
                for c in [(-7, -1), (1, 7)] {
                    fill_rounded_rect_rgba(buf, w, h, cx + c.0, cy + r.0, cx + c.1, cy + r.1, 1.5, [accent[0], accent[1], accent[2], 235]);
                }
            }
        }
        IconKind::BrowserRing => {
            fill_ring(buf, w, h, fcx, fcy, 6.5, 1.8, accent, 240);
            fill_disc(buf, w, h, fcx, fcy, 2.5, accent, 245);
        }
        IconKind::AudioWaves => {
            fill_disc(buf, w, h, fcx, fcy, 8.0, accent, 42);
            fill_rounded_rect_rgba(buf, w, h, cx - 5, cy - 4, cx + 5, cy - 2, 1.0, [accent[0], accent[1], accent[2], 245]);
            fill_rounded_rect_rgba(buf, w, h, cx - 4, cy - 1, cx + 4, cy + 1, 1.0, [accent[0], accent[1], accent[2], 230]);
            fill_rounded_rect_rgba(buf, w, h, cx - 3, cy + 2, cx + 3, cy + 4, 1.0, [accent[0], accent[1], accent[2], 210]);
        }
        IconKind::Folder => {
            fill_rounded_rect_rgba(buf, w, h, cx - 7, cy - 6, cx - 1, cy - 3, 1.5, [accent[0], accent[1], accent[2], 240]);
            fill_rounded_rect_rgba(buf, w, h, cx - 7, cy - 4, cx + 7, cy + 6, 2.0, [accent[0], accent[1], accent[2], 225]);
        }
        IconKind::TerminalPrompt => {
            fill_rounded_rect_rgba(buf, w, h, cx - 7, cy - 6, cx + 7, cy + 6, 2.5, [accent[0], accent[1], accent[2], 52]);
            fill_rounded_rect_rgba(buf, w, h, cx - 4, cy - 3, cx - 1, cy - 1, 0.8, [accent[0], accent[1], accent[2], 245]);
            fill_rounded_rect_rgba(buf, w, h, cx - 2, cy - 1, cx, cy + 1, 0.8, [accent[0], accent[1], accent[2], 245]);
            fill_rounded_rect_rgba(buf, w, h, cx - 4, cy + 1, cx - 1, cy + 3, 0.8, [accent[0], accent[1], accent[2], 245]);
            fill_rounded_rect_rgba(buf, w, h, cx + 1, cy + 2, cx + 5, cy + 4, 0.8, [accent[0], accent[1], accent[2], 240]);
        }
        IconKind::SettingsGear => {
            fill_ring(buf, w, h, fcx, fcy, 5.5, 1.7, accent, 235);
            fill_disc(buf, w, h, fcx, fcy, 2.0, accent, 220);
        }
        IconKind::Layout3Slot => {
            fill_rounded_rect_rgba(buf, w, h, cx - 8, cy - 4, cx - 4, cy + 4, 1.0, [accent[0], accent[1], accent[2], 200]);
            fill_rounded_rect_rgba(buf, w, h, cx - 2, cy - 5, cx + 2, cy + 5, 1.0, [accent[0], accent[1], accent[2], 245]);
            fill_rounded_rect_rgba(buf, w, h, cx + 4, cy - 4, cx + 8, cy + 4, 1.0, [accent[0], accent[1], accent[2], 200]);
        }
        IconKind::Layout2Slot => {
            fill_rounded_rect_rgba(buf, w, h, cx - 7, cy - 5, cx - 1, cy + 5, 1.2, [accent[0], accent[1], accent[2], 235]);
            fill_rounded_rect_rgba(buf, w, h, cx + 1, cy - 5, cx + 7, cy + 5, 1.2, [accent[0], accent[1], accent[2], 235]);
        }
        IconKind::LayoutFree3d => {
            fill_rounded_rect_rgba(buf, w, h, cx - 7, cy - 6, cx, cy + 2, 1.2, [accent[0], accent[1], accent[2], 220]);
            fill_rounded_rect_rgba(buf, w, h, cx - 1, cy - 2, cx + 7, cy + 6, 1.2, [accent[0], accent[1], accent[2], 245]);
        }
        IconKind::Reticle => {
            fill_ring(buf, w, h, fcx, fcy, 6.0, 1.4, accent, 235);
            fill_disc(buf, w, h, fcx, fcy, 2.0, accent, 245);
        }
        IconKind::FullscreenFrame => {
            fill_rounded_rect_rgba(buf, w, h, cx - 7, cy - 5, cx + 7, cy + 5, 1.5, [accent[0], accent[1], accent[2], 60]);
            fill_rounded_rect_rgba(buf, w, h, cx - 7, cy - 5, cx - 2, cy - 3, 0.8, [accent[0], accent[1], accent[2], 245]);
            fill_rounded_rect_rgba(buf, w, h, cx + 2, cy + 3, cx + 7, cy + 5, 0.8, [accent[0], accent[1], accent[2], 245]);
        }
        IconKind::PowerExit => {
            fill_ring(buf, w, h, fcx, fcy + 1.0, 5.5, 1.6, accent, 240);
            fill_rounded_rect_rgba(buf, w, h, cx - 1, cy - 7, cx + 1, cy + 1, 0.8, [accent[0], accent[1], accent[2], 250]);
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
            for dx in 0..7 {
                let px = cx + dx;
                if px < 0 || px >= w as i32 {
                    continue;
                }
                if dy == 0 || dy == 9 || dx == 0 || dx == 6 {
                    blend_pixel(buf, w, px as u32, py as u32, color, 200);
                }
            }
        }
        cx += 10;
    }
}

/// Interactive visionOS-style frosted-glass 3D Quick Launcher & Workspace Control Dock (`P2-04`, `P6-01`).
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
    /// Creates a new frosted-glass 3D Dock at `1440x92` resolution.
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
    /// Matches the `1440x200` (`7.2:1`) canvas 1-to-1 while respecting `SpatialWindowPose::clamped()`.
    pub fn pose(&self, camera_yaw_rad: f32) -> SpatialWindowPose {
        SpatialWindowPose {
            azimuth_rad: camera_yaw_rad,
            elevation_rad: (-23.5_f32).to_radians(),
            radius_m: 1.38,
            local_yaw_tilt_rad: 0.0,
            local_pitch_tilt_rad: -0.16,
            size_m: [1.08, 0.15],
            curvature: 0.24,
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

    /// Maps a panel UV hit in `[0, 1]^2` onto a Dock button index and [`DockAction`],
    /// ignoring transparent outer margins outside the visible glass capsule.
    pub fn hit_test(&self, u: f32, v: f32) -> Option<(usize, DockAction)> {
        let px = (u * DOCK_WIDTH as f32) as i32;
        let py = (v * DOCK_HEIGHT as f32) as i32;
        if !(CAPSULE_TOP..=CAPSULE_BOTTOM).contains(&py) {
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

        fill_glass_capsule(
            buf,
            DOCK_WIDTH,
            CAPSULE_TOP as u32,
            CAPSULE_BOTTOM as u32,
            [20, 28, 44, 206],
            [10, 15, 26, 224],
            [210, 232, 255, 58],
        );

        for &dx in &self.dividers {
            fill_rounded_rect_rgba(
                buf,
                DOCK_WIDTH,
                DOCK_HEIGHT,
                dx,
                CAPSULE_TOP + 20,
                dx + 2,
                CAPSULE_BOTTOM - 20,
                1.0,
                [220, 235, 255, 42],
            );
        }

        for (idx, btn) in self.buttons.iter().enumerate() {
            let hovered = self.hovered_index == Some(idx);
            let active_layout = btn.def.layout_idx == Some(self.active_layout_idx);
            let acc = btn.def.accent;

            if hovered {
                fill_rounded_rect_rgba(
                    buf,
                    DOCK_WIDTH,
                    DOCK_HEIGHT,
                    btn.x0,
                    PILL_TOP_PX,
                    btn.x1,
                    PILL_BOTTOM_PX,
                    18.0,
                    [255, 255, 255, 36],
                );
                fill_rounded_rect_rgba(
                    buf,
                    DOCK_WIDTH,
                    DOCK_HEIGHT,
                    btn.x0 + 10,
                    PILL_TOP_PX + 2,
                    btn.x1 - 10,
                    PILL_TOP_PX + 4,
                    1.0,
                    [255, 255, 255, 56],
                );
            } else if active_layout {
                fill_rounded_rect_rgba(
                    buf,
                    DOCK_WIDTH,
                    DOCK_HEIGHT,
                    btn.x0,
                    PILL_TOP_PX,
                    btn.x1,
                    PILL_BOTTOM_PX,
                    18.0,
                    [56, 189, 248, 34],
                );
            }

            if active_layout || hovered {
                let mid = (btn.x0 + btn.x1) / 2;
                let half_u = if active_layout { 16 } else { 12 };
                fill_rounded_rect_rgba(
                    buf,
                    DOCK_WIDTH,
                    DOCK_HEIGHT,
                    mid - half_u,
                    PILL_BOTTOM_PX - 6,
                    mid + half_u,
                    PILL_BOTTOM_PX - 3,
                    1.5,
                    [acc[0], acc[1], acc[2], if hovered { 245 } else { 210 }],
                );
            }

            let text_w = self.rasterizer.measure_width(btn.def.label);
            let icon_space = 20;
            let content_w = icon_space + text_w;
            let content_left = (btn.x0 + btn.x1 - content_w) / 2;
            let icon_cx = content_left + 7;
            let text_x = content_left + icon_space;
            let cy = (PILL_TOP_PX + PILL_BOTTOM_PX) / 2 - 1;

            draw_icon_glyph(buf, DOCK_WIDTH, DOCK_HEIGHT, btn.def.icon, icon_cx, cy, acc);
            let text_col = if hovered || active_layout {
                [250, 252, 255]
            } else {
                [214, 224, 240]
            };
            self.rasterizer
                .draw_text_left(buf, DOCK_WIDTH, DOCK_HEIGHT, text_x, cy, btn.def.label, text_col);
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

        // Transparent padding outside the capsule must not intercept hits.
        assert!(dock.hit_test(0.5, 0.05).is_none());

        let (first_idx, first_act) = dock.hit_test(0.05, 0.5).expect("should hit Start button");
        assert_eq!(first_idx, 0);
        assert_eq!(first_act, DockAction::OpenStartMenu);

        let (spotify_idx, spotify_act) =
            dock.hit_test(0.21, 0.5).expect("should hit Spotify button");
        assert_eq!(spotify_idx, 2);
        assert_eq!(
            spotify_act,
            DockAction::LaunchApp {
                label: "Spotify",
                target: "spotify:"
            }
        );

        let (last_idx, last_act) = dock.hit_test(0.95, 0.5).expect("should hit Exit button");
        assert_eq!(last_idx, DEFAULT_BUTTONS.len() - 1);
        assert_eq!(last_act, DockAction::CleanExit);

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

        assert_eq!(pixels[3], 0);
        let center_idx = (((h / 2) * w + (w / 2)) * 4) as usize;
        assert!(pixels[center_idx + 3] >= 180 && pixels[center_idx + 3] <= 245);
    }
}
