struct QuadUniform {
    mvp: mat4x4<f32>,
    // x = gamma_encode (1.0 when swapchain is sRGB), y = panel_aspect, z = bezel_u, w = bezel_v
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> quad: QuadUniform;
@group(1) @binding(0) var captured_tex: texture_2d<f32>;
@group(1) @binding(1) var captured_sampler: sampler;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_pos = quad.mvp * vec4<f32>(in.position, 1.0);
    out.uv = in.uv;
    return out;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let clamped = max(c, vec3<f32>(0.0));
    let low = clamped * 12.92;
    let high = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(high, low, clamped <= vec3<f32>(0.0031308));
}

fn sd_rounded_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - (half_size - vec2<f32>(radius));
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let clamped_uv = clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let sampled = textureSample(captured_tex, captured_sampler, clamped_uv);

    let aspect = max(quad.params.y, 0.1);
    let bezel_u = quad.params.z;
    let bezel_v = quad.params.w;

    let p_centered = (in.uv - vec2<f32>(0.5, 0.5)) * vec2<f32>(aspect, 1.0);
    let outer_half = vec2<f32>((0.5 + bezel_u) * aspect, 0.5 + bezel_v);
    let inner_half = vec2<f32>(0.5 * aspect, 0.5);

    let d_outer = sd_rounded_box(p_centered, outer_half, 0.028);
    let d_inner = sd_rounded_box(p_centered, inner_half, 0.010);

    if (d_outer > 0.0) {
        discard;
    }

    var out_col: vec4<f32>;
    if (d_inner <= 0.0) {
        // Imported shared D3D11 texture uses Bgra8Unorm containing desktop sRGB pixels.
        // Decode sRGB -> linear when writing into an sRGB swapchain; pass through otherwise.
        var rgb = sampled.rgb;
        if (quad.params.x > 0.5) {
            rgb = srgb_to_linear(rgb);
        }
        out_col = vec4<f32>(rgb, 1.0);
    } else {
        let rim = 1.0 - smoothstep(0.0, 0.007, abs(d_outer));
        let inner_edge = 1.0 - smoothstep(0.0, 0.005, abs(d_inner));
        var bezel_rgb = vec3<f32>(0.055, 0.085, 0.135) + vec3<f32>(0.30, 0.78, 1.0) * (rim * 0.60 + inner_edge * 0.22);
        if (quad.params.x < 0.5) {
            bezel_rgb = linear_to_srgb(bezel_rgb);
        }
        out_col = vec4<f32>(bezel_rgb, 0.90);
    }

    return out_col;
}
