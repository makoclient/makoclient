struct Frame {
    view_proj: mat4x4<f32>,
    light: vec4<f32>,
    extra: vec4<f32>,
    origin: vec4<i32>,
    eye: vec4<f32>,
};

struct Statics {
    tiles: array<vec4<f32>, 4096>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read> statics: Statics;
@group(0) @binding(2) var atlas: texture_2d<f32>;
@group(0) @binding(3) var atlas_sampler: sampler;
@group(0) @binding(4) var<storage, read> origins: array<vec4<i32>>;

struct Fog {
    color_end: vec4<f32>,
    eye_start: vec4<f32>,
};

@group(0) @binding(5) var<uniform> fog: Fog;
@group(0) @binding(6) var<storage, read> palettes: array<u32>;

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

fn apply_fog(rgb: vec3<f32>, rel: vec3<f32>) -> vec3<f32> {
    return mix(rgb, fog.color_end.rgb, fog_factor(length(rel)));
}

fn palette_tint(base: u32, index: u32) -> vec3<f32> {
    let packed = palettes[base + index];
    return vec3<f32>(
        f32((packed >> 16u) & 0xFFu),
        f32((packed >> 8u) & 0xFFu),
        f32(packed & 0xFFu),
    ) * (1.0 / 255.0);
}

struct VertexInput {
    @location(0) packed: vec3<u32>,
    @location(1) section: u32,
};

struct VertexOutput {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv0: vec2<f32>,
    @location(1) uv1: vec2<f32>,
    @location(2) shade: vec3<f32>,
    @location(3) @interpolate(flat) tint: vec3<f32>,
    @location(4) @interpolate(flat) overlay: f32,
    @location(5) rel: vec3<f32>,
};

fn corner_uv(face: u32, corner: u32) -> vec2<f32> {
    let hi = f32((corner >> 1u) & 1u);
    let lo = f32(((corner + 1u) >> 1u) & 1u);
    if face == 0u {
        return vec2<f32>(lo, 1.0 - hi);
    }
    if face == 1u {
        return vec2<f32>(lo, hi);
    }
    return vec2<f32>(hi, lo);
}

fn rotate_uv(uv: vec2<f32>, rotation: u32) -> vec2<f32> {
    if rotation == 1u {
        return vec2<f32>(uv.y, 1.0 - uv.x);
    }
    if rotation == 2u {
        return vec2<f32>(1.0 - uv.x, 1.0 - uv.y);
    }
    if rotation == 3u {
        return vec2<f32>(1.0 - uv.y, uv.x);
    }
    return uv;
}

fn face_shade(face: u32) -> f32 {
    switch face {
        case 1u: {
            return 0.5;
        }
        case 2u, 3u: {
            return 0.8;
        }
        case 4u, 5u: {
            return 0.6;
        }
        default: {
            return 1.0;
        }
    }
}

fn level_brightness(level: f32) -> f32 {
    let b = clamp(level, 0.0, 15.0) / 15.0;
    let ambient = frame.light.z;
    return (b / (4.0 - 3.0 * b)) * (1.0 - ambient) + ambient;
}

fn lightmap(sky: f32, block: f32) -> vec3<f32> {
    let sun = frame.light.x;
    let s = level_brightness(sky) * (sun * 0.95 + 0.05);
    let b = level_brightness(block) * (frame.light.w * 0.1 + 1.5);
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

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    let w0 = in.packed.x;
    let w1 = in.packed.y;
    let w2 = in.packed.z;
    let face = (w0 >> 29u) & 7u;
    let sky = f32(w2 & 0xFFu) * (1.0 / 16.0);
    let block = f32((w2 >> 8u) & 0xFFu) * (1.0 / 16.0);
    let occlusion = 1.0 - 0.2 * f32((w2 >> 16u) & 7u);
    let tint_top = (w2 >> 31u) << 6u;

    var local: vec3<f32>;
    var tile: u32;
    var overlay_tile: u32 = 0u;
    var tint_index: u32;
    var cuv: vec2<f32>;
    var shade_face: u32 = face;
    if face == 7u {
        let whole = vec3<f32>(
            f32(w0 & 0x1FFu),
            f32((w0 >> 9u) & 0x1FFu),
            f32((w0 >> 18u) & 0x1FFu),
        );
        let fraction = vec3<f32>(
            f32((w2 >> 19u) & 7u),
            f32((w2 >> 22u) & 7u),
            f32((w2 >> 25u) & 7u),
        ) * 0.125;
        local = (whole + fraction - vec3<f32>(16.0)) * (1.0 / 16.0);
        tile = w1 & 0xFFFu;
        tint_index = ((w1 >> 26u) & 0xFu) | (((w1 >> 30u) & 3u) << 4u) | tint_top;
        cuv = vec2<f32>(f32((w1 >> 12u) & 0x7Fu), f32((w1 >> 19u) & 0x7Fu)) * (1.0 / 64.0);
        shade_face = (w2 >> 28u) & 7u;
    } else {
        local = vec3<f32>(
            f32(w0 & 0x1FFu),
            f32((w0 >> 9u) & 0x1FFu),
            f32((w0 >> 18u) & 0x1FFu),
        ) * (1.0 / 16.0);
        let corner = (w0 >> 27u) & 3u;
        tile = w1 & 0xFFFu;
        overlay_tile = (w1 >> 12u) & 0xFFFu;
        tint_index = ((w1 >> 24u) & 0xFu) | (((w1 >> 30u) & 3u) << 4u) | tint_top;
        let rotation = (w1 >> 28u) & 3u;
        cuv = rotate_uv(corner_uv(face, corner), rotation);
    }
    let r0 = statics.tiles[tile];
    let r1 = statics.tiles[overlay_tile];

    var out: VertexOutput;
    let section = origins[in.section];
    let world = vec3<f32>(section.xyz - frame.origin.xyz) + local;
    out.clip = frame.view_proj * vec4<f32>(world, 1.0);
    out.rel = world - frame.eye.xyz;
    out.uv0 = mix(r0.xy, r0.zw, cuv);
    out.uv1 = mix(r1.xy, r1.zw, cuv);
    out.shade = lightmap(sky, block) * (occlusion * face_shade(shade_face));
    out.tint = palette_tint(bitcast<u32>(section.w), tint_index);
    out.overlay = select(0.0, 1.0, overlay_tile != 0u);
    return out;
}

fn surface(uv0: vec2<f32>, uv1: vec2<f32>, tint: vec3<f32>, overlay: f32, shade: vec3<f32>) -> vec4<f32> {
    let base = textureSample(atlas, atlas_sampler, uv0);
    let over = textureSample(atlas, atlas_sampler, uv1);
    let base_rgb = base.rgb * mix(tint, vec3<f32>(1.0), overlay);
    let rgb = mix(base_rgb, over.rgb * tint, over.a * overlay);
    return vec4<f32>(rgb * shade, base.a);
}

@fragment
fn fs_opaque(in: VertexOutput) -> @location(0) vec4<f32> {
    let c = surface(in.uv0, in.uv1, in.tint, in.overlay, in.shade);
    return vec4<f32>(apply_fog(c.rgb, in.rel), 1.0);
}

@fragment
fn fs_cutout(in: VertexOutput) -> @location(0) vec4<f32> {
    let c = surface(in.uv0, in.uv1, in.tint, in.overlay, in.shade);
    if c.a < 0.1 {
        discard;
    }
    return vec4<f32>(apply_fog(c.rgb, in.rel), 1.0);
}

@fragment
fn fs_translucent(in: VertexOutput) -> @location(0) vec4<f32> {
    let c = surface(in.uv0, in.uv1, in.tint, in.overlay, in.shade);
    return vec4<f32>(apply_fog(c.rgb, in.rel), c.a);
}
