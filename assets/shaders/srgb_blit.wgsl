@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;

struct BlitVertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

fn srgb_to_linear_channel(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> BlitVertexOut {
    var out: BlitVertexOut;
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    out.clip_pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(0.5 * (x + 1.0), 0.5 * (1.0 - y));
    return out;
}

@fragment
fn fs_main(in: BlitVertexOut) -> @location(0) vec4<f32> {
    let raw = textureSample(src_tex, src_sampler, in.uv);
    let lin = vec3<f32>(
        srgb_to_linear_channel(raw.r),
        srgb_to_linear_channel(raw.g),
        srgb_to_linear_channel(raw.b),
    );
    return vec4<f32>(lin, raw.a);
}
