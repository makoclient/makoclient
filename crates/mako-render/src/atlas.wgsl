@group(0) @binding(2) var atlas: texture_2d<f32>;

fn atlas_sample(uv: vec2<f32>) -> vec4<f32> {
    return textureSample(atlas, atlas_sampler, uv);
}

fn atlas_grad(uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    return textureSampleGrad(atlas, atlas_sampler, uv, dx, dy);
}

fn atlas_level(uv: vec2<f32>, level: f32) -> vec4<f32> {
    return textureSampleLevel(atlas, atlas_sampler, uv, level);
}
