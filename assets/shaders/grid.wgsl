struct CameraUniform {
    view: mat4x4<f32>,
    proj_params: vec4<f32>,
    depth_params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) world_pos: vec3<f32>,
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
    out.color = in.color;
    out.world_pos = in.position;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // Smooth radial distance fade for horizon grid; 3D cursor rings within 2.5m remain 100% opaque.
    let radial_dist = length(in.world_pos.xz);
    let radial_fade = 1.0 - smoothstep(2.6, 8.5, radial_dist);

    var col = vec4<f32>(in.color.rgb, in.color.a * radial_fade);
    if (camera.depth_params.z > 0.5) {
        col = vec4<f32>(pow(max(col.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2)), col.a);
    }
    return col;
}
