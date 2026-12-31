struct Frame {
    view_proj: mat4x4<f32>,
    origin: vec4<f32>,
    // Glint scroll in tiles: first layer in xy, second in zw.
    glint: vec4<f32>,
    worn_glint: vec4<f32>,
};

struct Fog {
    color_end: vec4<f32>,
    eye_start: vec4<f32>,
    hit: vec4<f32>,
    edge: vec4<f32>,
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
};

struct VertexOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) extra: vec2<f32>,
    @location(3) rel: vec3<f32>,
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

// 1.21.11 has two fogs, the air's (or water's) by distance and the one that hides the edge of the
// loaded world, and draws the thicker. `fog.edge` holds the second one; 1.8.9 leaves it at zero.
fn fog_at(rel: vec3<f32>) -> f32 {
    if fog.edge.z < 0.5 {
        return fog_factor(length(rel));
    }
    let air = (length(rel) - fog.eye_start.w) / (fog.color_end.w - fog.eye_start.w);
    let across = max(length(rel.xz), abs(rel.y));
    let far = (across - fog.edge.x) / (fog.edge.y - fog.edge.x);
    return clamp(max(air, far), 0.0, 1.0);
}

fn placed(pos: vec3<f32>, uv: vec2<f32>, color: vec4<f32>, extra: vec2<f32>) -> VertexOut {
    var out: VertexOut;
    out.clip = frame.view_proj * vec4<f32>(pos - frame.origin.xyz, 1.0);
    out.uv = uv;
    out.color = color;
    out.extra = extra;
    out.rel = pos - frame.origin.xyz - fog.eye_start.xyz;
    return out;
}

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    return placed(v.pos, v.uv, v.color, v.extra);
}

// The sheet has one mip level and a nearest sampler, so every read names level 0: no derivatives,
// and no helper pixels around the edges of small faces.
@fragment
fn fs_main(v: VertexOut) -> @location(0) vec4<f32> {
    let texel = textureSampleLevel(sheet, sheet_sampler, v.uv, 0.0);
    let base = select(vec4<f32>(1.0, 1.0, 1.0, 1.0), texel, v.extra.x > 0.5);
    let alpha = base.a * abs(v.color.a);
    if (alpha < 0.1) {
        discard;
    }
    let hurt = v.extra.y > 0.0;
    let flash_color = select(fog.hit.rgb, vec3<f32>(1.0, 1.0, 1.0), !hurt);
    let flash = clamp(abs(v.extra.y) * select(1.0, fog.hit.w, hurt), 0.0, 1.0);
    let tinted = mix(base.rgb, flash_color, flash);
    var shaded = tinted * v.color.rgb;
    if v.extra.x > 1.5 {
        let neutral = min(base.r, min(base.g, base.b));
        let saturation = max(base.r, max(base.g, base.b)) - neutral;
        shaded = vec3<f32>(neutral) + saturation * v.color.rgb;
    }
    // A name behind a wall has a negative alpha in 1.21.11: no fog hides it.
    let f = select(fog_at(v.rel), 0.0, v.color.a < 0.0);
    return vec4<f32>(mix(shaded, fog.color_end.rgb, f), alpha);
}

const SHEET_SIZE: vec2<f32> = vec2<f32>(2048.0, 5952.0);
const GLINT_ORIGIN: vec2<f32> = vec2<f32>(1024.0, 2880.0);

fn glint_texel(at: vec2<f32>) -> vec3<f32> {
    let pixel = GLINT_ORIGIN + (at - floor(at / 64.0) * 64.0) + 0.5;
    return textureSampleLevel(sheet, sheet_sampler, pixel / SHEET_SIZE, 0.0).rgb;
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

// Two layers at different angles and speeds added onto the item or armour, the
// items' like `glint_color` in ui.wgsl. v.uv holds static glint coordinates, the
// scroll comes from the frame, so the glint moves even on a reused mesh.
@fragment
fn fs_glint(v: VertexOut) -> @location(0) vec4<f32> {
    if textureSampleLevel(sheet, sheet_sampler, v.extra, 0.0).a < 0.1 {
        discard;
    }
    let worn = v.color.a < 0.75;
    // The turns of the two layers in degrees, an item's and then worn armour's.
    const TURNS = radians(vec4<f32>(vec2<f32>(-50.0, 10.0), vec2<f32>(30.0, -30.0)));
    const COS = cos(TURNS);
    const SIN = sin(TURNS);
    let c = select(COS.xy, COS.zw, worn);
    let s = select(SIN.xy, SIN.zw, worn);
    let size = select(1.0, 1.0 / 3.0, worn);
    var scroll = frame.glint;
    if worn {
        scroll = frame.worn_glint;
    }
    // Both layers turned: their first coordinates, then their second ones.
    let across = c * v.uv.x - s * v.uv.y;
    let down = s * v.uv.x + c * v.uv.y;
    let first = vec2<f32>(across.x, down.x) * size + scroll.xy;
    let second = vec2<f32>(across.y, down.y) * size + scroll.zw;
    let a = glint_layer(first, v.color.rgb);
    let b = glint_layer(second, v.color.rgb);
    let f = fog_at(v.rel);
    return vec4<f32>((a + b) * (1.0 - f), 1.0);
}

const EMISSIVE_CELL: vec2<f32> = vec2<f32>(64.0, 32.0);

@fragment
fn fs_emissive(v: VertexOut) -> @location(0) vec4<f32> {
    let cell = fract(v.uv / EMISSIVE_CELL) * EMISSIVE_CELL;
    let texel = textureSampleLevel(sheet, sheet_sampler, (v.extra + cell) / SHEET_SIZE, 0.0);
    if (texel.a < 0.1) {
        discard;
    }
    var f = clamp(
        (length(v.rel) - fog.eye_start.w) / (fog.color_end.w - fog.eye_start.w),
        0.0,
        1.0,
    );
    if fog.edge.z > 0.5 {
        f = fog_at(v.rel);
    }
    return vec4<f32>(texel.rgb * v.color.rgb * (1.0 - f), 1.0);
}

const BORDER_ORIGIN: vec2<f32> = vec2<f32>(0.0, 5696.0);

@fragment
fn fs_border(v: VertexOut) -> @location(0) vec4<f32> {
    let pixel = BORDER_ORIGIN + fract(v.uv) * 256.0;
    let texel = textureSampleLevel(sheet, sheet_sampler, pixel / SHEET_SIZE, 0.0);
    if (texel.a * v.color.a < 0.01) {
        discard;
    }
    return vec4<f32>(texel.rgb * v.color.rgb, texel.a * v.color.a);
}
