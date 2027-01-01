struct Frame {
    view_proj: mat4x4<f32>,
    light: vec4<f32>,
    extra: vec4<f32>,
    origin: vec4<i32>,
    eye: vec4<f32>,
    /// The clock of the section fades and how long one takes, both in its steps.
    fade: vec4<f32>,
};

struct Statics {
    tiles: array<vec4<f32>, 4096>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read> statics: Statics;
@group(0) @binding(3) var atlas_sampler: sampler;
@group(0) @binding(4) var<storage, read> origins: array<vec4<i32>>;

struct Fog {
    color_end: vec4<f32>,
    eye_start: vec4<f32>,
    hit: vec4<f32>,
    edge: vec4<f32>,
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

// 1.21.11 has two fogs, the air's (or water's) by distance and the one that hides the edge of the
// loaded world, and draws the thicker. `fog.edge` holds the second one; 1.8.9 leaves it at zero.
// It measures both at the corners of a face, like the real client: `rel` then carries how thick they
// are there, and the way from the eye on 1.8.9.
fn fog_at(rel: vec3<f32>) -> f32 {
    if fog.edge.z < 0.5 {
        return fog_factor(length(rel));
    }
    return clamp(max(rel.x, rel.y), 0.0, 1.0);
}

fn corner_fog(rel: vec3<f32>) -> vec3<f32> {
    if fog.edge.z < 0.5 {
        return rel;
    }
    let across = max(length(rel.xz), abs(rel.y));
    return vec3<f32>(
        (length(rel) - fog.eye_start.w) / (fog.color_end.w - fog.eye_start.w),
        (across - fog.edge.x) / (fog.edge.y - fog.edge.x),
        0.0,
    );
}

/// A section that has just come into view turns from the fog's colour into its own.
fn faded(rgb: vec3<f32>, shown: f32) -> vec3<f32> {
    return mix(fog.color_end.rgb, rgb, shown);
}

fn apply_fog(rgb: vec3<f32>, rel: vec3<f32>) -> vec3<f32> {
    return mix(rgb, fog.color_end.rgb, fog_at(rel));
}

// Flags in the top byte of `VertexOutput::tint`.
const OVERLAID: u32 = 0x1000000u;
const ONE_SIDED: u32 = 0x2000000u;

fn palette_tint(base: u32, index: u32) -> u32 {
    return palettes[base + index] & 0xFFFFFFu;
}

fn tint_rgb(tint: u32) -> vec3<f32> {
    return unpack4x8unorm(tint).zyx;
}

struct VertexInput {
    @location(0) packed: vec3<u32>,
    @location(1) section: u32,
};

struct VertexOutput {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv0: vec2<f32>,
    @location(1) uv1: vec2<f32>,
    // The light, times the tint on every face but an overlaid one.
    @location(2) shade: vec3<f32>,
    @location(3) rel: vec3<f32>,
    // The palette colour, and the flags above.
    @location(4) @interpolate(flat) tint: u32,
};

/// What the terrain shaders of both versions make of a vertex. A section of 1.8.9 never fades in,
/// so only the 1.21.11 stages read `shown`.
struct TerrainCorner {
    clip: vec4<f32>,
    uv0: vec2<f32>,
    uv1: vec2<f32>,
    shade: vec3<f32>,
    tint: vec3<f32>,
    packed_tint: u32,
    rel: vec3<f32>,
    shown: f32,
    overlaid: bool,
    model: bool,
};

// What each fragment stage reads of `VertexOutput`. The outputs a stage leaves out are dropped, with the
// work behind them.
struct OpaqueInput {
    @location(0) uv0: vec2<f32>,
    @location(1) uv1: vec2<f32>,
    @location(2) shade: vec3<f32>,
    @location(3) rel: vec3<f32>,
    @location(4) @interpolate(flat) tint: u32,
};

struct CutoutInput {
    @location(0) uv0: vec2<f32>,
    @location(2) shade: vec3<f32>,
    @location(3) rel: vec3<f32>,
    @location(4) @interpolate(flat) tint: u32,
};

struct TranslucentInput {
    @location(0) uv0: vec2<f32>,
    @location(2) shade: vec3<f32>,
    @location(3) rel: vec3<f32>,
};

// The corners of the unit square run (0, 0), (0, 1), (1, 1), (1, 0), so a quarter turn moves each
// one place on. Top faces start one place later and bottom faces run the other way.
fn corner_uv(face: u32, corner: u32, rotation: u32) -> vec2<f32> {
    let start = select(select(corner, corner + 1u, face == 0u), 4u - corner, face == 1u);
    let place = start + rotation;
    return vec2<f32>(f32((place >> 1u) & 1u), f32(((place + 1u) >> 1u) & 1u));
}

/// The shade of a block entity's face under the two lamps of the entity pass. The Nether's second
/// lamp shines from below: faces that look up or down get 0.885 there, the sides stay (tops are
/// 0.87 to 0.89 of the overworld's on real frames, run 52142095607).
fn entity_lamps(shade: f32) -> f32 {
    let level = shade > 0.97 || shade < 0.43;
    return select(shade, 0.885, frame.extra.x < -0.5 && level);
}

fn face_shade(face: u32) -> f32 {
    // Block entities bring the shade of their own lamps, see `entity_lamps`.
    if face == 7u {
        return 1.0;
    }
    if face >= 2u && face <= 5u {
        return select(0.6, 0.8, face < 4u);
    }
    // The 1.21.11 Nether lights the top and the bottom of blocks alike.
    if frame.extra.x < -0.5 {
        return 0.9;
    }
    return select(1.0, 0.5, face == 1u);
}

// `level` is the light level's share of the full 15.
fn level_brightness(level: f32) -> f32 {
    let b = saturate(level);
    let ambient = frame.light.z;
    return (b / (4.0 - 3.0 * b)) * (1.0 - ambient) + ambient;
}

fn light_curve(level: f32) -> f32 {
    let b = saturate(level);
    return b / (4.0 - 3.0 * b);
}

/// The 1.21.11 light map, measured level by level on the real client (`1.21.11-light-map`): sky and
/// block light add up, the ambient light of the dimension takes its share, and night vision and the
/// brightness option lift all three channels by the factor of the largest one.
fn modern_lightmap(sky: f32, block: f32, flicker: f32) -> vec3<f32> {
    let blue = floor(frame.light.x / 4096.0);
    let green = frame.light.x - blue * 4096.0;
    let sky_color = vec3<f32>(frame.extra.w - 1.0, green / 2047.5, blue / 2047.5);
    let b = light_curve(block) * (flicker * 0.1 + 1.5);
    let torch = vec3<f32>(b, b * ((b * 0.6 + 0.4) * 0.6 + 0.4), b * (b * b * 0.6 + 0.4));
    let ambient = select(vec3<f32>(1.0), vec3<f32>(1.001, 1.132, 1.012), frame.extra.x > 0.5);
    // Below zero the lane carries the dimming of Darkness, which only a dimension without ambient
    // light has (`1.21.11-dimension-vision2`).
    var c = mix(torch + light_curve(sky) * sky_color, ambient, max(frame.light.z, 0.0));
    // A boss bar takes its share before the light is cut at full (`BOSS_LIGHT` in daylight.rs).
    c = (c * 0.96 + 0.03) * mix(vec3<f32>(1.0), vec3<f32>(0.7, 0.6, 0.6), bitcast<f32>(frame.origin.w));
    c = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    c = mix(c, c / max(c.r, max(c.g, c.b)), frame.extra.y);
    c = max(c + min(frame.light.z, 0.0), vec3<f32>(0.0));
    let peak = max(c.r, max(c.g, c.b));
    if peak <= 0.0 {
        return vec3<f32>(0.0);
    }
    let dark = 1.0 - peak;
    c = mix(c, c * (1.0 - dark * dark * dark * dark) / peak, frame.light.y);
    return clamp(c * 0.96 + 0.03, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn lightmap(sky: f32, block: f32) -> vec3<f32> {
    if frame.extra.w > 0.0 {
        return modern_lightmap(sky, block, frame.light.w);
    }
    let sun = frame.light.x;
    let s = level_brightness(sky) * (sun * 0.95 + 0.05);
    let dusk = sun * 0.65 + 0.35;
    let b = level_brightness(block) * (frame.light.w * 0.1 + 1.5);
    let warm = vec3<f32>(b, b * ((b * 0.6 + 0.4) * 0.6 + 0.4), b * (b * b * 0.6 + 0.4));
    var c = (vec3<f32>(s * dusk, s * dusk, s) + warm) * 0.96 + 0.03;
    // 1.8.9 night vision scales the sum by its largest channel before anything is cut to 1
    // (measured on the real client).
    if frame.extra.x > 0.5 {
        c = saturate(vec3<f32>(0.22, 0.28, 0.25) + saturate(c) * 0.75);
    }
    if frame.extra.y > 0.0 {
        let peak = max(c.r, max(c.g, c.b));
        c = mix(c, c / peak, frame.extra.y);
    }
    c = saturate(c);
    let inv = 1.0 - c;
    let square = inv * inv;
    c = mix(c, 1.0 - square * square, frame.light.y);
    return saturate(c * 0.96 + 0.03);
}

fn terrain_vertex(in: VertexInput) -> TerrainCorner {
    let w0 = in.packed.x;
    let w1 = in.packed.y;
    let w2 = in.packed.z;
    let face = (w0 >> 29u) & 7u;
    let model = face == 7u;
    let sky = f32(w2 & 0xFFu) * (1.0 / 240.0);
    let block = f32((w2 >> 8u) & 0xFFu) * (1.0 / 240.0);
    // Terrain faces count 0.2 per occluding corner cell, model vertices carry tenths (bilinear mix).
    var steps = (w2 >> 16u) & 7u;
    // 1.21.11 model vertices: four occluders are 0.8, which the three bits carry as 7.
    if model && steps == 7u && frame.extra.w > 0.0 {
        steps = 8u;
    }
    let occlusion = 1.0 - select(0.2, 0.1, model) * f32(steps);
    let tint_top = (w2 >> 31u) << 6u;

    let whole = vec3<f32>(
        f32(w0 & 0x1FFu),
        f32((w0 >> 9u) & 0x1FFu),
        f32((w0 >> 18u) & 0x1FFu),
    );
    // Only model vertices have these bits, the others leave them zero.
    let fraction = vec3<f32>(
        f32((w2 >> 19u) & 7u),
        f32((w2 >> 22u) & 7u),
        f32((w2 >> 25u) & 7u),
    ) * 0.125;
    // Cross quads carry one extra block on x and z, which leaves room for their random offset.
    let cross_bias = select(vec3<f32>(0.0), vec3<f32>(16.0, 0.0, 16.0), face == 6u);
    let bias = select(cross_bias, vec3<f32>(16.0), model);
    let local = (whole + fraction - bias) * (1.0 / 16.0);

    let tile = w1 & 0xFFFu;
    var overlay_tile = 0u;
    var tint_index: u32;
    var cuv: vec2<f32>;
    var shade_face = face;
    var entity_shade = 1.0;
    if model {
        tint_index = ((w1 >> 26u) & 0xFu) | (((w1 >> 30u) & 3u) << 4u) | tint_top;
        cuv = vec2<f32>(f32((w1 >> 12u) & 0x7Fu), f32((w1 >> 19u) & 0x7Fu)) * (1.0 / 64.0);
        shade_face = (w2 >> 28u) & 7u;
        if shade_face == 7u {
            entity_shade = entity_lamps(f32(tint_index) / 63.0);
            tint_index = 0u;
        }
    } else {
        overlay_tile = (w1 >> 12u) & 0xFFFu;
        tint_index = ((w1 >> 24u) & 0xFu) | (((w1 >> 30u) & 3u) << 4u) | tint_top;
        cuv = corner_uv(face, (w0 >> 27u) & 3u, (w1 >> 28u) & 3u);
    }
    let r0 = statics.tiles[tile];
    let r1 = statics.tiles[overlay_tile];

    var out: TerrainCorner;
    let section = origins[in.section];
    let world = vec3<f32>(section.xyz - frame.origin.xyz) + local;
    out.clip = frame.view_proj * vec4<f32>(world, 1.0);
    out.rel = corner_fog(world - frame.eye.xyz);
    out.uv0 = mix(r0.xy, r0.zw, cuv);
    out.uv1 = mix(r1.xy, r1.zw, cuv);
    out.shade = lightmap(sky, block) * (occlusion * face_shade(shade_face) * entity_shade);
    // The palette's place, and over it when a new section came into view (0: long ago).
    let lane = bitcast<u32>(section.w);
    let stamp = lane >> 24u;
    out.packed_tint = palette_tint(lane & 0xFFFFFFu, tint_index);
    out.tint = tint_rgb(out.packed_tint);
    out.shown = 1.0;
    if stamp > 0u {
        let age = (frame.fade.x - f32(stamp - 1u) + 255.0) % 255.0;
        out.shown = clamp(age / frame.fade.y, 0.0, 1.0);
    }
    out.overlaid = overlay_tile != 0u;
    out.model = model;
    return out;
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    let corner = terrain_vertex(in);
    var out: VertexOutput;
    out.clip = corner.clip;
    out.uv0 = corner.uv0;
    out.uv1 = corner.uv1;
    // Only the grass block's sides carry an overlay, and only the overlay takes their tint.
    out.shade = select(corner.shade * corner.tint, corner.shade, corner.overlaid);
    out.rel = corner.rel;
    // Model quads are one-sided like the vanilla block models: the back is culled.
    out.tint = corner.packed_tint | select(0u, OVERLAID, corner.overlaid)
        | select(0u, ONE_SIDED, corner.model);
    return out;
}

@fragment
fn fs_opaque(in: OpaqueInput) -> @location(0) vec4<f32> {
    var rgb = atlas_sample(in.uv0).rgb;
    // Derivatives are taken here, in uniform control flow, so the branch can sample with them.
    let dx = dpdx(in.uv1);
    let dy = dpdy(in.uv1);
    if (in.tint & OVERLAID) != 0u {
        let over = atlas_grad(in.uv1, dx, dy);
        rgb = mix(rgb, over.rgb * tint_rgb(in.tint), over.a);
    }
    return vec4<f32>(apply_fog(rgb * in.shade, in.rel), 1.0);
}

@fragment
fn fs_cutout(in: CutoutInput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if !front && (in.tint & ONE_SIDED) != 0u {
        discard;
    }
    let c = atlas_sample(in.uv0);
    if c.a < 0.1 {
        discard;
    }
    return vec4<f32>(apply_fog(c.rgb * in.shade, in.rel), 1.0);
}

@fragment
fn fs_translucent(in: TranslucentInput) -> @location(0) vec4<f32> {
    let c = atlas_sample(in.uv0);
    return vec4<f32>(apply_fog(c.rgb * in.shade, in.rel), c.a);
}
