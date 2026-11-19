struct CameraUniform {
    view: mat4x4<f32>,
    // x = panini_d, y = u_max, z = aspect, w = cas_strength
    proj_params: vec4<f32>,
    // x = z_near, y = z_far, z = gamma_encode (1.0 if non-sRGB surface), w = unused
    depth_params: vec4<f32>,
};

struct PanelUniform {
    // x = hover_u, y = hover_v, z = hover_active, w = is_focused
    hover_state: vec4<f32>,
    // x = click_u, y = click_v, z = click_active, w = bezel_u
    click_state: vec4<f32>,
    // x = bezel_v, y = tex_w, z = tex_h, w = unused
    metrics: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(1) @binding(0) var<uniform> panel: PanelUniform;
@group(1) @binding(1) var panel_tex: texture_2d<f32>;
@group(1) @binding(2) var panel_sampler: sampler;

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
    let p_v = (camera.view * vec4<f32>(in.position, 1.0)).xyz;
    let d = camera.proj_params.x;
    let u_max = camera.proj_params.y;
    let aspect = camera.proj_params.z;
    let z_near = camera.depth_params.x;
    let z_far = camera.depth_params.y;

    let r_xz = length(p_v.xz);
    let clip_w = (d * r_xz - p_v.z) / (d + 1.0);
    let clip_x = p_v.x / u_max;
    let clip_y = (p_v.y * aspect) / u_max;
    let clip_z = (z_far / (z_far - z_near)) * (clip_w - z_near);

    out.clip_pos = vec4<f32>(clip_x, clip_y, clip_z, clip_w);
    out.uv = in.uv;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - (half_size - vec2<f32>(radius));
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let tex_size = vec2<f32>(panel.metrics.y, panel.metrics.z);
    let inv_tex = 1.0 / max(tex_size, vec2<f32>(1.0));
    let clamped_uv = clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0));

    // Unconditional texture sampling in uniform control flow for valid derivatives & mipmaps.
    let center_col = textureSample(panel_tex, panel_sampler, clamped_uv);
    let n_col = textureSample(panel_tex, panel_sampler, clamped_uv + vec2<f32>(0.0, -inv_tex.y)).rgb;
    let s_col = textureSample(panel_tex, panel_sampler, clamped_uv + vec2<f32>(0.0, inv_tex.y)).rgb;
    let w_col = textureSample(panel_tex, panel_sampler, clamped_uv + vec2<f32>(-inv_tex.x, 0.0)).rgb;
    let e_col = textureSample(panel_tex, panel_sampler, clamped_uv + vec2<f32>(inv_tex.x, 0.0)).rgb;

    // 5-tap Contrast Adaptive Sharpening (CAS) clamped to local min/max to prevent text halos.
    let c_rgb = center_col.rgb;
    let min_rgb = min(c_rgb, min(min(n_col, s_col), min(w_col, e_col)));
    let max_rgb = max(c_rgb, max(max(n_col, s_col), max(w_col, e_col)));
    let d_max = max(vec3<f32>(1.0) - max_rgb, vec3<f32>(0.0001));
    let amp = sqrt(clamp(min(min_rgb, d_max) / max(max_rgb, vec3<f32>(0.0001)), vec3<f32>(0.0), vec3<f32>(1.0)));
    let cas_strength = clamp(camera.proj_params.w, 0.0, 1.0);
    let peak = -1.0 / mix(8.0, 5.0, cas_strength);
    let w_cas = amp * peak * cas_strength;
    let sharpened = clamp(
        (c_rgb + w_cas * (n_col + s_col + w_col + e_col)) / (vec3<f32>(1.0) + 4.0 * w_cas),
        min_rgb,
        max_rgb,
    );

    // Rounded SDF bezel geometry in aspect-corrected panel space.
    let panel_aspect = panel.metrics.y / max(panel.metrics.z, 1.0);
    let p_centered = (in.uv - vec2<f32>(0.5, 0.5)) * vec2<f32>(panel_aspect, 1.0);
    let outer_half = vec2<f32>((0.5 + panel.click_state.w) * panel_aspect, 0.5 + panel.metrics.x);
    let inner_half = vec2<f32>(0.5 * panel_aspect, 0.5);

    let d_outer = sd_rounded_box(p_centered, outer_half, 0.032);
    let d_inner = sd_rounded_box(p_centered, inner_half, 0.012);

    if (d_outer > 0.0) {
        discard;
    }

    var final_col: vec4<f32>;
    if (d_inner <= 0.0) {
        var rgb = sharpened;

        // Subtle brightness dimming for peripheral unfocused panels.
        let focus_gain = mix(0.84, 1.0, panel.hover_state.w);
        rgb = rgb * focus_gain;

        // Hover crosshair indicator (cyan).
        if (panel.hover_state.z > 0.5) {
            let dp = abs(in.uv - panel.hover_state.xy) * tex_size;
            let on_cross = ((dp.x < 12.0 && dp.y < 1.5) || (dp.y < 12.0 && dp.x < 1.5));
            if (on_cross) {
                rgb = mix(rgb, vec3<f32>(0.25, 0.90, 1.0), 0.85);
            }
        }

        // Last clicked raycast target reticle (bright emerald ring + white center dot).
        if (panel.click_state.z > 0.5) {
            let dist_px = length((in.uv - panel.click_state.xy) * tex_size);
            if (dist_px < 3.5) {
                rgb = vec3<f32>(1.0, 1.0, 1.0);
            } else if (abs(dist_px - 15.0) < 2.2) {
                rgb = vec3<f32>(0.18, 0.96, 0.52);
            }
        }

        final_col = vec4<f32>(rgb, 1.0);
    } else {
        // VisionOS-inspired frosted translucent glass bezel + rim highlight + bottom grab pill.
        let rim = 1.0 - smoothstep(0.0, 0.008, abs(d_outer));
        let inner_edge = 1.0 - smoothstep(0.0, 0.006, abs(d_inner));
        let hovered = panel.hover_state.z;
        let focused = panel.hover_state.w;

        let base_glass = mix(vec3<f32>(0.05, 0.07, 0.11), vec3<f32>(0.09, 0.14, 0.21), max(hovered, focused * 0.6));
        let rim_color = mix(
            vec3<f32>(0.28, 0.36, 0.48),
            vec3<f32>(0.32, 0.82, 1.0),
            max(hovered, focused * 0.75),
        );

        var bezel_rgb = base_glass + rim_color * (rim * 0.65 + inner_edge * 0.20);
        var bezel_alpha = 0.86;

        // Bottom grab bar pill centered along the lower bezel.
        let pill_center_v = 1.0 + panel.metrics.x * 0.55;
        if (abs(in.uv.y - pill_center_v) < 0.0055 && abs(in.uv.x - 0.5) < 0.11) {
            bezel_rgb = mix(vec3<f32>(0.45, 0.55, 0.68), vec3<f32>(0.55, 0.92, 1.0), hovered);
            bezel_alpha = 0.95;
        }

        final_col = vec4<f32>(bezel_rgb, bezel_alpha);
    }

    // Fallback sRGB encode only if the swapchain surface is linear Unorm.
    if (camera.depth_params.z > 0.5) {
        final_col = vec4<f32>(pow(max(final_col.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2)), final_col.a);
    }
    return final_col;
}
