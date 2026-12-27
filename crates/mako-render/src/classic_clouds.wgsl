struct Clouds {
    view_proj: mat4x4<f32>,
    color: vec4<f32>,
    fog: vec4<f32>,
    offset: vec4<f32>,
    // Start, end or density, whether it is a density.
    range: vec4<f32>,
};

@group(0) @binding(0) var<uniform> clouds: Clouds;
@group(0) @binding(1) var pattern: texture_2d<f32>;
@group(0) @binding(2) var pattern_sampler: sampler;

struct VertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) shade: f32,
    @location(2) uv: vec2<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) distance: f32,
    @location(1) shade: f32,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    let rel = v.pos + clouds.offset.xyz;
    out.clip = clouds.view_proj * vec4<f32>(rel, 1.0);
    out.distance = length(rel);
    out.shade = v.shade;
    out.uv = v.uv + vec2<f32>(clouds.offset.w, clouds.range.w);
    return out;
}

fn cloud(uv: vec2<f32>) -> vec4<f32> {
    let texel = textureSample(pattern, pattern_sampler, uv);
    if texel.a * clouds.color.a <= 0.1 {
        discard;
    }
    return texel;
}

@fragment
fn fs_main(v: VertexOut) -> @location(0) vec4<f32> {
    let texel = cloud(v.uv);
    let range = clouds.range;
    let linear = (v.distance - range.x) / max(range.y - range.x, 0.001);
    let f = clamp(select(linear, 1.0 - exp(-v.distance * range.y), range.z > 0.5), 0.0, 1.0);
    let rgb = mix(texel.rgb * clouds.color.rgb * v.shade, clouds.fog.rgb, f);
    return vec4<f32>(rgb, texel.a * clouds.color.a);
}

@fragment
fn fs_depth(v: VertexOut) -> @location(0) vec4<f32> {
    return cloud(v.uv);
}
