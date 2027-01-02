// The 1.21.11 terrain, appended to shader.wgsl. Textures are read as measured on the real client
// with a striped test pack (oracle runs 52103816001 and 52105137377): near texels keep hard edges
// that blend over one screen pixel, smaller copies blend smoothly, and holes start at one half.
//
// The tile table holds the outer texel edges of each tile here. The last entry holds, as powers of
// two, the side of the atlas (x) and the smallest copy there is (y), then the Texture Filtering
// option (z): 0 None, 1 RGSS, 2 to 4 Anisotropic with 2, 4 or 8 samples.
//
// Far terrain is made of tiny faces, where every value handed to the pixel shader costs more than
// the texture reads. So the tint is part of the light, and the tile travels in two integers.

struct TerrainOutput {
    @builtin(position) clip: vec4<f32>,
    @location(0) texel: vec2<f32>,
    @location(1) light: vec3<f32>,
    @location(2) rel: vec3<f32>,
    // The corner of the tile, then its side (14 bits), the filter (3), its smallest copy (3), the
    // atlas side (4) and how far a new section has come out of the fog (8).
    @location(3) @interpolate(flat) tile: vec2<u32>,
};

@vertex
fn vs_v774(in: VertexInput) -> TerrainOutput {
    let base = terrain_vertex(in);
    let tile = vec4<u32>(statics.tiles[in.packed.y & 0xFFFu]);
    let info = vec4<u32>(statics.tiles[4095]);
    let side = tile.z - tile.x;
    // A side that is odd cannot be halved again.
    let last = min(info.y, countTrailingZeros(side));
    var out: TerrainOutput;
    out.clip = base.clip;
    out.texel = base.uv0;
    out.light = base.shade * base.tint;
    out.rel = base.rel;
    out.tile = vec2<u32>(tile.x | (tile.y << 16u), side | (info.z << 14u) | (last << 17u)
        | (info.x << 20u) | (u32(round(base.shown * 255.0)) << 24u));
    return out;
}

fn shown(packed: vec2<u32>) -> f32 {
    return f32(packed.y >> 24u) / 255.0;
}

struct Tile {
    first: vec2<f32>,
    end: vec2<f32>,
    // One texel of the atlas.
    size: f32,
};

// Reads a tile at a level between two of its copies, and never past its border.
fn tile_texel(tile: Tile, texel: vec2<f32>, level: f32) -> vec4<f32> {
    let far = ceil(level);
    let far_edge = 0.5 * exp2(far);
    let at = clamp(texel, tile.first + far_edge, tile.end - far_edge);
    // Away from the tile's border the sampler blends both copies in one read.
    if all(at == texel) || level == far {
        return atlas_level(at * tile.size, level);
    }
    let near_edge = 0.5 * far_edge;
    let near_at = clamp(texel, tile.first + near_edge, tile.end - near_edge);
    return mix(
        atlas_level(near_at * tile.size, far - 1.0),
        atlas_level(at * tile.size, far),
        level - far + 1.0,
    );
}

// The same for the reads of None and RGSS. Away from the border the second read counts for
// nothing; a branch around it would make the reads of a pixel wait for each other.
fn paired_texel(tile: Tile, texel: vec2<f32>, level: f32) -> vec4<f32> {
    let far = ceil(level);
    let far_edge = 0.5 * exp2(far);
    let at = clamp(texel, tile.first + far_edge, tile.end - far_edge);
    let whole = all(at == texel) || level == far;
    let near_edge = 0.5 * far_edge;
    let near_at = clamp(texel, tile.first + near_edge, tile.end - near_edge);
    let first_read = atlas_level(select(near_at, at, whole) * tile.size,
        select(far - 1.0, level, whole),
    );
    let far_read = atlas_level(at * tile.size, far);
    return mix(first_read, far_read, select(level - far + 1.0, 0.0, whole));
}

// A read of None and RGSS. `framed` is a constant in each fragment stage: with the outer texels
// repeated around the tile, one read at the place that fits the nearer copy is enough, as the
// farther copy finds the outer texel there too.
fn even_texel(tile: Tile, texel: vec2<f32>, level: f32, framed: bool) -> vec4<f32> {
    if framed {
        let near_edge = 0.25 * exp2(ceil(level));
        let at = clamp(texel, tile.first + near_edge, tile.end - near_edge);
        return atlas_level(at * tile.size, level);
    }
    return paired_texel(tile, texel, level);
}

// Texture Filtering "RGSS", fitted to the real client (oracle run 52304325572): four smooth reads
// at fixed places in the texture, not on the screen, from the copy between those that the two
// directions of the screen ask for.
fn four_texels(tile: Tile, texel: vec2<f32>, level: f32, framed: bool) -> vec4<f32> {
    return 0.25 * (even_texel(tile, texel + vec2<f32>(0.125, 0.375), level, framed)
        + even_texel(tile, texel + vec2<f32>(-0.125, -0.375), level, framed)
        + even_texel(tile, texel + vec2<f32>(0.375, -0.125), level, framed)
        + even_texel(tile, texel + vec2<f32>(-0.375, 0.125), level, framed));
}

// Texture Filtering "Anisotropic": reads along the longer axis of what a pixel covers, from the
// copy that fits the shorter one. The sampler would read past the tile, so the reads are done
// here.
// The places of the reads are those of the public text of EXT_texture_filter_anisotropic; they fit
// the real client (the same run) better than reads over the whole axis.
fn stretched_texel(
    tile: Tile,
    texel: vec2<f32>,
    dx: vec2<f32>,
    dy: vec2<f32>,
    most: f32,
    last: f32,
) -> vec4<f32> {
    let a = dot(dx, dx);
    let b = dot(dy, dy);
    let c = dot(dx, dy);
    let root = sqrt((a - b) * (a - b) + 4.0 * c * c);
    let long = max(0.5 * (a + b + root), 1e-12);
    let short = max(0.5 * (a + b - root), 1e-12);
    // The turn of the ellipse that a circle on the screen makes in the texture.
    var along = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), a >= b);
    if abs(c) > 1e-9 * long {
        along = normalize(vec2<f32>(c, long - a));
    }
    let axis = (dx * along.x + dy * along.y);
    let count = clamp(ceil(sqrt(long / short) - 1e-3), 1.0, most);
    let level = clamp(0.5 * log2(long) - log2(count), 0.0, last);
    var sum = vec4<f32>(0.0);
    for (var i = 1.0; i <= count; i += 1.0) {
        sum += tile_texel(tile, texel + axis * (i / (count + 1.0) - 0.5), level);
    }
    return sum / count;
}

fn block_texel(texel: vec2<f32>, packed: vec2<u32>, framed: bool) -> vec4<f32> {
    let first = vec2<f32>(vec2<u32>(packed.x & 0xFFFFu, packed.x >> 16u));
    let size = 1.0 / f32(1u << ((packed.y >> 20u) & 0xFu));
    let tile = Tile(first, first + f32(packed.y & 0x3FFFu), size);
    let filter_mode = (packed.y >> 14u) & 7u;
    let dx = dpdx(texel);
    let dy = dpdy(texel);
    let width = sqrt(max(dx * dx + dy * dy, vec2<f32>(1e-12)));
    let border = floor(texel + 0.5);
    let sharp = border + clamp((texel - border) / width, vec2<f32>(-0.5), vec2<f32>(0.5));
    let steps = vec2<f32>(dot(dx, dx), dot(dy, dy));
    let last = f32((packed.y >> 17u) & 7u);
    if !framed && filter_mode > 1u {
        return stretched_texel(tile, sharp, dx, dy, f32(1u << (filter_mode - 1u)), last);
    }
    // Near faces, most of the picture, read the texture itself.
    let longest = max(steps.x, steps.y);
    let extent = max(width.x, width.y);
    // From here to twice as far RGSS goes from the one read to the four: a pixel over one to two
    // texels, half of that when there are no smaller copies (runs 52304325572 and 52321877514).
    let start = select(1.0, 0.5, last == 0.0);
    if longest <= 1.0 && (filter_mode == 0u || extent <= start) {
        let at = clamp(sharp, tile.first + 0.5, tile.end - 0.5);
        return atlas_level(at * size, 0.0);
    }
    let level = clamp(0.5 * log2(longest), 0.0, last);
    if filter_mode == 0u || extent <= start {
        return even_texel(tile, sharp, level, framed);
    }
    let middle = clamp(0.25 * log2(max(steps.x * steps.y, 1e-12)), 0.0, last);
    let four = four_texels(tile, texel, middle, framed);
    if extent >= 2.0 * start {
        return four;
    }
    let near = even_texel(tile, sharp, level, framed);
    return mix(near, four, smoothstep(start, 2.0 * start, extent));
}

@fragment
fn fs_v774_opaque(in: TerrainOutput) -> @location(0) vec4<f32> {
    let c = block_texel(in.texel, in.tile, false);
    return vec4<f32>(apply_fog(faded(c.rgb * in.light, shown(in.tile)), in.rel), 1.0);
}

// Less than this can't be seen in the picture.
const CLEAR: f32 = 0.5 / 255.0;

// Every 1.21.11 face is one-sided: the pipeline leaves out the backs.
@fragment
fn fs_v774_cutout(in: TerrainOutput) -> @location(0) vec4<f32> {
    let c = block_texel(in.texel, in.tile, false);
    if c.a < 0.5 {
        discard;
    }
    return vec4<f32>(apply_fog(faded(c.rgb * in.light, shown(in.tile)), in.rel), 1.0);
}

@fragment
fn fs_v774_translucent(in: TerrainOutput) -> @location(0) vec4<f32> {
    let c = block_texel(in.texel, in.tile, false);
    // Clouds and rain show through the clear pixels of glass, which must not count as in front.
    if c.a < CLEAR {
        discard;
    }
    return vec4<f32>(apply_fog(faded(c.rgb * in.light, shown(in.tile)), in.rel), c.a);
}

@fragment
fn fs_v774_opaque_framed(in: TerrainOutput) -> @location(0) vec4<f32> {
    let c = block_texel(in.texel, in.tile, true);
    return vec4<f32>(apply_fog(faded(c.rgb * in.light, shown(in.tile)), in.rel), 1.0);
}

@fragment
fn fs_v774_cutout_framed(in: TerrainOutput) -> @location(0) vec4<f32> {
    let c = block_texel(in.texel, in.tile, true);
    if c.a < 0.5 {
        discard;
    }
    return vec4<f32>(apply_fog(faded(c.rgb * in.light, shown(in.tile)), in.rel), 1.0);
}

@fragment
fn fs_v774_translucent_framed(in: TerrainOutput) -> @location(0) vec4<f32> {
    let c = block_texel(in.texel, in.tile, true);
    if c.a < CLEAR {
        discard;
    }
    return vec4<f32>(apply_fog(faded(c.rgb * in.light, shown(in.tile)), in.rel), c.a);
}
