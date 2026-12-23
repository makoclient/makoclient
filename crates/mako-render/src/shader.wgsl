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
@group(0) @binding(7) var light_texture: texture_2d<f32>;
@group(0) @binding(8) var light_sampler: sampler;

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
    // Hides back faces, alpha limit, mip bias, and the sum of both u edges for back faces that show
    // the texture unmirrored (0 for the others).
    @location(6) @interpolate(flat) cutout: vec4<f32>,
    // Block and sky light of 1.8.9, where the fragment looks up the light colour; -1 in 1.21.11.
    @location(7) light: vec2<f32>,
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
    // The 1.21.11 Nether lights the top and the bottom of blocks alike.
    if frame.extra.x < -0.5 && face != 2u && face != 3u && face != 4u && face != 5u {
        return 0.9;
    }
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

// See model_position.rs.
const FIRST_GAP_CODE: u32 = 2432u;

fn model_position(code: vec3<u32>) -> vec3<f32> {
    let steps = (vec3<f32>(code) - 128.0) * (1.0 / 128.0);
    let gap = code - vec3<u32>(FIRST_GAP_CODE);
    let kind = gap & vec3<u32>(3u);
    let wide = (kind == vec3<u32>(0u)) | (kind == vec3<u32>(3u));
    let size = select(vec3<f32>(0.005 / 16.0), vec3<f32>(0.01 / 16.0), wide);
    let near = vec3<f32>(gap >> vec3<u32>(2u)) + select(-size, size, kind < vec3<u32>(2u));
    return select(steps, near, code >= vec3<u32>(FIRST_GAP_CODE));
}

fn level_brightness(level: f32) -> f32 {
    let b = clamp(level, 0.0, 15.0) / 15.0;
    let ambient = frame.light.z;
    return (b / (4.0 - 3.0 * b)) * (1.0 - ambient) + ambient;
}

fn lightmap(sky: f32, block: f32) -> vec3<f32> {
    let sun = frame.light.x;
    let modern = frame.extra.w > 0.0;
    let time = sun * 0.95 + 0.05;
    // The 1.21.11 lightmap scales the sky level per channel with the weather before the curve.
    let s = level_brightness(select(sky, sky * frame.eye.w, modern)) * time;
    let b = level_brightness(block) * (frame.light.w * 0.1 + 1.5);
    let s_rg = select(s * (sun * 0.65 + 0.35), level_brightness(sky * frame.extra.w) * time * (sun * 0.65 + 0.35), modern);
    var warm = vec3<f32>(b, b * ((b * 0.6 + 0.4) * 0.6 + 0.4), b * (b * b * 0.6 + 0.4));
    if modern {
        // The 1.21.11 torch tint measured on the real client: orange at low levels (green 0.65,
        // blue 0.41 minus 0.14 per unit of the red), turning whiter from about level 10.
        warm = vec3<f32>(b, b * max(0.52 + 0.43 * b, 0.65), b * max(0.41 - 0.14 * b, 0.2 + 0.51 * b));
    }
    var c = (vec3<f32>(s_rg, s_rg, s) + warm) * 0.96 + 0.03;
    // 1.8.9 night vision scales the sum by its largest channel before anything is cut to 1
    // (measured on the real client); 1.21.11 cuts first.
    if frame.extra.w > 0.0 {
        c = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if frame.extra.x > 0.5 {
        c = clamp(vec3<f32>(0.22, 0.28, 0.25) + clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)) * 0.75, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if frame.extra.y > 0.0 {
        let peak = max(c.r, max(c.g, c.b));
        c = mix(c, c / peak, frame.extra.y);
    }
    c = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let inv = vec3<f32>(1.0) - c;
    let boosted = vec3<f32>(1.0) - inv * inv * inv * inv;
    c = mix(c, boosted, frame.light.y);
    return clamp(c * 0.96 + 0.03, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn liquid_inset(face: u32) -> vec3<f32> {
    switch face {
        case 2u: {
            return vec3<f32>(0.0, 0.0, 0.001);
        }
        case 3u: {
            return vec3<f32>(0.0, 0.0, -0.001);
        }
        case 4u: {
            return vec3<f32>(-0.001, 0.0, 0.0);
        }
        case 5u: {
            return vec3<f32>(0.001, 0.0, 0.0);
        }
        default: {
            return vec3<f32>(0.0);
        }
    }
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    return placed(in.packed, in.section, vec3<f32>(0.0));
}

struct MovingInput {
    @location(0) packed: vec3<u32>,
    @location(1) section: u32,
    @location(2) shift: vec3<f32>,
};

// Like entities, moving blocks keep fainter texels than terrain, use mip levels and show their back faces.
@vertex
fn vs_moving(in: MovingInput) -> VertexOutput {
    var out = placed(in.packed, in.section, in.shift);
    out.cutout = vec4<f32>(0.0, 0.1, 0.0, out.cutout.w);
    return out;
}

fn placed(packed: vec3<u32>, section_slot: u32, shift: vec3<f32>) -> VertexOutput {
    let w0 = packed.x;
    let w1 = packed.y;
    let w2 = packed.z;
    let face = (w0 >> 29u) & 7u;
    let sky = f32(w2 & 0xFFu) * (1.0 / 16.0);
    let block = f32((w2 >> 8u) & 0xFFu) * (1.0 / 16.0);
    // Terrain faces count 0.2 per occluding corner cell. Model vertices have two more bits: 1/40 steps in
    // 1.21.11, while 1.8.9 joins them with the face bits to the finished brightness.
    let shadow = (w2 >> 16u) & 7u;
    let model_shadow = shadow | (((w0 >> 27u) & 3u) << 3u);
    let modern = frame.extra.w > 0.0;
    // Four occluders are 32 steps in 1.21.11, which the five bits carry as 31.
    let steps = select(model_shadow, 32u, modern && model_shadow == 31u);
    let occlusion = 1.0 - select(0.2 * f32(shadow), 0.025 * f32(steps), face == 7u);
    let tint_top = (w2 >> 31u) << 6u;
    let fraction = vec3<f32>(
        f32((w2 >> 19u) & 7u),
        f32((w2 >> 22u) & 7u),
        f32((w2 >> 25u) & 7u),
    ) * 0.125;

    var local: vec3<f32>;
    var tile: u32;
    var overlay_tile: u32 = 0u;
    var tint_index: u32;
    var cuv: vec2<f32>;
    var shade_face: u32 = face;
    if face == 7u {
        local = model_position(vec3<u32>(
            ((w0 & 0x1FFu) << 3u) | ((w2 >> 19u) & 7u),
            (((w0 >> 9u) & 0x1FFu) << 3u) | ((w2 >> 22u) & 7u),
            (((w0 >> 18u) & 0x1FFu) << 3u) | ((w2 >> 25u) & 7u),
        ));
        tile = w1 & 0xFFFu;
        tint_index = ((w1 >> 26u) & 0xFu) | (((w1 >> 30u) & 3u) << 4u) | tint_top;
        cuv = vec2<f32>(f32((w1 >> 12u) & 0x7Fu), f32((w1 >> 19u) & 0x7Fu)) * (1.0 / 64.0);
        shade_face = (w2 >> 28u) & 7u;
    } else {
        // Cross quads carry one extra block, which leaves room for their random offset.
        let bias = select(0.0, 16.0, face == 6u);
        local = (vec3<f32>(
            f32(w0 & 0x1FFu),
            f32((w0 >> 9u) & 0x1FFu),
            f32((w0 >> 18u) & 0x1FFu),
        ) + fraction - vec3<f32>(bias)) * (1.0 / 16.0);
        let corner = (w0 >> 27u) & 3u;
        tile = w1 & 0xFFFu;
        overlay_tile = (w1 >> 12u) & 0xFFFu;
        tint_index = ((w1 >> 24u) & 0xFu) | (((w1 >> 30u) & 3u) << 4u) | tint_top;
        let rotation = (w1 >> 28u) & 3u;
        let free_uv = (w2 & 0x10000000u) != 0u;
        if !modern {
            tint_index |= select((w2 >> 29u) & 3u, corner, free_uv) << 7u;
        }
        cuv = rotate_uv(corner_uv(face, corner), rotation);
        if face == 6u && !free_uv {
            // Plants: the last position bits, see pack_plant.
            let rest = vec3<u32>(overlay_tile, overlay_tile >> 4u, overlay_tile >> 8u) & vec3<u32>(15u);
            local += vec3<f32>(rest) * (1.0 / 2048.0);
            overlay_tile = 0u;
        }
        if free_uv {
            // Liquids: free texture coordinates, and sides that lie a hair inside the block.
            overlay_tile = 0u;
            let v = ((w1 >> 20u) & 0xFu) | (rotation << 4u) | (((w2 >> 29u) & 3u) << 6u);
            cuv = vec2<f32>(f32((w1 >> 12u) & 0xFFu), f32(v)) * (1.0 / 256.0);
            local += liquid_inset(face);
        }
    }
    let r0 = statics.tiles[tile];
    let r1 = statics.tiles[overlay_tile];

    var out: VertexOutput;
    let section = origins[section_slot];
    let world = vec3<f32>(section.xyz - frame.origin.xyz) + local + shift;
    out.clip = frame.view_proj * vec4<f32>(world, 1.0);
    out.rel = world - frame.eye.xyz;
    out.uv0 = mix(r0.xy, r0.zw, cuv);
    out.uv1 = mix(r1.xy, r1.zw, cuv);
    // Boss bar darkening: the terrain's light is multiplied by (0.85, 0.73, 0.73) at full strength,
    // fitted on the real client's wither frames. The amount rides in the origin's fourth lane.
    let boss = bitcast<f32>(frame.origin.w);
    let baked = f32((((w2 >> 28u) & 7u) << 5u) | model_shadow) * (1.0 / 255.0);
    let brightness = select(occlusion * face_shade(shade_face), baked, face == 7u && !modern);
    out.shade = vec3<f32>(brightness);
    out.light = vec2<f32>(block, sky);
    if modern {
        out.shade *= lightmap(sky, block) * mix(vec3<f32>(1.0), vec3<f32>(0.85, 0.73, 0.73), boss);
        out.light = vec2<f32>(-1.0);
    }
    out.tint = palette_tint(bitcast<u32>(section.w), tint_index);
    out.overlay = select(0.0, 1.0, overlay_tile != 0u);
    // Only crosses show their back.
    out.cutout = vec4<f32>(
        select(1.0, 0.0, face == 6u),
        select(0.5, 0.1, modern),
        select(0.0, -16.0, !modern && tile >= 2048u),
        select(0.0, r0.x + r0.z, face == 6u),
    );
    return out;
}

fn lit(shade: vec3<f32>, light: vec2<f32>) -> vec3<f32> {
    if light.x < 0.0 {
        return shade;
    }
    let uv = (light + 0.5) * (1.0 / 16.0);
    return shade * textureSampleLevel(light_texture, light_sampler, uv, 0.0).rgb;
}

fn surface(base: vec4<f32>, uv1: vec2<f32>, tint: vec3<f32>, overlay: f32, shade: vec3<f32>) -> vec4<f32> {
    // Only grass block sides carry an overlay; skip the second atlas read for every other face.
    // Derivatives are taken here, in uniform control flow, so the branch can sample with them.
    let dx = dpdx(uv1);
    let dy = dpdy(uv1);
    if overlay == 0.0 {
        return vec4<f32>(base.rgb * tint * shade, base.a);
    }
    let over = textureSampleGrad(atlas, atlas_sampler, uv1, dx, dy);
    // The real client draws the overlay as a second quad that is cut out, not blended.
    let rgb = select(base.rgb, over.rgb * tint, over.a > 0.5);
    return vec4<f32>(rgb * shade, base.a);
}

@fragment
fn fs_opaque(in: VertexOutput) -> @location(0) vec4<f32> {
    let base = textureSample(atlas, atlas_sampler, in.uv0);
    let c = surface(base, in.uv1, in.tint, in.overlay, lit(in.shade, in.light));
    return vec4<f32>(apply_fog(c.rgb, in.rel), 1.0);
}

@fragment
fn fs_cutout(in: VertexOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return vec4<f32>(cut_out(in, front).rgb, 1.0);
}

@fragment
fn fs_moving(in: VertexOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return cut_out(in, front);
}

fn cut_out(in: VertexOutput, front: bool) -> vec4<f32> {
    if !front && in.cutout.x > 0.5 {
        discard;
    }
    let u = select(in.uv0.x, in.cutout.w - in.uv0.x, !front && in.cutout.w > 0.0);
    let base = textureSampleBias(atlas, atlas_sampler, vec2<f32>(u, in.uv0.y), in.cutout.z);
    let c = surface(base, in.uv1, in.tint, in.overlay, lit(in.shade, in.light));
    if c.a < in.cutout.y {
        discard;
    }
    return vec4<f32>(apply_fog(c.rgb, in.rel), c.a);
}

@fragment
fn fs_translucent(in: VertexOutput) -> @location(0) vec4<f32> {
    let base = textureSample(atlas, atlas_sampler, in.uv0);
    let c = surface(base, in.uv1, in.tint, in.overlay, lit(in.shade, in.light));
    return vec4<f32>(apply_fog(c.rgb, in.rel), c.a);
}
