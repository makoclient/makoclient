struct Frame {
    view_proj: mat4x4<f32>,
    origin: vec4<f32>,
};

struct Fog {
    color_end: vec4<f32>,
    eye_start: vec4<f32>,
    hit: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var sheet: texture_2d<f32>;
@group(0) @binding(2) var sheet_sampler: sampler;
@group(0) @binding(3) var<uniform> fog: Fog;

struct VertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) rel: vec3<f32>,
};

fn fog_factor(distance: f32) -> f32 {
    if fog.eye_start.w < 0.0 {
        return 1.0 - exp(-fog.color_end.w * distance);
    }
    return clamp(
        (distance - fog.eye_start.w) / (fog.color_end.w - fog.eye_start.w),
        0.0,
        1.0,
    );
}

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = frame.view_proj * vec4<f32>(v.pos - frame.origin.xyz, 1.0);
    out.uv = v.uv;
    out.color = v.color;
    out.rel = v.pos - frame.origin.xyz - fog.eye_start.xyz;
    return out;
}

@fragment
fn fs_main(v: VertexOut) -> @location(0) vec4<f32> {
    let texel = textureSample(sheet, sheet_sampler, v.uv);
    if (texel.a * v.color.a < 0.1) {
        discard;
    }
    let shaded = texel.rgb * v.color.rgb;
    let f = fog_factor(length(v.rel));
    return vec4<f32>(mix(shaded, fog.color_end.rgb, f), texel.a * v.color.a);
}
