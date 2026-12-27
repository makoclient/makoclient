//! The real 1.8.9 client's light texture: 16 block light levels across, 16 sky light levels down. Terrain blends
//! between its rounded colours, so the exact curve would not give the same picture.

use crate::boss_darkness::darkened;
use crate::daylight::Lighting;
use crate::queue_gate::GatedQueue;

pub const SIDE: u32 = 16;
const END_LIGHT: [f32; 3] = [0.22, 0.28, 0.25];

fn level_brightness(level: u8, ambient: f32) -> f32 {
    let dark = 1.0 - f32::from(level) / 15.0;
    (1.0 - dark) / (dark * 3.0 + 1.0) * (1.0 - ambient) + ambient
}

/// One colour of the texture. Red, green and blue may exceed 1 until after night vision, which therefore dims
/// light that is already at its brightest.
pub fn cell(light: &Lighting, sky: u8, block: u8) -> [u8; 3] {
    let s = level_brightness(sky, light.ambient) * (light.sun * 0.95 + 0.05);
    let b = level_brightness(block, light.ambient) * (light.flicker * 0.1 + 1.5);
    let s_rg = s * (light.sun * 0.65 + 0.35);
    let warm = [
        b,
        b * ((b * 0.6 + 0.4) * 0.6 + 0.4),
        b * (b * b * 0.6 + 0.4),
    ];
    let mut color = [s_rg + warm[0], s_rg + warm[1], s + warm[2]].map(|c| c * 0.96 + 0.03);
    color = darkened(color, light.boss_darkness);
    if light.end {
        color = std::array::from_fn(|i| END_LIGHT[i] + warm[i] * 0.75);
    }
    color = brighten(color, light.night_vision).map(|c| c.min(1.0));
    color = brighten(color, light.fullbright);
    color.map(|c| {
        let dark = 1.0 - c;
        let boosted = 1.0 - dark * dark * dark * dark;
        let c = c * (1.0 - light.gamma) + boosted * light.gamma;
        ((c * 0.96 + 0.03).clamp(0.0, 1.0) * 255.0) as u8
    })
}

fn brighten(color: [f32; 3], strength: f32) -> [f32; 3] {
    if strength <= 0.0 {
        return color;
    }
    let scale = color
        .iter()
        .fold(f32::INFINITY, |least, c| least.min(1.0 / c));
    color.map(|c| c * (1.0 - strength) + c * scale * strength)
}

pub struct LightTexture {
    texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
    shown: Option<Lighting>,
}

impl LightTexture {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("light"),
            size: size(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Self {
            view: texture.create_view(&Default::default()),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("light"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            texture,
            shown: None,
        }
    }

    pub fn show(&mut self, queue: &GatedQueue, light: Lighting) {
        if self.shown == Some(light) {
            return;
        }
        self.shown = Some(light);
        let texels: Vec<u8> = (0..=u8::MAX)
            .flat_map(|i| {
                let [r, g, b] = cell(&light, i / 16, i % 16);
                [r, g, b, u8::MAX]
            })
            .collect();
        queue.write_texture(
            self.texture.as_image_copy(),
            &texels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIDE * 4),
                rows_per_image: Some(SIDE),
            },
            size(),
        );
    }
}

fn size() -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: SIDE,
        height: SIDE,
        depth_or_array_layers: 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daylight_and_darkness_have_the_real_clients_colours() {
        assert_eq!(cell(&Lighting::FULL, 15, 0), [250; 3]);
        assert_eq!(cell(&Lighting::FULL, 0, 0), [14; 3]);
        assert_eq!(cell(&Lighting::FULL, 0, 15), [252; 3]);
    }

    #[test]
    fn night_vision_tints_the_brightest_light_but_fullbright_does_not() {
        let night_vision = Lighting {
            night_vision: 1.0,
            ..Lighting::FULL
        };
        assert_eq!(cell(&night_vision, 0, 15), [148, 173, 252]);
        let fullbright = Lighting {
            fullbright: 1.0,
            ..Lighting::FULL
        };
        assert_eq!(cell(&fullbright, 0, 15), [252; 3]);
    }
}
