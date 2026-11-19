use std::fs;
use std::path::Path;

use fontdue::{Font, FontSettings};

use crate::math::PanelSpec;

/// Holds a generated 2D RGBA8 window texture and its full gamma-correct mipmap chain.
pub struct MockupTexture {
    pub width: u32,
    pub height: u32,
    pub mips: Vec<(u32, u32, Vec<u8>)>,
}

enum FontBackend {
    TrueType(Font),
    Bitmap5x7,
}

pub struct TextRenderer {
    backend: FontBackend,
}

impl TextRenderer {
    pub fn load_system_monospace() -> Self {
        let candidate_paths = [
            "C:/Windows/Fonts/consola.ttf",
            "C:/Windows/Fonts/lucon.ttf",
            "C:/Windows/Fonts/cour.ttf",
            "C:/Windows/Fonts/segoeui.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "/usr/share/fonts/dejavu-sans-mono-fonts/DejaVuSansMono.ttf",
            "/usr/share/fonts/liberation-mono/LiberationMono-Regular.ttf",
        ];

        for path in candidate_paths {
            if Path::new(path).exists() {
                if let Ok(bytes) = fs::read(path) {
                    if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                        println!("[POC-02] Loaded monospace font: {path}");
                        return Self {
                            backend: FontBackend::TrueType(font),
                        };
                    }
                }
            }
        }

        println!("[POC-02] Warning: No system TTF font found; using built-in 5x7 fallback bitmap font.");
        Self {
            backend: FontBackend::Bitmap5x7,
        }
    }
}

pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Canvas {
    pub fn new(width: u32, height: u32, bg: [u8; 4]) -> Self {
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        for px in pixels.chunks_exact_mut(4) {
            px.copy_from_slice(&bg);
        }
        Self {
            width,
            height,
            pixels,
        }
    }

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

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgba: [u8; 4]) {
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.width as i32);
        let y1 = (y + h).min(self.height as i32);
        if x0 >= x1 || y0 >= y1 {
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

    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, thickness: i32, rgba: [u8; 4]) {
        self.fill_rect(x, y, w, thickness, rgba);
        self.fill_rect(x, y + h - thickness, w, thickness, rgba);
        self.fill_rect(x, y, thickness, h, rgba);
        self.fill_rect(x + w - thickness, y, thickness, h, rgba);
    }

    pub fn draw_text(
        &mut self,
        renderer: &TextRenderer,
        x: i32,
        y: i32,
        px_size: f32,
        rgb: [u8; 3],
        text: &str,
    ) {
        match &renderer.backend {
            FontBackend::TrueType(font) => {
                let mut pen_x = x as f32;
                let baseline_y = y as f32 + px_size * 0.85;
                for ch in text.chars() {
                    let (metrics, bitmap) = font.rasterize(ch, px_size);
                    let gx0 = pen_x.round() as i32 + metrics.xmin;
                    let gy0 = baseline_y.round() as i32 - metrics.ymin - metrics.height as i32;
                    for row in 0..metrics.height {
                        for col in 0..metrics.width {
                            let cov = bitmap[row * metrics.width + col];
                            if cov > 0 {
                                self.put_pixel_alpha(
                                    gx0 + col as i32,
                                    gy0 + row as i32,
                                    rgb,
                                    cov,
                                );
                            }
                        }
                    }
                    pen_x += metrics.advance_width;
                }
            }
            FontBackend::Bitmap5x7 => {
                let scale = (px_size / 8.0).round().max(1.0) as i32;
                let mut pen_x = x;
                for ch in text.chars() {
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

    pub fn draw_crosshair_target(
        &mut self,
        renderer: &TextRenderer,
        cx: i32,
        cy: i32,
        label: &str,
        accent: [u8; 3],
    ) {
        self.stroke_rect(cx - 14, cy - 14, 29, 29, 2, [accent[0], accent[1], accent[2], 255]);
        self.fill_rect(cx - 18, cy, 37, 1, [accent[0], accent[1], accent[2], 210]);
        self.fill_rect(cx, cy - 18, 1, 37, [accent[0], accent[1], accent[2], 210]);
        self.fill_rect(cx - 2, cy - 2, 5, 5, [255, 255, 255, 255]);
        let caption = format!("{label} ({cx},{cy})");
        self.draw_text(renderer, cx + 20, cy - 8, 13.0, accent, &caption);
    }
}

/// Generates all 5 desktop mockup textures matching `panels` dimensions and builds sRGB mipmaps.
pub fn build_panel_textures(panels: &[PanelSpec]) -> Vec<MockupTexture> {
    let font = TextRenderer::load_system_monospace();
    panels
        .iter()
        .enumerate()
        .map(|(idx, spec)| {
            let canvas = match idx {
                0 => build_vscode_mockup(&font, spec.tex_width, spec.tex_height),
                1 => build_docs_browser_mockup(&font, spec.tex_width, spec.tex_height),
                2 => build_terminal_mockup(&font, spec.tex_width, spec.tex_height),
                3 => build_notes_mockup(&font, spec.tex_width, spec.tex_height),
                _ => build_sysmon_mockup(&font, spec.tex_width, spec.tex_height),
            };
            let mips = generate_srgb_mipmaps(canvas.width, canvas.height, &canvas.pixels);
            MockupTexture {
                width: canvas.width,
                height: canvas.height,
                mips,
            }
        })
        .collect()
}

fn draw_window_titlebar(c: &mut Canvas, f: &TextRenderer, title: &str, accent: [u8; 3]) {
    let w = c.width as i32;
    c.fill_rect(0, 0, w, 40, [32, 36, 44, 255]);
    c.fill_rect(0, 39, w, 1, [64, 72, 86, 255]);
    c.fill_rect(14, 14, 12, 12, [255, 95, 86, 255]);
    c.fill_rect(34, 14, 12, 12, [255, 189, 46, 255]);
    c.fill_rect(54, 14, 12, 12, [39, 201, 63, 255]);
    c.draw_text(f, 84, 11, 16.0, [225, 232, 240], title);
    c.fill_rect(w - 148, 12, 132, 16, [accent[0], accent[1], accent[2], 70]);
    let badge = format!("{}x{} LIVE", c.width, c.height);
    c.draw_text(f, w - 140, 12, 13.0, accent, &badge);
}

fn build_vscode_mockup(f: &TextRenderer, w: u32, h: u32) -> Canvas {
    let mut c = Canvas::new(w, h, [30, 30, 30, 255]);
    draw_window_titlebar(&mut c, f, "Visual Studio Code - spatial_camera.rs", [86, 156, 214]);

    // Activity bar + Explorer sidebar + Editor tabs.
    c.fill_rect(0, 40, 56, h as i32 - 70, [37, 37, 38, 255]);
    c.fill_rect(56, 40, 270, h as i32 - 70, [37, 37, 38, 255]);
    c.fill_rect(325, 40, 1, h as i32 - 70, [62, 62, 66, 255]);
    c.fill_rect(326, 40, w as i32 - 326, 36, [45, 45, 45, 255]);
    c.fill_rect(326, 40, 230, 36, [30, 30, 30, 255]);
    c.fill_rect(326, 40, 230, 2, [0, 122, 204, 255]);
    c.draw_text(f, 344, 49, 14.0, [235, 235, 235], "spatial_camera.rs");
    c.draw_text(f, 578, 49, 14.0, [150, 150, 150], "panini_pass.wgsl");
    c.draw_text(f, 755, 49, 14.0, [150, 150, 150], "spatial_wm.rs");

    // Explorer tree.
    let tree = [
        ("SPATIAL-DESKTOP", [204, 204, 204]),
        ("  > crates", [180, 180, 180]),
        ("    > spatial-core", [160, 160, 160]),
        ("    v spatial-camera", [220, 220, 220]),
        ("      * mod.rs", [140, 200, 255]),
        ("      * panini.rs", [140, 200, 255]),
        ("      * raycast.rs", [140, 200, 255]),
        ("    > spatial-renderer", [160, 160, 160]),
        ("    > spatial-wm", [160, 160, 160]),
        ("    > spatial-input", [160, 160, 160]),
        ("    > spatial-platform-win", [160, 160, 160]),
        ("  * BLUEPRINT.md", [150, 190, 140]),
        ("  * DECISIONS.md", [150, 190, 140]),
        ("  * TASKS.md", [150, 190, 140]),
    ];
    for (i, (line, col)) in tree.iter().enumerate() {
        c.draw_text(f, 72, 54 + i as i32 * 26, 14.0, *col, line);
    }

    // Main code editor lines (15px monospace).
    let code_lines = [
        (" 1", "/// Analytical inverse of General Panini wide-FOV projection.", [106, 153, 85]),
        (" 2", "/// Keeps vertical window edges strictly straight up to 155 deg.", [106, 153, 85]),
        (" 3", "use glam::{Quat, Vec3};", [197, 134, 192]),
        (" 4", "", [212, 212, 212]),
        (" 5", "pub fn unproject_pixel_to_ray(", [86, 156, 214]),
        (" 6", "    px: f32, py: f32, width: f32, height: f32,", [156, 220, 254]),
        (" 7", "    fov_deg: f32, panini_d: f32, cam_rot: Quat,", [156, 220, 254]),
        (" 8", ") -> Vec3 {", [212, 212, 212]),
        (" 9", "    let x_ndc = (2.0 * px / width) - 1.0;", [212, 212, 212]),
        ("10", "    let y_ndc = 1.0 - (2.0 * py / height);", [212, 212, 212]),
        ("11", "    let aspect = width / height;", [212, 212, 212]),
        ("12", "    let half_fov = 0.5 * fov_deg.to_radians();", [212, 212, 212]),
        ("13", "    let u_max = ((panini_d + 1.0) / (panini_d + half_fov.cos())) * half_fov.sin();", [220, 220, 170]),
        ("14", "    let u_p = x_ndc * u_max;", [212, 212, 212]),
        ("15", "    let v_p = y_ndc * u_max / aspect;", [212, 212, 212]),
        ("16", "    let k = u_p / (panini_d + 1.0);", [212, 212, 212]),
        ("17", "    let disc = (1.0 + k * k * (1.0 - panini_d * panini_d)).max(0.0);", [206, 145, 120]),
        ("18", "    let cos_theta = (-k * k * panini_d + disc.sqrt()) / (1.0 + k * k);", [220, 220, 170]),
        ("19", "    let sin_theta = k * (panini_d + cos_theta);", [212, 212, 212]),
        ("20", "    let s_factor = (panini_d + 1.0) / (panini_d + cos_theta);", [212, 212, 212]),
        ("21", "    let tan_phi = v_p / s_factor;", [212, 212, 212]),
        ("22", "    let r_view = Vec3::new(sin_theta, tan_phi, -cos_theta).normalize();", [78, 201, 176]),
        ("23", "    (cam_rot * r_view).normalize()", [78, 201, 176]),
        ("24", "}", [212, 212, 212]),
    ];
    for (i, (ln, txt, col)) in code_lines.iter().enumerate() {
        let y = 92 + i as i32 * 24;
        if i == 17 {
            c.fill_rect(326, y - 2, w as i32 - 326, 23, [42, 45, 54, 255]);
        }
        c.draw_text(f, 344, y, 15.0, [110, 118, 129], ln);
        c.draw_text(f, 390, y, 15.0, *col, txt);
    }

    // Bottom Text Sharpness & Raycast Calibration Strip.
    let cal_y = 700;
    c.fill_rect(326, cal_y, w as i32 - 326, h as i32 - cal_y - 30, [22, 25, 31, 255]);
    c.fill_rect(326, cal_y, w as i32 - 326, 2, [0, 122, 204, 255]);
    c.draw_text(
        f,
        348,
        cal_y + 12,
        16.0,
        [110, 210, 255],
        "TEXT SHARPNESS & RAYCAST CALIBRATION STRIP (Toggle [F] Filter, [S] CAS, [P] Panini, [C] Curvature)",
    );

    let sizes = [
        (10.0_f32, "10px: fn main() { let x = (a + b) * 0.5; } // 0123456789 Il1 O0"),
        (12.0_f32, "12px: fn main() { let x = (a + b) * 0.5; } // 0123456789 Il1 O0"),
        (14.0_f32, "14px: fn main() { let x = (a + b) * 0.5; } // 0123456789 Il1 O0"),
        (16.0_f32, "16px: fn main() { let x = (a + b) * 0.5; } // 0123456789 Il1 O0"),
        (20.0_f32, "20px: Spatial Desktop Readability Target 0123456789"),
    ];
    let mut sy = cal_y + 44;
    for &(sz, sample) in &sizes {
        c.draw_text(f, 348, sy, sz, [238, 242, 246], sample);
        sy += (sz as i32) + 14;
    }

    // 1px vertical & horizontal resolution stripes on the right of the calibration strip.
    let pat_x = 1390;
    let pat_y = cal_y + 48;
    c.draw_text(f, pat_x, pat_y - 22, 13.0, [180, 190, 205], "1px & 2px Line Pairs");
    for dx in (0..180).step_by(2) {
        c.fill_rect(pat_x + dx, pat_y, 1, 70, [230, 235, 240, 255]);
    }
    for dy in (0..70).step_by(2) {
        c.fill_rect(pat_x + 200, pat_y + dy, 180, 1, [230, 235, 240, 255]);
    }

    // Clickable crosshair targets across the center window.
    c.draw_crosshair_target(f, 440, 960, "C1", [80, 235, 160]);
    c.draw_crosshair_target(f, 960, 960, "C2", [80, 235, 160]);
    c.draw_crosshair_target(f, 1520, 960, "C3", [80, 235, 160]);
    c.draw_crosshair_target(f, 1520, 160, "C4", [255, 200, 90]);

    // Status bar.
    c.fill_rect(0, h as i32 - 30, w as i32, 30, [0, 122, 204, 255]);
    c.draw_text(
        f,
        16,
        h as i32 - 23,
        14.0,
        [255, 255, 255],
        "main*   Rust 1.100   Ln 18, Col 42   Spaces: 4   UTF-8   POC-02 Wide-FOV Testbed",
    );
    c
}

fn build_docs_browser_mockup(f: &TextRenderer, w: u32, h: u32) -> Canvas {
    let mut c = Canvas::new(w, h, [20, 24, 33, 255]);
    draw_window_titlebar(&mut c, f, "Browser - Spatial Desktop Blueprint (Left Panel -46 deg)", [125, 211, 252]);

    // Address bar.
    c.fill_rect(0, 40, w as i32, 48, [29, 35, 48, 255]);
    c.fill_rect(120, 48, w as i32 - 240, 32, [17, 21, 30, 255]);
    c.stroke_rect(120, 48, w as i32 - 240, 32, 1, [60, 74, 99, 255]);
    c.draw_text(
        f,
        138,
        55,
        15.0,
        [185, 205, 230],
        "https://local/spatial-desktop/docs/wide_fov_projections.md",
    );

    // Left vertical navigation sidebar (great test for vertical-line straightness!).
    c.fill_rect(0, 88, 340, h as i32 - 88, [24, 29, 40, 255]);
    c.fill_rect(340, 88, 2, h as i32 - 88, [70, 92, 125, 255]);

    let nav = [
        "1. Executive Summary",
        "2. Vision & Spatial UX",
        "3. Existing Projects",
        "4. Academic Papers",
        "5. Technology Stack",
        "6. Proposed Architecture",
        "7. Subsystem Breakdown",
        "8. Windows Integration",
        "9. Spatial Window Mgr",
        "10. Wide-FOV Camera",
        "11. Performance & LOD",
        "12. Roadmap (Phases 0-6)",
    ];
    for (i, item) in nav.iter().enumerate() {
        let active = i == 9;
        if active {
            c.fill_rect(14, 114 + i as i32 * 44, 310, 34, [45, 76, 120, 255]);
        }
        c.draw_text(
            f,
            28,
            122 + i as i32 * 44,
            15.0,
            if active { [255, 255, 255] } else { [170, 185, 205] },
            item,
        );
    }

    // Article body.
    c.draw_text(
        f,
        400,
        120,
        28.0,
        [240, 245, 252],
        "General Panini Projection for 160-Degree Workspaces",
    );
    c.fill_rect(400, 162, 1420, 2, [55, 70, 96, 255]);

    let paras = [
        "Standard rectilinear perspective stretches peripheral objects horizontally by sec^2(theta).",
        "At 140 deg horizontal FOV, a window near the edge swells horizontally by more than 8x,",
        "shrinking the center code editor to an unreadable strip. General Panini projects rays onto",
        "a vertical cylinder before stereographic mapping, preserving straight vertical window edges!",
        "",
        "Key Evaluation Criteria for POC-02:",
        "  1. Toggle [P] Panini (d=0.0 vs d=0.75 vs d=1.0) at 130-150 deg FOV.",
        "  2. Observe vertical borders on this browser column -- notice they remain straight!",
        "  3. Compare [F] 16x Anisotropic + Mipmaps vs Basic Bilinear on 12px/14px paragraphs.",
        "  4. Left-click any crosshair target (L1..L4) at oblique angles to verify < 1px raycasting.",
    ];
    for (i, p) in paras.iter().enumerate() {
        c.draw_text(f, 400, 195 + i as i32 * 34, 17.0, [205, 215, 230], p);
    }

    // Callout box with crisp vertical borders.
    c.fill_rect(400, 560, 1400, 180, [28, 39, 58, 255]);
    c.stroke_rect(400, 560, 1400, 180, 2, [86, 156, 214, 255]);
    c.draw_text(
        f,
        424,
        584,
        18.0,
        [135, 215, 255],
        "Vertex-Level Panini Advantage (Single Texture Sample)",
    );
    c.draw_text(
        f,
        424,
        622,
        15.0,
        [220, 230, 242],
        "Because this panel is subdivided into a 32x18 vertex grid, the GPU samples the",
    );
    c.draw_text(
        f,
        424,
        652,
        15.0,
        [220, 230, 242],
        "1920x1080 window texture ONLY ONCE per screen pixel using 16x Anisotropic Mipmaps",
    );
    c.draw_text(
        f,
        424,
        682,
        15.0,
        [220, 230, 242],
        "plus Contrast Adaptive Sharpening (CAS), avoiding post-process resampling blur.",
    );

    c.draw_crosshair_target(f, 520, 860, "L1", [120, 220, 255]);
    c.draw_crosshair_target(f, 1120, 860, "L2", [120, 220, 255]);
    c.draw_crosshair_target(f, 1620, 860, "L3", [120, 220, 255]);
    c.draw_crosshair_target(f, 1620, 210, "L4", [255, 200, 90]);
    c
}

fn build_terminal_mockup(f: &TextRenderer, w: u32, h: u32) -> Canvas {
    let mut c = Canvas::new(w, h, [14, 17, 23, 255]);
    draw_window_titlebar(&mut c, f, "PowerShell - Cargo Build & Frame Telemetry (+46 deg)", [110, 231, 183]);

    let lines = [
        ("PS C:\\Projects\\spatial-desktop\\poc\\wide-fov-projection> cargo test --release", [125, 211, 252]),
        ("   Compiling poc-wide-fov-projection v0.1.0", [160, 174, 192]),
        ("    Finished `release` profile [optimized] in 2.41s", [110, 231, 183]),
        ("     Running unittests src\\main.rs", [226, 232, 240]),
        ("test math::tests::analytical_inverse_panini_matches_forward_projection ... ok", [110, 231, 183]),
        ("test math::tests::camera_smoothing_converges_and_resets ... ok", [110, 231, 183]),
        ("", [200, 200, 200]),
        ("test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured", [134, 239, 172]),
        ("", [200, 200, 200]),
        ("PS C:\\Projects\\spatial-desktop> .\\target\\release\\poc-wide-fov-projection.exe", [125, 211, 252]),
        ("[INFO] Vulkan/DX12 surface configured: 1440x900 (Bgra8UnormSrgb)", [203, 213, 225]),
        ("[INFO] Loaded 5 spatial cockpit panels across 152 deg horizontal span", [203, 213, 225]),
        ("[INFO] Generating sRGB gamma-correct mipmaps (1920x1080 -> 1x1)", [203, 213, 225]),
        ("[BENCH] Inverse Panini 100-pt roundtrip: max_err = 0.0021 px (PASS < 0.10 px)", [253, 224, 71]),
        ("", [200, 200, 200]),
        ("KEYBOARD & MOUSE CONTROLS:", [248, 250, 252]),
        ("  Right-Click + Drag : Orbit stationary virtual camera smoothly", [190, 205, 220]),
        ("  Left-Click         : Analytical raycast hit-test on any panel", [190, 205, 220]),
        ("  Scroll / + / -     : Adjust FOV (75 deg - 155 deg)", [190, 205, 220]),
        ("  [1] [2] [3]        : Presets: Focused 95 / Cockpit 120 / Wide 145", [190, 205, 220]),
        ("  [P] / [Q] [E]      : Cycle or adjust Panini d (0.00 -> 1.00)", [190, 205, 220]),
        ("  [C]                : Cycle Panel Curvature (Flat 0.0 / 0.6 / Full 1.0)", [190, 205, 220]),
        ("  [F]                : Toggle 16x Anisotropic+Mips vs Basic Bilinear", [190, 205, 220]),
        ("  [S]                : Cycle CAS Text Sharpening (0.00 / 0.55 / 0.90)", [190, 205, 220]),
        ("  [T]                : Run live raycast accuracy check across all panels", [190, 205, 220]),
        ("  [R] / [Space]      : Reset camera to center (0, 0)", [190, 205, 220]),
    ];

    for (i, (txt, col)) in lines.iter().enumerate() {
        c.draw_text(f, 34, 62 + i as i32 * 28, 16.0, *col, txt);
    }

    c.draw_crosshair_target(f, 320, 880, "R1", [110, 231, 183]);
    c.draw_crosshair_target(f, 920, 880, "R2", [110, 231, 183]);
    c.draw_crosshair_target(f, 1520, 880, "R3", [110, 231, 183]);
    c.draw_crosshair_target(f, 1520, 180, "R4", [255, 200, 90]);
    c
}

fn build_notes_mockup(f: &TextRenderer, w: u32, h: u32) -> Canvas {
    let mut c = Canvas::new(w, h, [28, 26, 36, 255]);
    draw_window_titlebar(&mut c, f, "Quick Notes (Far Left -76 deg)", [216, 180, 254]);

    let items = [
        ("OQ-02 EVALUATION CHECKLIST", [233, 213, 255], 22.0),
        ("", [200, 200, 200], 16.0),
        ("[ ] Test Focused Work Mode (FOV 95, d=0.25)", [226, 232, 240], 17.0),
        ("[ ] Test Balanced Cockpit (FOV 120, d=0.65)", [226, 232, 240], 17.0),
        ("[ ] Test Ultra-Wide Overview (FOV 145, d=0.90)", [226, 232, 240], 17.0),
        ("[ ] Compare Flat Quads vs Curved Panels [C]", [226, 232, 240], 17.0),
        ("[ ] Compare 16x Aniso+Mips vs Bilinear [F]", [226, 232, 240], 17.0),
        ("[ ] Record ideal CAS strength [S] in DECISIONS.md", [226, 232, 240], 17.0),
        ("", [200, 200, 200], 16.0),
        ("WHY PERIPHERAL PANELS MATTER:", [192, 132, 252], 18.0),
        ("At -76 deg azimuth, rectilinear projection", [203, 213, 225], 16.0),
        ("horizontally blows up this panel at wide FOV,", [203, 213, 225], 16.0),
        ("whereas Panini keeps it clean and legible.", [203, 213, 225], 16.0),
    ];

    for (i, (txt, col, sz)) in items.iter().enumerate() {
        c.draw_text(f, 48, 86 + i as i32 * 44, *sz, *col, txt);
    }

    c.draw_crosshair_target(f, 340, 860, "FL1", [216, 180, 254]);
    c.draw_crosshair_target(f, 880, 860, "FL2", [216, 180, 254]);
    c
}

fn build_sysmon_mockup(f: &TextRenderer, w: u32, h: u32) -> Canvas {
    let mut c = Canvas::new(w, h, [19, 27, 32, 255]);
    draw_window_titlebar(&mut c, f, "Spatial Telemetry (Far Right +76 deg)", [52, 211, 153]);

    c.draw_text(f, 48, 86, 22.0, [167, 243, 208], "GPU & VRAM BUDGET TARGETS");
    let bars = [
        ("Center Panel (1920x1080 + Mips)", 0.55_f32, [56, 189, 248], "11.0 MB"),
        ("Left Browser (1920x1080 + Mips)", 0.55_f32, [56, 189, 248], "11.0 MB"),
        ("Right Terminal (1920x1080 + Mips)", 0.55_f32, [56, 189, 248], "11.0 MB"),
        ("Peripheral Notes (1280x1080)", 0.36_f32, [167, 139, 250], "7.3 MB"),
        ("Peripheral Monitor (1280x1080)", 0.36_f32, [167, 139, 250], "7.3 MB"),
    ];
    for (i, (label, frac, col, size_lbl)) in bars.iter().enumerate() {
        let y = 154 + i as i32 * 86;
        c.draw_text(f, 48, y, 16.0, [226, 232, 240], label);
        c.draw_text(f, 980, y, 16.0, *col, size_lbl);
        c.fill_rect(48, y + 32, 1140, 22, [34, 46, 56, 255]);
        c.fill_rect(48, y + 32, (1140.0 * frac) as i32, 22, [col[0], col[1], col[2], 235]);
    }

    c.draw_text(
        f,
        48,
        620,
        18.0,
        [253, 224, 71],
        "Total Texture Pool: ~47.6 MB VRAM (5 Panels)",
    );
    c.draw_text(
        f,
        48,
        660,
        16.0,
        [190, 210, 220],
        "Single-sample Fragment + CAS avoids secondary blur.",
    );

    c.draw_crosshair_target(f, 340, 860, "FR1", [52, 211, 153]);
    c.draw_crosshair_target(f, 880, 860, "FR2", [52, 211, 153]);
    c
}

/// Generates a full gamma-correct sRGB mipmap pyramid down to 1x1 so minified text stays sharp.
pub fn generate_srgb_mipmaps(width: u32, height: u32, base_rgba: &[u8]) -> Vec<(u32, u32, Vec<u8>)> {
    let mut srgb_to_lin = [0.0_f32; 256];
    for (i, slot) in srgb_to_lin.iter_mut().enumerate() {
        let c = i as f32 / 255.0;
        *slot = if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        };
    }

    let linear_to_srgb = |l: f32| -> u8 {
        let clamped = l.clamp(0.0, 1.0);
        let s = if clamped <= 0.0031308 {
            clamped * 12.92
        } else {
            1.055 * clamped.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0 + 0.5).clamp(0.0, 255.0) as u8
    };

    let mut mips = Vec::new();
    mips.push((width, height, base_rgba.to_vec()));

    let mut cur_w = width;
    let mut cur_h = height;
    while cur_w > 1 || cur_h > 1 {
        let next_w = (cur_w / 2).max(1);
        let next_h = (cur_h / 2).max(1);
        let prev = &mips.last().expect("mip chain non-empty").2;
        let mut next = vec![0u8; (next_w * next_h * 4) as usize];

        for ny in 0..next_h {
            let sy0 = (ny * 2).min(cur_h - 1);
            let sy1 = (sy0 + 1).min(cur_h - 1);
            for nx in 0..next_w {
                let sx0 = (nx * 2).min(cur_w - 1);
                let sx1 = (sx0 + 1).min(cur_w - 1);

                let coords = [(sx0, sy0), (sx1, sy0), (sx0, sy1), (sx1, sy1)];
                let mut r_sum = 0.0_f32;
                let mut g_sum = 0.0_f32;
                let mut b_sum = 0.0_f32;
                let mut a_sum = 0.0_f32;

                for &(sx, sy) in &coords {
                    let idx = ((sy * cur_w + sx) * 4) as usize;
                    r_sum += srgb_to_lin[prev[idx] as usize];
                    g_sum += srgb_to_lin[prev[idx + 1] as usize];
                    b_sum += srgb_to_lin[prev[idx + 2] as usize];
                    a_sum += prev[idx + 3] as f32 / 255.0;
                }

                let out_idx = ((ny * next_w + nx) * 4) as usize;
                next[out_idx] = linear_to_srgb(r_sum * 0.25);
                next[out_idx + 1] = linear_to_srgb(g_sum * 0.25);
                next[out_idx + 2] = linear_to_srgb(b_sum * 0.25);
                next[out_idx + 3] = ((a_sum * 0.25) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            }
        }

        mips.push((next_w, next_h, next));
        cur_w = next_w;
        cur_h = next_h;
    }

    mips
}

/// Minimal 5x7 ASCII bitmap fallback so text still draws cleanly if no TTF font is found.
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
        '-' => [0, 0, 0, 0b11111, 0, 0, 0],
        '+' => [0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0],
        '(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        ')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        '[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110],
        ']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        ' ' => [0; 7],
        _ => [0b11111, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11111],
    }
}
