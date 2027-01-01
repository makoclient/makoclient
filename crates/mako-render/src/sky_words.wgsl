struct Words {
    corners: array<vec4<f32>, 4>,
    edges: vec4<f32>,
    words: vec4<f32>,
    time: vec4<f32>,
    top: vec4<f32>,
    low: vec4<f32>,
    near: vec4<f32>,
    far: vec4<f32>,
    deep: vec4<f32>,
};

@group(0) @binding(0) var<uniform> sky: Words;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var texels: sampler;

const SKY_DEPTH: f32 = 0.9999995;
/// As in `sky_words/picture.rs`, in em.
const ROW: f32 = 1.3;
const CAP: f32 = 0.7;
const REACH: f32 = 0.25;
/// The letters below a row end this far above the next one's capitals.
const BELOW: f32 = 0.295;

struct Point {
    @builtin(position) clip: vec4<f32>,
    /// Right of and above the middle of the words, in em.
    @location(0) at: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Point {
    let corner = sky.corners[index];
    let x = select(sky.edges.x, sky.edges.z, (index & 1u) == 1u);
    let y = select(sky.edges.y, sky.edges.w, index >= 2u);
    return Point(vec4<f32>(corner.xy, corner.w * SKY_DEPTH, corner.w), vec2<f32>(x, y));
}

/// The distance to a letter and the glow at a place.
fn look_up(x: f32, y: f32) -> vec2<f32> {
    let size = vec2<f32>(textureDimensions(picture));
    let uv = vec2<f32>(x, -y) * sky.words.z / size + 0.5;
    return textureSampleLevel(picture, texels, uv, 0.0).rg;
}

@fragment
fn fs_main(v: Point) -> @location(0) vec4<f32> {
    let pixel = max(0.5 * (fwidth(v.at.x) + fwidth(v.at.y)), 0.0001);
    let rows = sky.words.x;
    let top = 0.5 * (CAP + ROW * (rows - 1.0));
    // A letter belongs to one row, and its glow flows over into the next one.
    let down_rows = (top + BELOW - v.at.y) / ROW;
    let between = down_rows - 0.5;
    let flowing = floor(between) + smoothstep(0.2, 0.8, fract(between));
    let row = clamp(vec2<f32>(floor(down_rows), flowing), vec2<f32>(0.0), vec2<f32>(rows - 1.0));

    // The words are written from left to right by a light that runs along them.
    let along = clamp(v.at.x / max(sky.words.y, 0.001) + 0.5, -0.1, 1.1);
    let ahead = sky.time.x - (row + along) / rows;
    let there = smoothstep(vec2<f32>(0.0), vec2<f32>(0.45), ahead);
    let edge = (ahead.y - 0.22) / 0.16;
    let spark = exp(-edge * edge);
    let gone = sky.time.y;
    let strength = (1.0 - gone) * there * sky.words.w;

    let y = v.at.y + (1.0 - there) * 0.16;
    let inside = (look_up(v.at.x, y.x).r - 0.5) * 2.0 * REACH;
    let depth = inside - (1.0 - there.x) * 0.03 - gone * 0.03;
    let letter = clamp(0.5 + depth / pixel, 0.0, 1.0) * strength.x;

    let haze = look_up(v.at.x, y.y).g;
    let wave = 1.0 + 0.1 * sin(sky.time.z - v.at.x * 0.55);
    let light = 1.0 + 1.3 * spark + 1.4 * gone * (1.0 - gone);
    let glow = haze * sky.near.w * light * wave * strength.y;
    let shade = clamp(pow(haze, 0.8) * sky.deep.w, 0.0, 1.0) * strength.y;
    let halo = mix(sky.far.rgb, sky.near.rgb, clamp(haze * 2.2, 0.0, 1.0));
    let down = clamp((top - row.x * ROW - y.x) / CAP, 0.0, 1.0);
    let ink = mix(sky.top.rgb, sky.low.rgb, down);
    let behind = sky.deep.rgb * shade + halo * glow;
    return vec4<f32>(
        behind * (1.0 - letter) + ink * letter,
        1.0 - (1.0 - shade) * (1.0 - letter),
    );
}
