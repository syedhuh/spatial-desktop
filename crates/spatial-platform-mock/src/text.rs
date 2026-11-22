//! Cross-platform `fontdue` text rasterization with glyph caching and a 5x7 bitmap fallback.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use fontdue::{Font, FontSettings};

/// Cached rasterized glyph bitmap at a quantized integer pixel size.
struct CachedGlyph {
    width: usize,
    height: usize,
    xmin: i32,
    ymin: i32,
    advance_width: f32,
    bitmap: Vec<u8>,
}

enum FontBackend {
    TrueType(Font),
    Bitmap5x7,
}

/// Renders crisp antialiased text using a system TrueType font via `fontdue`,
/// falling back to a built-in 5x7 pixel bitmap font if no system TTF exists.
pub struct TextRenderer {
    backend: FontBackend,
    cache: HashMap<(char, u16), CachedGlyph>,
}

impl TextRenderer {
    /// Loads a cross-platform monospace system font, or falls back to the 5x7 bitmap font.
    pub fn load_system_monospace() -> Self {
        let candidate_paths = [
            "C:/Windows/Fonts/consola.ttf",
            "C:/Windows/Fonts/lucon.ttf",
            "C:/Windows/Fonts/cour.ttf",
            "C:/Windows/Fonts/segoeui.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "/usr/share/fonts/dejavu-sans-mono-fonts/DejaVuSansMono.ttf",
            "/usr/share/fonts/liberation-mono/LiberationMono-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
            "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
            "/System/Library/Fonts/Menlo.ttc",
            "/System/Library/Fonts/Monaco.ttf",
        ];

        for path in candidate_paths {
            if Path::new(path).exists() {
                if let Ok(bytes) = fs::read(path) {
                    if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                        return Self {
                            backend: FontBackend::TrueType(font),
                            cache: HashMap::new(),
                        };
                    }
                }
            }
        }

        Self {
            backend: FontBackend::Bitmap5x7,
            cache: HashMap::new(),
        }
    }

    /// Returns `true` if a system TrueType font was loaded via `fontdue`.
    pub fn uses_truetype(&self) -> bool {
        matches!(self.backend, FontBackend::TrueType(_))
    }

    #[cfg(test)]
    pub(crate) fn bitmap_fallback() -> Self {
        Self {
            backend: FontBackend::Bitmap5x7,
            cache: HashMap::new(),
        }
    }

    fn glyph_for(&mut self, ch: char, px_size: u16) -> Option<&CachedGlyph> {
        let FontBackend::TrueType(ref font) = self.backend else {
            return None;
        };
        let key = (ch, px_size);
        if !self.cache.contains_key(&key) {
            let (metrics, bitmap) = font.rasterize(ch, px_size as f32);
            self.cache.insert(
                key,
                CachedGlyph {
                    width: metrics.width,
                    height: metrics.height,
                    xmin: metrics.xmin,
                    ymin: metrics.ymin,
                    advance_width: metrics.advance_width,
                    bitmap,
                },
            );
        }
        self.cache.get(&key)
    }
}

/// CPU RGBA8 sRGB framebuffer canvas for procedural mock window rendering.
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Canvas {
    /// Creates or resizes a canvas filled with a solid sRGB RGBA color.
    pub fn new(width: u32, height: u32, bg: [u8; 4]) -> Self {
        let mut canvas = Self {
            width,
            height,
            pixels: Vec::new(),
        };
        canvas.reset(width, height, bg);
        canvas
    }

    /// Resets dimensions and clears all pixels to `bg` while reusing heap capacity.
    pub fn reset(&mut self, width: u32, height: u32, bg: [u8; 4]) {
        self.width = width;
        self.height = height;
        let len = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        self.pixels.resize(len, 0);
        for px in self.pixels.chunks_exact_mut(4) {
            px.copy_from_slice(&bg);
        }
    }

    /// Blends an RGB pixel with coverage/alpha into the sRGB RGBA8 buffer.
    #[inline]
    pub fn put_pixel_alpha(&mut self, x: i32, y: i32, rgb: [u8; 3], alpha: u8) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 || alpha == 0 {
            return;
        }
        let idx = ((y as u32 * self.width + x as u32) * 4) as usize;
        if alpha == 255 {
            self.pixels[idx] = rgb[0];
            self.pixels[idx + 1] = rgb[1];
            self.pixels[idx + 2] = rgb[2];
            self.pixels[idx + 3] = 255;
            return;
        }
        let a = alpha as u32;
        let inv = 255 - a;
        self.pixels[idx] = ((rgb[0] as u32 * a + self.pixels[idx] as u32 * inv) / 255) as u8;
        self.pixels[idx + 1] =
            ((rgb[1] as u32 * a + self.pixels[idx + 1] as u32 * inv) / 255) as u8;
        self.pixels[idx + 2] =
            ((rgb[2] as u32 * a + self.pixels[idx + 2] as u32 * inv) / 255) as u8;
        self.pixels[idx + 3] = 255;
    }

    /// Fills an axis-aligned rectangle clipped to canvas bounds.
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgba: [u8; 4]) {
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.width as i32);
        let y1 = (y + h).min(self.height as i32);
        if x0 >= x1 || y0 >= y1 || rgba[3] == 0 {
            return;
        }
        if rgba[3] == 255 {
            let row_w = (x1 - x0) as usize;
            for py in y0..y1 {
                let start = ((py as u32 * self.width + x0 as u32) * 4) as usize;
                let slice = &mut self.pixels[start..start + row_w * 4];
                for px in slice.chunks_exact_mut(4) {
                    px.copy_from_slice(&rgba);
                }
            }
            return;
        }
        let rgb = [rgba[0], rgba[1], rgba[2]];
        let a = rgba[3];
        for py in y0..y1 {
            for px in x0..x1 {
                self.put_pixel_alpha(px, py, rgb, a);
            }
        }
    }

    /// Draws an inner rectangle border of `thickness` pixels.
    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, thickness: i32, rgba: [u8; 4]) {
        if thickness <= 0 || w <= 0 || h <= 0 {
            return;
        }
        let t = thickness.min(w / 2).min(h / 2).max(1);
        self.fill_rect(x, y, w, t, rgba);
        self.fill_rect(x, y + h - t, w, t, rgba);
        self.fill_rect(x, y, t, h, rgba);
        self.fill_rect(x + w - t, y, t, h, rgba);
    }

    /// Draws a ring outline centered at `(cx, cy)` with pixel radius `radius`.
    pub fn stroke_circle(&mut self, cx: i32, cy: i32, radius: i32, rgba: [u8; 4]) {
        if radius <= 0 || rgba[3] == 0 {
            return;
        }
        let r_out_sq = (radius + 1) * (radius + 1);
        let r_in_sq = (radius - 1).max(0) * (radius - 1).max(0);
        let rgb = [rgba[0], rgba[1], rgba[2]];
        for dy in -(radius + 1)..=(radius + 1) {
            for dx in -(radius + 1)..=(radius + 1) {
                let d2 = dx * dx + dy * dy;
                if d2 <= r_out_sq && d2 >= r_in_sq {
                    self.put_pixel_alpha(cx + dx, cy + dy, rgb, rgba[3]);
                }
            }
        }
    }

    /// Renders `text` starting at `(x, y)` (top-left) using `fontdue` or the 5x7 fallback.
    pub fn draw_text(
        &mut self,
        renderer: &mut TextRenderer,
        x: i32,
        y: i32,
        px_size: f32,
        rgb: [u8; 3],
        text: &str,
    ) {
        let quantized = (px_size.round().clamp(8.0, 96.0)) as u16;
        if renderer.uses_truetype() {
            let mut pen_x = x as f32;
            let baseline_y = y as f32 + (quantized as f32) * 0.85;
            for ch in text.chars() {
                if pen_x > self.width as f32 {
                    break;
                }
                if let Some(glyph) = renderer.glyph_for(ch, quantized) {
                    let gx0 = pen_x.round() as i32 + glyph.xmin;
                    let gy0 = baseline_y.round() as i32 - glyph.ymin - glyph.height as i32;
                    let gw = glyph.width;
                    let gh = glyph.height;
                    let adv = glyph.advance_width;
                    // Copy glyph coverage without aliasing self across loops.
                    for row in 0..gh {
                        let py = gy0 + row as i32;
                        if py < 0 || py >= self.height as i32 {
                            continue;
                        }
                        for col in 0..gw {
                            let cov = glyph.bitmap[row * gw + col];
                            if cov > 0 {
                                self.put_pixel_alpha(gx0 + col as i32, py, rgb, cov);
                            }
                        }
                    }
                    pen_x += adv;
                }
            }
        } else {
            let scale = ((quantized as f32) / 8.0).round().max(1.0) as i32;
            let mut pen_x = x;
            for ch in text.chars() {
                if pen_x > self.width as i32 {
                    break;
                }
                let glyph = fallback_glyph_5x7(ch);
                for (row, bits) in glyph.iter().enumerate() {
                    for col in 0..5 {
                        if (bits >> (4 - col)) & 1 == 1 {
                            self.fill_rect(
                                pen_x + col * scale,
                                y + row as i32 * scale,
                                scale,
                                scale,
                                [rgb[0], rgb[1], rgb[2], 255],
                            );
                        }
                    }
                }
                pen_x += 6 * scale;
            }
        }
    }
}

/// Minimal 5x7 ASCII bitmap fallback so text draws cleanly even in headless/stripped containers.
fn fallback_glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        '.' => [0, 0, 0, 0, 0, 0b01100, 0b01100],
        ',' => [0, 0, 0, 0, 0, 0b00100, 0b01000],
        ':' => [0, 0b01100, 0b01100, 0, 0b01100, 0b01100, 0],
        ';' => [0, 0b01100, 0b01100, 0, 0b01100, 0b00100, 0b01000],
        '-' => [0, 0, 0, 0b11111, 0, 0, 0],
        '_' => [0, 0, 0, 0, 0, 0, 0b11111],
        '+' => [0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0],
        '=' => [0, 0, 0b11111, 0, 0b11111, 0, 0],
        '(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        ')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        '[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110],
        ']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110],
        '{' => [0b00110, 0b00100, 0b00100, 0b01000, 0b00100, 0b00100, 0b00110],
        '}' => [0b01100, 0b00100, 0b00100, 0b00010, 0b00100, 0b00100, 0b01100],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        '|' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        '<' => [0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010],
        '>' => [0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000],
        '#' => [0b01010, 0b11111, 0b01010, 0b01010, 0b11111, 0b01010, 0],
        '&' => [0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0, 0b00100],
        ' ' => [0; 7],
        _ => [0b11111, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11111],
    }
}
