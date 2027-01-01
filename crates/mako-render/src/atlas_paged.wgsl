// An atlas of several pages, one layer each. The whole part of `uv.y` is the page.
@group(0) @binding(2) var atlas: texture_2d_array<f32>;

fn atlas_page(uv: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(uv.x, fract(uv.y));
}

fn atlas_sample(uv: vec2<f32>) -> vec4<f32> {
    return atlas_grad(uv, dpdx(uv), dpdy(uv));
}

fn atlas_grad(uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    return textureSampleGrad(atlas, atlas_sampler, atlas_page(uv), i32(uv.y), dx, dy);
}

fn atlas_level(uv: vec2<f32>, level: f32) -> vec4<f32> {
    return textureSampleLevel(atlas, atlas_sampler, atlas_page(uv), i32(uv.y), level);
}
