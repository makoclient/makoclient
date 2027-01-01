struct Screen {
    size: vec2<f32>,
    // Seconds of the 1.8.9 glint's clock.
    glint_time: f32,
    pad: f32,
    // Where the 1.21.11 glint samples at the corner of the item atlas, in tiles, and how far that moves for a tile
    // to the right and a tile down.
    item_glint: vec2<f32>,
    pad_too: vec2<f32>,
    item_glint_sides: vec4<f32>,
};

@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var glyphs: texture_2d<f32>;
@group(0) @binding(2) var glyph_sampler: sampler;
@group(0) @binding(3) var gui: texture_2d<f32>;
@group(0) @binding(4) var backdrop: texture_2d<f32>;
@group(0) @binding(5) var linear_sampler: sampler;
@group(0) @binding(6) var theme: texture_2d<f32>;
@group(0) @binding(7) var icons: texture_2d<f32>;
@group(0) @binding(8) var glint: texture_2d<f32>;
@group(0) @binding(9) var repeat_sampler: sampler;
@group(0) @binding(10) var capes: texture_2d<f32>;
@group(0) @binding(11) var cells: texture_2d<f32>;
@group(0) @binding(12) var large_icons: texture_2d<f32>;
@group(0) @binding(13) var fine: texture_2d<f32>;
// The same texture as `glyphs`: OpenGL can read a binding through one sampler only.
@group(0) @binding(14) var smooth_glyphs: texture_2d<f32>;
@group(0) @binding(15) var color_glyphs: texture_2d<f32>;
@group(0) @binding(16) var song_cover: texture_2d<f32>;

// The same as in `ui/quad.rs`.
const FLAT: u32 = 0u;
const TEXT: u32 = 1u;
const SPRITE: u32 = 2u;
const SHAPE: u32 = 3u;
const ICON: u32 = 4u;
const SMOOTH_TEXT: u32 = 5u;
const THEME: u32 = 6u;
const CAPE: u32 = 7u;
const BLUR: u32 = 8u;
const SOFT: u32 = 9u;
const GLINT: u32 = 10u;
const ICON_GLINT: u32 = 11u;
const COLOR_TEXT: u32 = 12u;
const COVER: u32 = 13u;
const KIND: u32 = 255u;
const ROUND: u32 = 256u;
const FREE: u32 = 512u;
const TURNED: u32 = 1024u;
const CLIPPED: u32 = 2048u;
const GRADIENT: u32 = 4096u;
const SHAPE_PAD: f32 = 1.0;
const MASK_STEPS: f32 = 8.0;
const GLINT_STEPS: f32 = 8192.0;

// The rows of the GUI sheet lie in three textures, see `GUI_PARTS` in `ui.rs`.
const GUI_SIZE: vec2<f32> = vec2<f32>(1024.0, 2304.0);
const CELLS_SIZE: vec2<f32> = vec2<f32>(1024.0, 1024.0);
const LARGE_ICONS_SIZE: vec2<f32> = vec2<f32>(1024.0, 1792.0);
const CELLS_TOP: f32 = 2048.0;
const SKULLS_TOP: f32 = 3072.0;
const LARGE_ICONS_TOP: f32 = 3328.0;
// Below the sheet: the finer pictures of a resource pack, see `ui/pictures.rs`.
const FINE_TOP: f32 = 5120.0;
const GLINT_TEXELS_PER_TILE: f32 = 64.0;

struct QuadIn {
    @builtin(vertex_index) vertex: u32,
    @location(0) rect: vec4<f32>,
    @location(1) words: vec4<u32>,
    @location(2) extra: vec2<u32>,
    @location(3) color: vec4<f32>,
    @location(4) bounds: vec4<u32>,
    @location(5) kind: u32,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    // What the picture samples, then the place inside the shape (pixels from its middle) or the glint (tiles).
    @location(0) uv_local: vec4<f32>,
    // The colour; for a glint what its second mask samples.
    @location(1) color: vec4<f32>,
    // Half width, half height, corner radius and edge of a shape; for a glint its tint.
    @location(2) @interpolate(flat) shape: vec4<f32>,
    // The kind and flags, then the clip pixels of a turned quad: the first inside, the first past it.
    @location(3) @interpolate(flat) limits: vec3<u32>,
};

/// The point `at` (0 to 1 both ways) of a rectangle; exactly its corners at 0 and 1.
fn between(rect: vec4<f32>, at: vec2<f32>) -> vec2<f32> {
    return rect.xy * (vec2<f32>(1.0, 1.0) - at) + rect.zw * at;
}

fn halves(word: u32) -> vec2<u32> {
    return vec2<u32>(word & 0xffffu, word >> 16u);
}

fn mask_texel(corner: u32, size: u32, at: vec2<f32>) -> vec2<f32> {
    return (vec2<f32>(halves(corner)) + vec2<f32>(halves(size)) * at) / MASK_STEPS;
}

@vertex
fn vs_main(q: QuadIn) -> VertexOut {
    let kind = q.kind & KIND;
    let values = bitcast<vec4<f32>>(q.words);
    // A strip: top right, top left, bottom right, bottom left.
    let right = (q.vertex & 1u) == 0u;
    let below = q.vertex > 1u;
    var at = vec2<f32>(select(0.0, 1.0, right), select(0.0, 1.0, below));
    var pos = between(q.rect, at);
    if ((q.kind & FREE) != 0u) {
        let side = bitcast<vec2<f32>>(q.extra) - q.rect.xy;
        pos = select(q.rect.xy, q.rect.zw, right) + side * at.y;
    } else if ((q.kind & CLIPPED) != 0u) {
        // Cut here instead of testing every pixel: the clip edges lie between pixels.
        let bounds = vec4<f32>(q.bounds);
        let cut = min(max(pos, bounds.xy), bounds.zw);
        at = select(at, (cut - q.rect.xy) / (q.rect.zw - q.rect.xy), cut != pos);
        pos = cut;
    }

    var out: VertexOut;
    let ndc = vec2<f32>(pos.x / screen.size.x * 2.0 - 1.0, 1.0 - pos.y / screen.size.y * 2.0);
    out.clip = vec4<f32>(ndc, 0.0, 1.0);
    out.color = q.color;
    out.limits = vec3<u32>(
        q.kind,
        q.bounds.x | (q.bounds.y << 16u),
        q.bounds.z | (q.bounds.w << 16u),
    );
    out.shape = values;
    if (kind == SHAPE || kind == BLUR || kind == SOFT) {
        let reach = values.xy + select(SHAPE_PAD, values.w, kind == SOFT);
        out.uv_local = vec4<f32>(0.0, 0.0, (at * 2.0 - 1.0) * reach);
        if ((q.kind & GRADIENT) != 0u) {
            let bottom = vec4<f32>(unpack2x16unorm(q.extra.x), unpack2x16unorm(q.extra.y));
            out.color = mix(q.color, bottom, at.y);
        }
        return out;
    }
    let uv = between(values, select(at, at.yx, (q.kind & TURNED) != 0u));
    var local = vec2<f32>(0.0, 0.0);
    if ((q.kind & ROUND) != 0u) {
        let half_size = (q.rect.zw - q.rect.xy) / 2.0;
        local = (at * 2.0 - 1.0) * half_size;
        // Half a pixel more, so a picture's own edge stays solid.
        let grown = half_size + select(0.5, 0.0, kind == SPRITE);
        out.shape = vec4<f32>(grown, bitcast<f32>(q.extra.x), 0.0);
    }
    if (kind == ICON_GLINT) {
        let tiles = (vec2<f32>(halves(q.extra.x)) + vec2<f32>(halves(q.extra.y)) * at) / GLINT_STEPS;
        local = screen.item_glint + screen.item_glint_sides.xy * tiles.x + screen.item_glint_sides.zw * tiles.y;
    }
    out.uv_local = vec4<f32>(uv, local);
    if (kind == GLINT) {
        out.shape = q.color;
        if ((q.kind & FREE) != 0u) {
            // A block's face masks its own glint.
            out.uv_local = vec4<f32>(uv, uv / GLINT_TEXELS_PER_TILE);
            out.color = vec4<f32>(uv, 0.0, 0.0);
        } else {
            let place = mask_texel(q.extra.x, q.extra.y, at) / GLINT_TEXELS_PER_TILE;
            out.uv_local = vec4<f32>(mask_texel(q.words.x, q.words.y, at), place);
            out.color = vec4<f32>(mask_texel(q.words.z, q.words.w, at), 0.0, 0.0);
        }
    }
    return out;
}

/// How far a pixel lies outside the shape's edge, negative inside.
fn edge_distance(v: VertexOut) -> f32 {
    let radius = v.shape.z;
    let q = abs(v.uv_local.zw) - v.shape.xy + vec2<f32>(radius, radius);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

/// The coverage of a picture's rounded corners.
fn rounding(v: VertexOut) -> f32 {
    if ((v.limits.x & ROUND) == 0u) {
        return 1.0;
    }
    return clamp(0.5 - edge_distance(v), 0.0, 1.0);
}

fn rotate(p: vec2<f32>, degrees: f32) -> vec2<f32> {
    let a = radians(degrees);
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

fn glint_color(local: vec2<f32>, tint: vec3<f32>) -> vec3<f32> {
    let t = screen.glint_time;
    let first = rotate(local, -50.0) + vec2<f32>(t / 3.0, 0.0);
    let second = rotate(local, 10.0) + vec2<f32>(-t / 4.873, 0.0);
    let a = textureSampleLevel(glint, repeat_sampler, first, 0.0).rgb * tint;
    let b = textureSampleLevel(glint, repeat_sampler, second, 0.0).rgb * tint;
    return a * a + b * b;
}

/// A texel of the GUI sheet, by its place in texels.
fn gui_texel(at: vec2<f32>) -> vec4<f32> {
    if (at.y < CELLS_TOP) {
        return textureSampleLevel(gui, glyph_sampler, at / GUI_SIZE, 0.0);
    }
    if (at.y < SKULLS_TOP) {
        let cell = vec2<f32>(at.x, at.y - CELLS_TOP);
        return textureSampleLevel(cells, glyph_sampler, cell / CELLS_SIZE, 0.0);
    }
    if (at.y < LARGE_ICONS_TOP) {
        let skull = vec2<f32>(at.x, at.y - SKULLS_TOP + CELLS_TOP);
        return textureSampleLevel(gui, glyph_sampler, skull / GUI_SIZE, 0.0);
    }
    if (at.y >= FINE_TOP) {
        let place = vec2<f32>(at.x, at.y - FINE_TOP) / vec2<f32>(textureDimensions(fine));
        return textureSampleLevel(fine, glyph_sampler, place, 0.0);
    }
    let icon = vec2<f32>(at.x, at.y - LARGE_ICONS_TOP);
    return textureSampleLevel(large_icons, glyph_sampler, icon / LARGE_ICONS_SIZE, 0.0);
}

fn covered(color: vec4<f32>, coverage: f32) -> vec4<f32> {
    let alpha = color.a * coverage;
    return vec4<f32>(color.rgb * alpha, alpha);
}

// Everything is blended over what is there with premultiplied alpha, so a pixel that shows nothing returns zero.
@fragment
fn fs_main(v: VertexOut) -> @location(0) vec4<f32> {
    let kind = v.limits.x & KIND;
    if ((v.limits.x & (FREE | CLIPPED)) == (FREE | CLIPPED)) {
        let pixel = vec2<u32>(v.clip.xy);
        if (any(pixel < halves(v.limits.y)) || any(pixel >= halves(v.limits.z))) {
            return vec4<f32>(0.0, 0.0, 0.0, 0.0);
        }
    }
    if (kind == FLAT) {
        return covered(v.color, 1.0);
    }
    if (kind == TEXT) {
        return covered(v.color, textureSampleLevel(glyphs, glyph_sampler, v.uv_local.xy, 0.0).r);
    }
    if (kind == SPRITE) {
        return covered(gui_texel(v.uv_local.xy) * v.color, rounding(v));
    }
    if (kind == SHAPE) {
        let d = edge_distance(v);
        var coverage = clamp(0.5 - d, 0.0, 1.0);
        if (v.shape.w > 0.0) {
            // An outline of this width, inside the edge.
            coverage = coverage * clamp(0.5 + d + v.shape.w, 0.0, 1.0);
        }
        return covered(v.color, coverage);
    }
    if (kind == ICON) {
        let texel = textureSampleLevel(icons, glyph_sampler, v.uv_local.xy, 0.0);
        return covered(texel * v.color, rounding(v));
    }
    if (kind == SMOOTH_TEXT) {
        return covered(v.color, textureSampleLevel(smooth_glyphs, linear_sampler, v.uv_local.xy, 0.0).r);
    }
    if (kind == COLOR_TEXT) {
        return covered(textureSampleLevel(color_glyphs, glyph_sampler, v.uv_local.xy, 0.0) * v.color, 1.0);
    }
    if (kind == THEME) {
        let texel = textureSampleLevel(theme, linear_sampler, v.uv_local.xy, 0.0);
        return covered(texel * v.color, rounding(v));
    }
    if (kind == COVER) {
        let texel = textureSampleLevel(song_cover, linear_sampler, v.uv_local.xy, 0.0);
        return covered(texel * v.color, rounding(v));
    }
    if (kind == CAPE) {
        return covered(textureSampleLevel(capes, linear_sampler, v.uv_local.xy, 0.0) * v.color, 1.0);
    }
    if (kind == BLUR) {
        let world = textureSampleLevel(backdrop, linear_sampler, v.clip.xy / screen.size, 0.0).rgb;
        let tinted = mix(world, v.color.rgb, v.color.a);
        return covered(vec4<f32>(tinted, 1.0), clamp(0.5 - edge_distance(v), 0.0, 1.0));
    }
    if (kind == SOFT) {
        return covered(v.color, 1.0 - smoothstep(0.0, v.shape.w, edge_distance(v)));
    }
    if (kind == GLINT) {
        // Either picture of a two-layer item.
        let mask = max(gui_texel(v.uv_local.xy).a, gui_texel(v.color.xy).a);
        if (mask < 0.1) {
            return vec4<f32>(0.0, 0.0, 0.0, 0.0);
        }
        return vec4<f32>(glint_color(v.uv_local.zw, v.shape.rgb), 0.0);
    }
    // The glint over a 1.21.11 icon, masked by the icon's own alpha: the quad's colour is the Glint Strength, and the
    // product of the texel with itself is added to the icon.
    if (textureSampleLevel(icons, glyph_sampler, v.uv_local.xy, 0.0).a < 0.1) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let shine = textureSampleLevel(glint, repeat_sampler, v.uv_local.zw, 0.0).rgb * v.color.rgb;
    return vec4<f32>(shine * shine, 0.0);
}
