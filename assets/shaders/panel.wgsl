struct CameraUniform {
    view: mat4x4<f32>,
    // x = panini_d, y = u_max, z = aspect, w = show_cas (0.0 or 1.0)
    proj_params: vec4<f32>,
    // x = z_near, y = z_far, z = gamma_encode (1.0 if non-sRGB surface), w = unused
    depth_params: vec4<f32>,
};

struct PanelUniform {
    // x = hover_u, y = hover_v, z = hover_active, w = brightness_gain
    hover_state: vec4<f32>,
    // x = is_focused, y = is_hovered, z = cas_strength, w = panel_aspect
    style_state: vec4<f32>,
    // x = tex_w, y = tex_h, z = corner_radius, w = border_width
    metrics: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(1) @binding(0) var<uniform> panel: PanelUniform;
@group(1) @binding(1) var panel_tex: texture_2d<f32>;
@group(1) @binding(2) var panel_sampler: sampler;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world_normal: vec3<f32>,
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
    out.world_normal = in.normal;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - (half_size - vec2<f32>(radius));
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

fn linear_to_srgb(rgb: vec3<f32>) -> vec3<f32> {
    return pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
}

fn srgb_to_linear(rgb: vec3<f32>) -> vec3<f32> {
    return pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
}

fn perceptual_luma(srgb: vec3<f32>) -> f32 {
    return dot(srgb, vec3<f32>(0.299, 0.587, 0.114));
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let uv = clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let duv_dx = dpdx(in.uv);
    let duv_dy = dpdy(in.uv);

    let tex_size = max(vec2<f32>(panel.metrics.x, panel.metrics.y), vec2<f32>(1.0));
    let max_step = 4.0 / tex_size;
    let step_x = clamp(duv_dx, -max_step, max_step);
    let step_y = clamp(duv_dy, -max_step, max_step);

    // Unconditional texture sampling in uniform control flow for valid derivatives and mipmaps.
    let c_sample = textureSample(panel_tex, panel_sampler, uv);
    let n_lin = textureSample(panel_tex, panel_sampler, clamp(uv - step_y, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    let s_lin = textureSample(panel_tex, panel_sampler, clamp(uv + step_y, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    let w_lin = textureSample(panel_tex, panel_sampler, clamp(uv - step_x, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    let e_lin = textureSample(panel_tex, panel_sampler, clamp(uv + step_x, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;

    // Screen-pixel space Contrast Adaptive Sharpening (CAS) using perceptual sRGB luma weights (OQ-02).
    let c_p = linear_to_srgb(c_sample.rgb);
    let n_p = linear_to_srgb(n_lin);
    let s_p = linear_to_srgb(s_lin);
    let w_p = linear_to_srgb(w_lin);
    let e_p = linear_to_srgb(e_lin);

    let l_c = perceptual_luma(c_p);
    let l_n = perceptual_luma(n_p);
    let l_s = perceptual_luma(s_p);
    let l_w = perceptual_luma(w_p);
    let l_e = perceptual_luma(e_p);

    let min_l = min(l_c, min(min(l_n, l_s), min(l_w, l_e)));
    let max_l = max(l_c, max(max(l_n, l_s), max(l_w, l_e)));
    let d_max = max(1.0 - max_l, 0.0001);
    let amp = sqrt(clamp(min(min_l, d_max) / max(max_l, 0.0001), 0.0, 1.0));

    let cas_strength = clamp(panel.style_state.z * camera.proj_params.w, 0.0, 1.0);
    let peak = -1.0 / mix(8.0, 4.5, cas_strength);
    let w_cas = amp * peak * cas_strength;

    let min_p = min(c_p, min(min(n_p, s_p), min(w_p, e_p)));
    let max_p = max(c_p, max(max(n_p, s_p), max(w_p, e_p)));
    let sharp_p = clamp(
        (c_p + w_cas * (n_p + s_p + w_p + e_p)) / (1.0 + 4.0 * w_cas),
        min_p,
        max_p,
    );
    var rgb = srgb_to_linear(sharp_p);

    // Focus-tier brightness gain (1.0 focused primary, 0.82 peripheral visible).
    rgb = rgb * panel.hover_state.w;

    // Aspect-corrected rounded panel SDF for crisp border & corner shaping.
    let panel_aspect = max(panel.style_state.w, 0.1);
    let p_centered = (in.uv - vec2<f32>(0.5, 0.5)) * vec2<f32>(panel_aspect, 1.0);
    let half_size = vec2<f32>(0.5 * panel_aspect, 0.5);
    let corner_r = panel.metrics.z;
    let d_edge = sd_rounded_box(p_centered, half_size, corner_r);

    if (d_edge > 0.001) {
        discard;
    }

    let is_focused = clamp(panel.style_state.x, 0.0, 1.0);
    let is_hovered = clamp(panel.style_state.y, 0.0, 1.0);
    // Gate outer chrome lines by texture alpha so shaped translucent surfaces (e.g. the 3D Dock capsule)
    // do not draw a floating rectangular frame around their transparent outer padding.
    let content_mask = smoothstep(0.05, 0.25, c_sample.a);

    // Subtle crisp rim border around the window perimeter.
    let border_w = max(panel.metrics.w, 0.002);
    let border_mask = 1.0 - smoothstep(0.0, border_w, -d_edge);
    let border_base = mix(
        vec3<f32>(0.08, 0.12, 0.19),
        vec3<f32>(0.12, 0.45, 0.85),
        is_focused,
    );
    let border_color = mix(border_base, vec3<f32>(0.22, 0.78, 1.0), is_hovered);
    let border_alpha = mix(0.45, 0.92, max(is_focused, is_hovered));
    rgb = mix(rgb, border_color, border_mask * border_alpha * content_mask);

    // Subtle top grab-bar accent pill along the upper bezel edge.
    let grab_pill = (1.0 - smoothstep(0.004, 0.010, in.uv.y))
        * (1.0 - smoothstep(0.11, 0.15, abs(in.uv.x - 0.5)));
    let grab_color = mix(
        vec3<f32>(0.20, 0.30, 0.44),
        vec3<f32>(0.30, 0.80, 1.0),
        max(is_focused * 0.75, is_hovered),
    );
    rgb = mix(
        rgb,
        grab_color,
        grab_pill * mix(0.35, 0.88, max(is_focused, is_hovered)) * content_mask,
    );

    let edge_alpha = 1.0 - smoothstep(-0.002, 0.001, d_edge);
    var final_col = vec4<f32>(rgb, edge_alpha * c_sample.a);

    if (camera.depth_params.z > 0.5) {
        final_col = vec4<f32>(linear_to_srgb(final_col.rgb), final_col.a);
    }
    return final_col;
}
