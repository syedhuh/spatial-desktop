//! Full mip-chain generation helpers for crisp 16x anisotropic sampling on angled 3D panels.

use std::sync::OnceLock;

use spatial_core::TexturePixelFormat;

/// Computes the full mip level count for a 2D texture of dimensions `width x height`.
pub fn compute_mip_level_count(width: u32, height: u32) -> u32 {
    let max_dim = width.max(height).max(1);
    32 - max_dim.leading_zeros()
}

/// Maps [`TexturePixelFormat`] to the corresponding `wgpu::TextureFormat`.
pub fn to_wgpu_texture_format(format: TexturePixelFormat) -> wgpu::TextureFormat {
    match format {
        TexturePixelFormat::Bgra8Unorm => wgpu::TextureFormat::Bgra8Unorm,
        TexturePixelFormat::Bgra8UnormSrgb => wgpu::TextureFormat::Bgra8UnormSrgb,
        TexturePixelFormat::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
        TexturePixelFormat::Rgba8UnormSrgb => wgpu::TextureFormat::Rgba8UnormSrgb,
    }
}

/// Returns `true` when `format` carries sRGB color data requiring gamma-correct downsampling.
pub fn is_srgb_pixel_format(format: TexturePixelFormat) -> bool {
    matches!(
        format,
        TexturePixelFormat::Bgra8UnormSrgb | TexturePixelFormat::Rgba8UnormSrgb
    )
}

const LINEAR_LUT_LEN: usize = 4096;

fn srgb_to_linear_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0.0f32; 256];
        for (i, slot) in table.iter_mut().enumerate() {
            let x = i as f32 / 255.0;
            *slot = if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            };
        }
        table
    })
}

fn linear_to_srgb_lut() -> &'static [u8; LINEAR_LUT_LEN] {
    static LUT: OnceLock<[u8; LINEAR_LUT_LEN]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0u8; LINEAR_LUT_LEN];
        for (i, slot) in table.iter_mut().enumerate() {
            let v = i as f32 / (LINEAR_LUT_LEN - 1) as f32;
            let srgb = if v <= 0.0031308 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            *slot = (srgb * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        }
        table
    })
}

#[inline]
fn srgb_u8_to_linear(v: u8, lut: &[f32; 256]) -> f32 {
    lut[v as usize]
}

#[inline]
fn linear_to_srgb_u8(v: f32, lut: &[u8; LINEAR_LUT_LEN]) -> u8 {
    let idx = ((v.clamp(0.0, 1.0) * (LINEAR_LUT_LEN - 1) as f32) + 0.5) as usize;
    lut[idx.min(LINEAR_LUT_LEN - 1)]
}

/// Downsamples an 8-bit 4-channel texture (`RGBA8` or `BGRA8`) by 2x using a 2x2 box filter.
///
/// When `srgb` is `true`, RGB/BGR channels are averaged in linear light before re-encoding to sRGB
/// so thin dark-on-light or light-on-dark glyphs do not lose contrast across mip levels.
pub fn downsample_rgba8_box(width: u32, height: u32, src: &[u8], srgb: bool) -> (u32, u32, Vec<u8>) {
    let dst_w = (width / 2).max(1);
    let dst_h = (height / 2).max(1);
    let mut dst = vec![0u8; (dst_w * dst_h * 4) as usize];
    let to_lin = srgb_to_linear_lut();
    let to_srgb = linear_to_srgb_lut();

    for dy in 0..dst_h {
        let sy0 = (dy * 2).min(height.saturating_sub(1));
        let sy1 = (sy0 + 1).min(height.saturating_sub(1));
        for dx in 0..dst_w {
            let sx0 = (dx * 2).min(width.saturating_sub(1));
            let sx1 = (sx0 + 1).min(width.saturating_sub(1));

            let idx00 = ((sy0 * width + sx0) * 4) as usize;
            let idx10 = ((sy0 * width + sx1) * 4) as usize;
            let idx01 = ((sy1 * width + sx0) * 4) as usize;
            let idx11 = ((sy1 * width + sx1) * 4) as usize;
            let out = ((dy * dst_w + dx) * 4) as usize;

            for c in 0..3 {
                if srgb {
                    let avg_lin = 0.25
                        * (srgb_u8_to_linear(src[idx00 + c], to_lin)
                            + srgb_u8_to_linear(src[idx10 + c], to_lin)
                            + srgb_u8_to_linear(src[idx01 + c], to_lin)
                            + srgb_u8_to_linear(src[idx11 + c], to_lin));
                    dst[out + c] = linear_to_srgb_u8(avg_lin, to_srgb);
                } else {
                    let sum = src[idx00 + c] as u32
                        + src[idx10 + c] as u32
                        + src[idx01 + c] as u32
                        + src[idx11 + c] as u32;
                    dst[out + c] = ((sum + 2) >> 2) as u8;
                }
            }

            let alpha_sum = src[idx00 + 3] as u32
                + src[idx10 + 3] as u32
                + src[idx01 + 3] as u32
                + src[idx11 + 3] as u32;
            dst[out + 3] = ((alpha_sum + 2) >> 2) as u8;
        }
    }

    (dst_w, dst_h, dst)
}

/// Generates a complete mipmap chain starting from `mip0` (`width x height`) down to `1x1`.
pub fn generate_rgba8_mip_chain(
    width: u32,
    height: u32,
    mip0: &[u8],
    srgb: bool,
) -> Vec<(u32, u32, Vec<u8>)> {
    let level_count = compute_mip_level_count(width, height) as usize;
    let mut chain = Vec::with_capacity(level_count);

    let expected_len = (width * height * 4) as usize;
    let mut cur_w = width.max(1);
    let mut cur_h = height.max(1);
    let mut cur_bytes = mip0[..expected_len.min(mip0.len())].to_vec();
    if cur_bytes.len() < expected_len {
        cur_bytes.resize(expected_len, 0);
    }
    chain.push((cur_w, cur_h, cur_bytes));

    while cur_w > 1 || cur_h > 1 {
        let (nw, nh, next_bytes) = {
            let (_, _, prev_bytes) = chain.last().expect("mip chain non-empty");
            downsample_rgba8_box(cur_w, cur_h, prev_bytes, srgb)
        };
        cur_w = nw;
        cur_h = nh;
        chain.push((cur_w, cur_h, next_bytes));
    }

    chain
}
