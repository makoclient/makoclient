struct Frame {
    view_proj: mat4x4<f32>,
    light: vec4<f32>,
    extra: vec4<f32>,
    origin: vec4<f32>,
};

struct Fog {
    color_end: vec4<f32>,
    eye_start: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var sheet: texture_2d<f32>;
@group(0) @binding(2) var sheet_sampler: sampler;
@group(0) @binding(3) var<uniform> fog: Fog;

struct VertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) light: vec2<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) light: vec2<f32>,
    @location(3) rel: vec3<f32>,
};

fn level_brightness(level: f32) -> f32 {
    let b = clamp(level, 0.0, 1.0);
    let ambient = frame.light.z;
    return (b / (4.0 - 3.0 * b)) * (1.0 - ambient) + ambient;
}

fn lightmap(sky: f32, block: f32) -> vec3<f32> {
    let sun = frame.light.x;
    let s = level_brightness(sky) * (sun * 0.95 + 0.05);
    let b = level_brightness(block) * (frame.extra.z * 0.1 + 1.5);
    let s_rg = s * (sun * 0.65 + 0.35);
    let warm = vec3<f32>(b, b * ((b * 0.6 + 0.4) * 0.6 + 0.4), b * (b * b * 0.6 + 0.4));
    var c = clamp((vec3<f32>(s_rg, s_rg, s) + warm) * 0.96 + 0.03, vec3<f32>(0.0), vec3<f32>(1.0));
    if frame.extra.x > 0.5 {
        c = clamp(vec3<f32>(0.22, 0.28, 0.25) + c * 0.75, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if frame.extra.y > 0.0 {
        let peak = max(c.r, max(c.g, c.b));
        c = clamp(mix(c, c / peak, frame.extra.y), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let inv = vec3<f32>(1.0) - c;
    let boosted = vec3<f32>(1.0) - inv * inv * inv * inv;
    c = mix(c, boosted, frame.light.y);
    return clamp(c * 0.96 + 0.03, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn apply_fog(rgb: vec3<f32>, rel: vec3<f32>) -> vec3<f32> {
    var f: f32;
    if fog.eye_start.w < 0.0 {
        f = 1.0 - exp(-fog.color_end.w * length(rel));
    } else {
        f = clamp(
            (length(rel) - fog.eye_start.w) / (fog.color_end.w - fog.eye_start.w),
            0.0,
            1.0,
        );
    }
    return mix(rgb, fog.color_end.rgb, f);
}

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = frame.view_proj * vec4<f32>(v.pos - frame.origin.xyz, 1.0);
    out.uv = v.uv;
    out.color = vec4<f32>(v.color.rgb * lightmap(v.light.x, v.light.y), v.color.a);
    out.light = v.light;
    out.rel = v.pos - frame.origin.xyz - fog.eye_start.xyz;
    return out;
}

@vertex
fn vs_beam(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = frame.view_proj * vec4<f32>(v.pos - frame.origin.xyz, 1.0);
    out.uv = v.uv;
    out.color = v.color;
    out.light = v.light;
    out.rel = v.pos - frame.origin.xyz - fog.eye_start.xyz;
    return out;
}

@fragment
fn fs_main(v: VertexOut) -> @location(0) vec4<f32> {
    let texel = textureSampleLevel(sheet, sheet_sampler, v.uv, 0.0);
    if texel.a * v.color.a < 0.1 {
        discard;
    }
    return vec4<f32>(apply_fog(texel.rgb * v.color.rgb, v.rel), 1.0);
}

@fragment
fn fs_beam(v: VertexOut) -> @location(0) vec4<f32> {
    let along = fract(v.uv.y * 0.5 - frame.light.w * 0.25);
    let uv = vec2<f32>(v.uv.x, v.light.x + along * v.light.y);
    let texel = textureSampleLevel(sheet, sheet_sampler, uv, 0.0);
    let alpha = texel.a * v.color.a;
    return vec4<f32>(apply_fog(texel.rgb * v.color.rgb, v.rel), alpha);
}
