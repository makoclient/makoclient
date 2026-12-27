struct Frame {
    view_proj: mat4x4<f32>,
    origin: vec4<f32>,
    // Glint scroll in tiles: first layer in xy, second in zw.
    glint: vec4<f32>,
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
    @location(3) extra: vec2<f32>,
    @location(4) lamp: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) extra: vec2<f32>,
    @location(3) rel: vec3<f32>,
    @location(4) lamp: vec4<f32>,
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

fn placed(
    pos: vec3<f32>,
    uv: vec2<f32>,
    color: vec4<f32>,
    extra: vec2<f32>,
    lamp: vec4<f32>,
) -> VertexOut {
    var out: VertexOut;
    out.clip = frame.view_proj * vec4<f32>(pos - frame.origin.xyz, 1.0);
    out.uv = uv;
    out.color = color;
    out.extra = extra;
    out.lamp = lamp;
    out.rel = pos - frame.origin.xyz - fog.eye_start.xyz;
    return out;
}

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    return placed(v.pos, v.uv, v.color, v.extra, v.lamp);
}

@fragment
fn fs_main(v: VertexOut) -> @location(0) vec4<f32> {
    // The unexplored part of a map is fainter than anything else that shows.
    return shade(v, select(0.1, 0.0, v.extra.x > 0.5 && v.extra.x < 0.9));
}

@fragment
fn fs_ghost(v: VertexOut) -> @location(0) vec4<f32> {
    return shade(v, 1.5 / 255.0);
}

// From the textures of the dragon to the one that it falls apart with.
const EYES_DISSOLVE: vec2<f32> = vec2<f32>(512.0, 0.0);
const BODY_DISSOLVE: vec2<f32> = vec2<f32>(512.0, 1184.0);

fn dissolved(at: vec2<f32>, left: f32) -> bool {
    let mask = textureSampleLevel(sheet, sheet_sampler, at, 0.0).a;
    return round(mask * 255.0) <= round((1.0 - left) * 255.0);
}

fn shade(v: VertexOut, faintest: f32) -> vec4<f32> {
    let texel = textureSample(sheet, sheet_sampler, v.uv);
    if v.lamp.a < 0.999 && dissolved(v.uv + BODY_DISSOLVE / SHEET_SIZE, v.lamp.a) {
        discard;
    }
    let base = select(vec4<f32>(1.0, 1.0, 1.0, 1.0), texel, v.extra.x > 0.5);
    let solid = v.color.a > 1.5;
    let alpha = base.a * min(v.color.a, 1.0);
    if (alpha < faintest) {
        discard;
    }
    // A flat color over what the texture shows.
    if v.extra.x > 0.1 && v.extra.x < 0.5 && texel.a < 0.1 {
        discard;
    }
    let hurt = v.extra.y > 0.0;
    let flash_color = select(fog.hit.rgb, vec3<f32>(1.0, 1.0, 1.0), !hurt);
    let flash = clamp(abs(v.extra.y) * select(1.0, fog.hit.w, hurt), 0.0, 1.0);
    var shaded = base.rgb * v.color.rgb;
    if v.extra.x > 1.5 {
        let neutral = min(base.r, min(base.g, base.b));
        let saturation = max(base.r, max(base.g, base.b)) - neutral;
        shaded = vec3<f32>(neutral) + saturation * v.color.rgb;
    }
    if v.extra.y < -1.0 {
        // The white of a lit fuse is added to the block.
        shaded -= 1.0 + v.extra.y;
    } else {
        shaded = mix(shaded, flash_color, flash);
    }
    shaded *= v.lamp.rgb;
    let f = fog_factor(length(v.rel));
    return vec4<f32>(mix(shaded, fog.color_end.rgb, f), select(alpha, 1.0, solid));
}

const SHEET_SIZE: vec2<f32> = vec2<f32>(2048.0, 8064.0);
const GLINT_ORIGIN: vec2<f32> = vec2<f32>(0.0, 3904.0);

fn glint_rotate(p: vec2<f32>, degrees: f32) -> vec2<f32> {
    let a = radians(degrees);
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

// The picture filtered and repeating, which the sheet's sampler does not do.
fn glint_layer(p: vec2<f32>, tint: vec3<f32>) -> vec3<f32> {
    let at = fract(p) * 64.0 - 0.5;
    let low = floor(at);
    let part = at - low;
    let upper = mix(glint_texel(low), glint_texel(low + vec2<f32>(1.0, 0.0)), part.x);
    let lower = mix(glint_texel(low + vec2<f32>(0.0, 1.0)), glint_texel(low + 1.0), part.x);
    let c = mix(upper, lower, part.y) * tint;
    return c * c;
}

fn glint_texel(p: vec2<f32>) -> vec3<f32> {
    let pixel = GLINT_ORIGIN + (p - floor(p / 64.0) * 64.0) + 0.5;
    return textureSampleLevel(sheet, sheet_sampler, pixel / SHEET_SIZE, 0.0).rgb;
}

// A layer the way the 1.8.9 client draws it: filtered, in the light of the item and in the fog.
fn smooth_glint(p: vec2<f32>, v: VertexOut) -> vec3<f32> {
    let at = p * 64.0 - 0.5;
    let low = floor(at);
    let part = at - low;
    let upper = mix(glint_texel(low), glint_texel(low + vec2<f32>(1.0, 0.0)), part.x);
    let lower = mix(glint_texel(low + vec2<f32>(0.0, 1.0)), glint_texel(low + 1.0), part.x);
    let shine = mix(upper, lower, part.y) * v.color.rgb * v.lamp.rgb;
    let c = mix(shine, fog.color_end.rgb, fog_factor(length(v.rel)));
    return c * c;
}

// Two layers at different angles and speeds added onto the item, the same as
// `glint_color` in ui.wgsl. v.uv holds static glint coordinates in tiles, the
// scroll comes from the frame, so the glint moves even on a reused mesh.
@fragment
fn fs_glint(v: VertexOut) -> @location(0) vec4<f32> {
    let base = textureSample(sheet, sheet_sampler, v.extra);
    if v.color.a < 0.25 {
        let first = glint_rotate(v.uv, -50.0) + frame.glint.xy;
        let second = glint_rotate(v.uv, 10.0) + frame.glint.zw;
        return vec4<f32>(smooth_glint(first, v) + smooth_glint(second, v), 1.0);
    }
    if v.color.a < 0.75 {
        let first = glint_rotate(v.uv, 30.0) / 3.0;
        let second = glint_rotate(v.extra, -30.0) / 3.0;
        return vec4<f32>(smooth_glint(first, v) + smooth_glint(second, v), 1.0);
    }
    let first = glint_rotate(v.uv, 30.0) + frame.glint.xy;
    let second = glint_rotate(v.uv, -60.0) + frame.glint.zw;
    let a = glint_layer(first, v.color.rgb);
    let b = glint_layer(second, v.color.rgb);
    if (base.a < 0.1) {
        discard;
    }
    let f = fog_factor(length(v.rel));
    return vec4<f32>((a + b) * (1.0 - f), 1.0);
}

// Texture sizes by the last byte of the lamp, see `GlowSheet` in entities.rs.
fn emissive_cell(sheet: u32) -> vec2<f32> {
    let index = sheet & 3u;
    if index == 0u {
        return vec2<f32>(64.0, 32.0);
    }
    return select(vec2<f32>(256.0, 256.0), vec2<f32>(64.0, 64.0), index == 1u);
}

@fragment
fn fs_emissive(v: VertexOut) -> @location(0) vec4<f32> {
    let sheet_bits = u32(round(v.lamp.a * 255.0));
    if (sheet_bits & 8u) != 0u {
        let plain = mix(v.color.rgb * v.lamp.rgb, fog.color_end.rgb, fog_factor(length(v.rel)));
        return vec4<f32>(plain * v.color.a, 1.0);
    }
    let size = emissive_cell(sheet_bits);
    let cell = fract(v.uv / size) * size;
    let at = (v.extra + cell) / SHEET_SIZE;
    if v.color.a < 0.999 && dissolved(at + EYES_DISSOLVE / SHEET_SIZE, v.color.a) {
        discard;
    }
    let texel = textureSampleLevel(sheet, sheet_sampler, at, 0.0);
    if (sheet_bits & 4u) != 0u && texel.a < 0.1 {
        discard;
    }
    let f = clamp(
        (length(v.rel) - fog.eye_start.w) / (fog.color_end.w - fog.eye_start.w),
        0.0,
        1.0,
    );
    return vec4<f32>(texel.rgb * v.color.rgb * v.lamp.rgb * (1.0 - f), 1.0);
}

const BORDER_ORIGIN: vec2<f32> = vec2<f32>(0.0, 5760.0);

@fragment
fn fs_border(v: VertexOut) -> @location(0) vec4<f32> {
    let pixel = BORDER_ORIGIN + fract(v.uv) * 256.0;
    let texel = textureSample(sheet, sheet_sampler, pixel / SHEET_SIZE);
    if (texel.a * v.color.a < 0.01) {
        discard;
    }
    return vec4<f32>(texel.rgb * v.color.rgb, texel.a * v.color.a);
}
