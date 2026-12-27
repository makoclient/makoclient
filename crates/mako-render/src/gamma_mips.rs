//! Mip levels of the 1.8.9 block atlas, made per texture with the arithmetic of the real client. See
//! docs/block-mesh-oracle.md.

use std::sync::OnceLock;

use mako_assets::{BlockAtlas, Image};

const GAMMA: f64 = 2.2;
const INVERSE_GAMMA: f64 = 0.454_545_454_545_454_53;
/// Weaker mip texels of textures with clear texels become fully clear.
const MIN_ALPHA: u8 = 96;

fn linear(value: u8) -> f32 {
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| std::array::from_fn(|v| f64::from(v as f32 / 255.0).powf(GAMMA) as f32))
        [usize::from(value)]
}

/// The real client only looks at as many texels of the first row as there are levels.
pub fn has_clear_texels(rgba: &[u8], levels: usize) -> bool {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .take(levels)
        .any(|p| p[3] == 0)
}

fn average(group: [[u8; 4]; 4], clear: bool) -> [u8; 4] {
    if !clear {
        return std::array::from_fn(|c| {
            let sum: f32 = group.iter().map(|p| linear(p[c])).sum();
            let mean = (f64::from(sum) * 0.25).powf(INVERSE_GAMMA) as f32;
            (f64::from(mean) * 255.0) as u8
        });
    }
    let mut out: [u8; 4] = std::array::from_fn(|c| {
        let seen = group.iter().filter(|p| p[3] != 0);
        let mean = seen.map(|p| linear(p[c])).sum::<f32>() / 4.0;
        (f64::from(mean).powf(INVERSE_GAMMA) * 255.0) as u8
    });
    if out[3] < MIN_ALPHA {
        out[3] = 0;
    }
    out
}

/// The next smaller level of a square texture.
pub fn halve(src: &[u8], side: usize, clear: bool, out: &mut Vec<u8>) {
    let pixels = src.as_chunks::<4>().0;
    out.clear();
    for y in (0..side).step_by(2) {
        for x in (0..side).step_by(2) {
            let i = y * side + x;
            let group = [i, i + 1, i + side, i + side + 1].map(|i| pixels[i]);
            out.extend(average(group, clear));
        }
    }
}

fn copy_rows(from: (&[u8], usize, usize), to: (&mut [u8], usize, usize), side: usize) {
    let (src, src_width, src_start) = from;
    let (dst, dst_width, dst_start) = to;
    for row in 0..side {
        let s = (src_start + row * src_width) * 4;
        let d = (dst_start + row * dst_width) * 4;
        dst[d..d + side * 4].copy_from_slice(&src[s..s + side * 4]);
    }
}

/// The atlas and up to `levels` smaller ones, fewer when the smallest texture runs out of texels.
pub fn chain(atlas: &BlockAtlas, levels: u8) -> Vec<Image> {
    let width = atlas.image.width;
    let cells: Vec<_> = atlas.tiles.values().map(|r| r.cell(width)).collect();
    let smallest = cells.iter().map(|cell| cell.2).min().unwrap_or(1);
    let levels = smallest.ilog2().min(u32::from(levels)) as usize;
    let mut out = vec![atlas.image.clone()];
    out.extend((1..=levels).map(|level| {
        let side = width >> level;
        Image {
            width: side,
            height: side,
            rgba: vec![0; side as usize * side as usize * 4],
        }
    }));
    let mut next = Vec::new();
    for (x, y, side) in cells {
        let [x, y, side, width] = [x, y, side, width].map(|v| v as usize);
        let mut tile = vec![0; side * side * 4];
        copy_rows(
            (&atlas.image.rgba, width, y * width + x),
            (&mut tile, side, 0),
            side,
        );
        let clear = has_clear_texels(&tile, levels + 1);
        for (level, image) in out.iter_mut().enumerate().skip(1) {
            halve(&tile, side >> (level - 1), clear, &mut next);
            std::mem::swap(&mut tile, &mut next);
            let (width, side) = (width >> level, side >> level);
            let start = (y >> level) * width + (x >> level);
            copy_rows((&tile, side, 0), (&mut image.rgba, width, start), side);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use mako_assets::UvRect;

    use super::*;

    #[test]
    fn averages_in_linear_light_and_rounds_down() {
        let (black, white) = ([0, 0, 0, 255], [255; 4]);
        assert_eq!(average([black, white, black, white], false)[..3], [186; 3]);
        assert_eq!(average([white; 4], false), [255; 4]);
    }

    #[test]
    fn clear_texels_darken_and_weak_alpha_vanishes() {
        let (clear, white) = ([255, 255, 255, 0], [255; 4]);
        assert_eq!(average([white, white, clear, clear], true), [186; 4]);
        let faint = [255, 255, 255, 90];
        assert_eq!(average([faint; 4], true)[3], 0);
    }

    #[test]
    fn stops_at_one_texel_per_texture() {
        let rect = |x: f32| UvRect {
            u0: x,
            v0: 0.0,
            u1: x + 0.5,
            v1: 0.5,
        };
        let atlas = BlockAtlas {
            image: Image {
                width: 8,
                height: 8,
                rgba: vec![255; 8 * 8 * 4],
            },
            tiles: [("a".to_string(), rect(0.0)), ("b".to_string(), rect(0.5))].into(),
            mips: mako_assets::MipFilter::Gamma,
        };
        let sizes: Vec<u32> = chain(&atlas, 4).iter().map(|i| i.width).collect();
        assert_eq!(sizes, [8, 4, 2]);
    }
}
