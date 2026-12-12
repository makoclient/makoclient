struct Weather {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>,
    origin: vec4<f32>,
};

@group(0) @binding(0) var<uniform> weather: Weather;
@group(0) @binding(1) var rain_texture: texture_2d<f32>;
@group(0) @binding(2) var snow_texture: texture_2d<f32>;
@group(0) @binding(3) var streak_sampler: sampler;

struct StreakIn {
    @builtin(vertex_index) index: u32,
    @location(0) column: vec3<f32>,
    @location(1) flags: u32,
};

struct StreakOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) flags: u32,
    @location(2) alpha: f32,
};

fn corner(index: u32) -> vec2<f32> {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    return corners[index];
}

fn column_random(x: f32, z: f32) -> f32 {
    var h = bitcast<u32>(i32(x)) * 1664525u ^ bitcast<u32>(i32(z)) * 1013904223u;
    h = (h ^ (h >> 13u)) * 1540483477u;
    h = h ^ (h >> 15u);
    return f32(h & 65535u) / 65536.0;
}

@vertex
fn vs_streak(v: StreakIn) -> StreakOut {
    let c = corner(v.index);
    let snow = (v.flags & 1u) == 1u;
    let radius = weather.params.y;
    // Columns are integer blocks and the origin an integer block, so this
    // difference is exact; the eye is relative to the origin too. Everything
    // below works near zero and stays precise far from 0,0.
    let column = v.column - weather.origin.xyz;
    let center = vec2<f32>(column.x + 0.5, column.z + 0.5);
    let offset = center - weather.eye.xz;
    let dist2 = dot(offset, offset);
    let dir = offset / max(sqrt(dist2), 0.001);
    let right = vec2<f32>(-dir.y, dir.x) * 0.5;
    let xz = center + right * (c.x * 2.0 - 1.0);
    let low = max(weather.eye.y - radius, column.y);
    let high = max(weather.eye.y + radius, column.y);
    let y_rel = mix(low, high, c.y);
    // The texture scrolls with the world height, not the relative one.
    let y = y_rel + weather.origin.y;
    let r = column_random(v.column.x, v.column.z);
    let t = weather.eye.w;
    var uv: vec2<f32>;
    var falloff: f32;
    if snow {
        uv = vec2<f32>(c.x + sin(t * 0.6 + r * 6.2831) * 0.12, y * 0.25 + t * (0.35 + r * 0.1) + r);
        falloff = (1.0 - dist2 / (radius * radius)) * 0.3 + 0.5;
    } else {
        uv = vec2<f32>(c.x, y * 0.25 + t * (1.875 + r * 0.625) + r * 3.0);
        falloff = (1.0 - dist2 / (radius * radius)) * 0.5 + 0.5;
    }
    var out: StreakOut;
    out.clip = weather.view_proj * vec4<f32>(xz.x, y_rel, xz.y, 1.0);
    out.uv = uv;
    out.flags = v.flags;
    out.alpha = clamp(falloff, 0.0, 1.0) * weather.params.x;
    return out;
}

@fragment
fn fs_streak(v: StreakOut) -> @location(0) vec4<f32> {
    let rain = textureSample(rain_texture, streak_sampler, v.uv);
    let snow = textureSample(snow_texture, streak_sampler, v.uv);
    let texel = select(rain, snow, (v.flags & 1u) == 1u);
    let sky = f32((v.flags >> 8u) & 255u) / 15.0;
    let block = f32((v.flags >> 16u) & 255u) / 15.0;
    let light = max(sky * weather.params.z, block);
    let shade = 0.15 + 0.85 * clamp(light, 0.0, 1.0);
    return vec4<f32>(texel.rgb * shade, texel.a * v.alpha);
}

struct BoltIn {
    @location(0) pos: vec3<f32>,
    @location(1) alpha: f32,
};

struct BoltOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) alpha: f32,
};

@vertex
fn vs_bolt(v: BoltIn) -> BoltOut {
    var out: BoltOut;
    out.clip = weather.view_proj * vec4<f32>(v.pos - weather.origin.xyz, 1.0);
    out.alpha = v.alpha * weather.params.w;
    return out;
}

@fragment
fn fs_bolt(v: BoltOut) -> @location(0) vec4<f32> {
    return vec4<f32>(0.45, 0.45, 0.5, v.alpha);
}
