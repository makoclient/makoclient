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
    @builtin(position) clip: vec4<f32>,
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

// One box, `BoxInstance` in entities.rs.
struct BoxIn {
    @location(0) p0: vec3<f32>,
    @location(1) p1: vec3<f32>,
    @location(2) p2: vec3<f32>,
    @location(3) p3: vec3<f32>,
    @location(4) p4: vec3<f32>,
    @location(5) p5: vec3<f32>,
    @location(6) p6: vec3<f32>,
    @location(7) p7: vec3<f32>,
    // Places across the sheet 0 to 3.
    @location(8) u_low: vec4<f32>,
    // Places across 4 and 5, then the first two lines down.
    @location(9) u_high_v: vec4<f32>,
    // The third line down, extra, the lamp's blue.
    @location(10) v_extra_lamp: vec4<f32>,
    @location(11) light_low: vec4<f32>,
    // Lights 4 and 5, the lamp's red and green.
    @location(12) light_high_lamp: vec4<f32>,
    @location(13) color: vec4<f32>,
    @location(14) mirror: f32,
};

// The corners of the six faces, `FACE_POINTS`.
const FACE_POINTS: array<u32, 24> = array<u32, 24>(
    0u, 1u, 3u, 2u,
    5u, 4u, 6u, 7u,
    4u, 0u, 2u, 6u,
    1u, 5u, 7u, 3u,
    4u, 5u, 1u, 0u,
    2u, 3u, 7u, 6u,
);
// Which of the six places across the sheet are the left and right side of each face.
const FACE_SIDES: array<vec2<u32>, 6> = array<vec2<u32>, 6>(
    vec2<u32>(1u, 2u),
    vec2<u32>(4u, 5u),
    vec2<u32>(0u, 1u),
    vec2<u32>(2u, 4u),
    vec2<u32>(1u, 2u),
    vec2<u32>(2u, 3u),
);

@vertex
fn vs_box(@builtin(vertex_index) index: u32, b: BoxIn) -> VertexOut {
    let face = index / 4u;
    let corner = index % 4u;
    var points = array<vec3<f32>, 8>(b.p0, b.p1, b.p2, b.p3, b.p4, b.p5, b.p6, b.p7);
    var across = array<f32, 6>(
        b.u_low.x, b.u_low.y, b.u_low.z, b.u_low.w, b.u_high_v.x, b.u_high_v.y,
    );
    var lights = array<f32, 6>(
        b.light_low.x, b.light_low.y, b.light_low.z, b.light_low.w,
        b.light_high_lamp.x, b.light_high_lamp.y,
    );
    var face_points = FACE_POINTS;
    var face_sides = FACE_SIDES;
    let mirrored = b.mirror > 0.5;
    // A mirrored box swaps its two side faces and turns every face round.
    var sides = face_sides[face];
    if mirrored && (face == 2u || face == 3u) {
        sides = face_sides[5u - face];
    }
    let right = (corner == 1u || corner == 2u) != mirrored;
    let u = across[select(sides.x, sides.y, right)];
    var v: f32;
    if face < 4u {
        v = select(b.u_high_v.w, b.v_extra_lamp.x, corner >= 2u);
    } else {
        v = select(b.u_high_v.z, b.u_high_v.w, corner >= 2u);
    }
    let lamp = vec3<f32>(b.light_high_lamp.z, b.light_high_lamp.w, b.v_extra_lamp.w);
    let lit = min(b.color.rgb * lights[face], vec3<f32>(1.0)) * lamp;
    return placed(
        points[face_points[index]],
        vec2<f32>(u, v),
        vec4<f32>(lit, b.color.a),
        b.v_extra_lamp.yz,
    );
}

@fragment
fn fs_main(v: VertexOut) -> @location(0) vec4<f32> {
    let texel = textureSample(sheet, sheet_sampler, v.uv);
    let base = select(vec4<f32>(1.0, 1.0, 1.0, 1.0), texel, v.extra.x > 0.5);
    if (base.a * v.color.a < 0.1) {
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
    let f = fog_factor(length(v.rel));
    return vec4<f32>(mix(shaded, fog.color_end.rgb, f), base.a * v.color.a);
}

const SHEET_SIZE: vec2<f32> = vec2<f32>(2048.0, 8064.0);
const GLINT_ORIGIN: vec2<f32> = vec2<f32>(0.0, 3904.0);

fn glint_rotate(p: vec2<f32>, degrees: f32) -> vec2<f32> {
    let a = radians(degrees);
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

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
    let base = textureSample(sheet, sheet_sampler, v.extra);
    let worn = v.color.a < 0.75;
    let turn = select(vec2<f32>(-50.0, 10.0), vec2<f32>(30.0, -30.0), worn);
    let size = select(1.0, 1.0 / 3.0, worn);
    var scroll = frame.glint;
    if worn {
        scroll = frame.worn_glint;
    }
    let first = glint_rotate(v.uv, turn.x) * size + scroll.xy;
    let second = glint_rotate(v.uv, turn.y) * size + scroll.zw;
    let a = glint_layer(first, v.color.rgb);
    let b = glint_layer(second, v.color.rgb);
    if (base.a < 0.1) {
        discard;
    }
    let f = fog_factor(length(v.rel));
    return vec4<f32>((a + b) * (1.0 - f), 1.0);
}

const EMISSIVE_CELL: vec2<f32> = vec2<f32>(64.0, 32.0);

@fragment
fn fs_emissive(v: VertexOut) -> @location(0) vec4<f32> {
    let cell = fract(v.uv / EMISSIVE_CELL) * EMISSIVE_CELL;
    let texel = textureSample(sheet, sheet_sampler, (v.extra + cell) / SHEET_SIZE);
    if (texel.a < 0.1) {
        discard;
    }
    let f = clamp(
        (length(v.rel) - fog.eye_start.w) / (fog.color_end.w - fog.eye_start.w),
        0.0,
        1.0,
    );
    return vec4<f32>(texel.rgb * v.color.rgb * (1.0 - f), 1.0);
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
