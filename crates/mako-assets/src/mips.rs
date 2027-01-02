//! The smaller copies (mipmaps) of the 1.21.11 block textures.
//!
//! A texture's `.mcmeta` file names how its copies are made (`mipmap_strategy` and
//! `alpha_cutoff_bias`, described on the Minecraft Wiki's 1.21.11 page). The formulas are measured
//! on the real client with patterns of our own (oracle runs 52103816001 and 52346044609).

use std::collections::HashMap;

use rayon::prelude::*;
use serde_json::Value;

use crate::{BlockAtlas, Image};

/// The most smaller copies the game makes.
pub const MIP_LEVELS: u32 = 4;
/// Colours are averaged as light: the value to this power.
const GAMMA: f32 = 2.2;
/// How much of the darkest colour of a leaf texture its clear pixels show.
const DARK_FILL: f32 = 0.75;
/// The alpha from which a point counts as covered. The alpha of each smaller copy is scaled until it
/// covers as much as the texture, and the next copy is made from the scaled one. Every number here
/// was tried against others on 52,052 pixels near the levels of the copies (oracle run 52346044609,
/// `smaller_copies_1211`).
const CUTOFF: f32 = 0.5;
const STRICT_CUTOFF: f32 = 0.3;
/// Added to the scaled alpha.
const ALPHA_SHIFT: f32 = 0.025;
/// Coverage is counted on this many points along each side of a cell between four pixels.
const COVERAGE_POINTS: usize = 4;
const LARGEST_SCALE: f32 = 4.0;
const SCALE_STEPS: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MipStrategy {
    /// Cutout for a texture with clear pixels, else the mean.
    #[default]
    Auto,
    Mean,
    Cutout,
    StrictCutout,
    /// Leaves: clear pixels count as black.
    DarkCutout,
}

/// The `texture` section of a texture's `.mcmeta` file.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MipRule {
    pub strategy: MipStrategy,
    pub cutoff_bias: f32,
}

impl MipRule {
    pub fn from_mcmeta(json: &[u8]) -> Self {
        let value: Value = crate::loose_json::read(json).unwrap_or_default();
        let texture = &value["texture"];
        Self {
            strategy: match texture["mipmap_strategy"].as_str() {
                Some("mean") => MipStrategy::Mean,
                Some("cutout") => MipStrategy::Cutout,
                Some("strict_cutout") => MipStrategy::StrictCutout,
                Some("dark_cutout") => MipStrategy::DarkCutout,
                _ => MipStrategy::Auto,
            },
            cutoff_bias: texture["alpha_cutoff_bias"]
                .as_f64()
                .unwrap_or(0.0)
                .clamp(-1.0, 1.0) as f32,
        }
    }

    fn strategy_for(self, rgba: &[u8]) -> MipStrategy {
        match self.strategy {
            MipStrategy::Auto if rgba.as_chunks::<4>().0.iter().any(|p| p[3] == 0) => {
                MipStrategy::Cutout
            }
            MipStrategy::Auto => MipStrategy::Mean,
            named => named,
        }
    }
}

/// Gives the clear pixels of a square texture the colour they show where they are drawn (fast
/// leaves) or blend into a pixel beside them, and returns the smaller copies, largest first.
pub fn finish_texture(rgba: &mut [u8], side: u32, rule: MipRule) -> Vec<Vec<u8>> {
    let side = side as usize;
    if side == 0 || rgba.len() != side * side * 4 {
        return Vec::new();
    }
    let strategy = rule.strategy_for(rgba);
    let mut light: Vec<[f32; 3]> = Vec::new();
    match strategy {
        MipStrategy::Cutout | MipStrategy::StrictCutout => fill_from_neighbours(rgba, side),
        MipStrategy::DarkCutout => {
            light = rgba.as_chunks::<4>().0.iter().map(to_light).collect();
            for (light, pixel) in light.iter_mut().zip(rgba.as_chunks::<4>().0) {
                if pixel[3] == 0 {
                    *light = [0.0; 3];
                }
            }
            fill_dark(rgba);
        }
        MipStrategy::Mean | MipStrategy::Auto => {}
    }
    if light.is_empty() {
        light = rgba.as_chunks::<4>().0.iter().map(to_light).collect();
    }
    let mut alpha: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    let mut plain: Vec<f32> = alpha.iter().map(|&a| f32::from(a) / 255.0).collect();
    let cutoff = match strategy {
        MipStrategy::Cutout | MipStrategy::DarkCutout => Some(CUTOFF),
        MipStrategy::StrictCutout => Some(STRICT_CUTOFF),
        MipStrategy::Mean | MipStrategy::Auto => None,
    };
    let cover = cutoff.map(|cutoff| (cutoff, coverage(&alpha, side, 1.0, cutoff)));

    let mut levels = Vec::new();
    let mut side = side;
    while side > 1 && side.is_multiple_of(2) && levels.len() < MIP_LEVELS as usize {
        light = halve(&light, side, |group| {
            std::array::from_fn(|c| group.iter().map(|p| p[c]).sum::<f32>() / 4.0)
        });
        if let Some((cutoff, wanted)) = cover {
            let mean = if strategy == MipStrategy::DarkCutout {
                mean_as_light
            } else {
                mean_cut_off
            };
            alpha = halve(&alpha, side, mean);
            let scale = scale_to_cover(&alpha, side / 2, wanted, cutoff);
            for alpha in &mut alpha {
                let scaled = f32::from(*alpha) / 255.0 * scale + ALPHA_SHIFT + rule.cutoff_bias;
                *alpha = (scaled.clamp(0.0, 1.0) * 255.0) as u8;
            }
        } else {
            plain = halve(&plain, side, |group| group.iter().sum::<f32>() / 4.0);
            alpha = plain.iter().map(|&a| to_byte(a)).collect();
        }
        side /= 2;
        let mut out = Vec::with_capacity(side * side * 4);
        for (light, alpha) in light.iter().zip(&alpha) {
            out.extend(light.map(|l| to_byte(l.powf(1.0 / GAMMA))));
            out.push(*alpha);
        }
        levels.push(out);
    }
    levels
}

fn to_light(pixel: &[u8; 4]) -> [f32; 3] {
    [pixel[0], pixel[1], pixel[2]].map(|v| (f32::from(v) / 255.0).powf(GAMMA))
}

fn to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn mean_cut_off(group: [u8; 4]) -> u8 {
    (group.iter().map(|&a| u16::from(a)).sum::<u16>() / 4) as u8
}

/// The mean of the alpha of leaves, taken like that of the colours. How exactly it is curved is not
/// certain: powers from 1.8 to 2.3 fit equally well.
fn mean_as_light(group: [u8; 4]) -> u8 {
    let light = group.iter().map(|&a| (f32::from(a) / 255.0).powf(GAMMA));
    to_byte((light.sum::<f32>() / 4.0).powf(1.0 / GAMMA))
}

fn halve<T: Copy>(src: &[T], side: usize, mean: impl Fn([T; 4]) -> T) -> Vec<T> {
    let half = side / 2;
    (0..half * half)
        .map(|i| {
            let at = (i / half * 2) * side + i % half * 2;
            mean([src[at], src[at + 1], src[at + side], src[at + side + 1]])
        })
        .collect()
}

/// Spreads the colours into the clear pixels, nearest first and the pixel to the left before the
/// one to the right.
fn fill_from_neighbours(rgba: &mut [u8], side: usize) {
    let mut known: Vec<bool> = rgba.as_chunks::<4>().0.iter().map(|p| p[3] > 0).collect();
    let mut queue: Vec<usize> = (0..known.len()).filter(|&i| known[i]).collect();
    let mut next = 0;
    while let Some(&at) = queue.get(next) {
        next += 1;
        let (x, y) = (at % side, at / side);
        let beside = [
            (x + 1 < side).then(|| at + 1),
            x.checked_sub(1).map(|_| at - 1),
            (y + 1 < side).then(|| at + side),
            y.checked_sub(1).map(|_| at - side),
        ];
        for to in beside.into_iter().flatten() {
            if !known[to] {
                known[to] = true;
                rgba.copy_within(at * 4..at * 4 + 3, to * 4);
                queue.push(to);
            }
        }
    }
}

fn fill_dark(rgba: &mut [u8]) {
    let (pixels, _) = rgba.as_chunks_mut::<4>();
    let Some(darkest) = pixels
        .iter()
        .filter(|p| p[3] > 0)
        .min_by_key(|p| p[..3].iter().map(|&c| u32::from(c)).sum::<u32>())
        .copied()
    else {
        return;
    };
    let fill = [darkest[0], darkest[1], darkest[2]].map(|c| (f32::from(c) * DARK_FILL) as u8);
    for pixel in pixels.iter_mut().filter(|p| p[3] == 0) {
        pixel[..3].copy_from_slice(&fill);
    }
}

/// The share of the texture that is drawn when its alpha is scaled, blended between pixels. A copy
/// of one pixel has nothing between pixels and covers nothing.
fn coverage(alpha: &[u8], side: usize, scale: f32, cutoff: f32) -> f32 {
    if side < 2 {
        return 0.0;
    }
    let at = |x: usize, y: usize| (f32::from(alpha[y * side + x]) / 255.0 * scale).min(1.0);
    let within = |i: usize| (i as f32 + 0.5) / COVERAGE_POINTS as f32;
    let mut covered = 0u32;
    for y in 0..side - 1 {
        for x in 0..side - 1 {
            let [a, b, c, d] = [at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1)];
            for v in (0..COVERAGE_POINTS).map(within) {
                let (left, right) = (a + (c - a) * v, b + (d - b) * v);
                for u in (0..COVERAGE_POINTS).map(within) {
                    covered += u32::from(left + (right - left) * u >= cutoff);
                }
            }
        }
    }
    covered as f32 / ((side - 1) * (side - 1) * COVERAGE_POINTS * COVERAGE_POINTS) as f32
}

/// The scale that lets a smaller copy cover as much as the texture: the best of a few halvings.
fn scale_to_cover(alpha: &[u8], side: usize, wanted: f32, cutoff: f32) -> f32 {
    let (mut low, mut high, mut scale) = (0.0, LARGEST_SCALE, 1.0);
    let (mut best, mut least) = (scale, f32::INFINITY);
    for _ in 0..SCALE_STEPS {
        let covered = coverage(alpha, side, scale, cutoff);
        let off = (covered - wanted).abs();
        if off < least {
            (best, least) = (scale, off);
        }
        if covered < wanted {
            low = scale;
        } else if covered > wanted {
            high = scale;
        } else {
            break;
        }
        scale = (low + high) / 2.0;
    }
    best
}

/// Makes the smaller copies of every tile of a packed atlas and gives clear pixels their colour.
/// The opaque twin of a leaf texture (fast graphics) is the leaf texture without its alpha.
pub(crate) fn finish_atlas(atlas: &mut BlockAtlas, rules: &HashMap<String, MipRule>) {
    let width = atlas.image.width as usize;
    let mut tiles: Vec<(&str, [usize; 3])> = atlas
        .tiles
        .keys()
        .filter_map(|name| {
            let (x, y, side) = crate::animation::tile_origin(atlas, name)?;
            Some((name.as_str(), [x as usize, y as usize, side as usize]))
        })
        .collect();
    tiles.sort_unstable();
    let levels = tiles
        .iter()
        .filter(|(name, _)| !name.starts_with("entity/"))
        .map(|(_, [.., side])| side.trailing_zeros())
        .fold(MIP_LEVELS, u32::min);
    let finished: Vec<(Vec<u8>, Vec<Vec<u8>>)> = tiles
        .par_iter()
        .map(|&(name, at)| {
            let twin = name
                .strip_suffix("_opaque")
                .filter(|name| name.ends_with("_leaves"))
                .and_then(|name| tiles.binary_search_by(|(n, _)| (*n).cmp(name)).ok());
            let [x, y, side] = twin.map_or(at, |i| tiles[i].1);
            let mut rgba = Vec::with_capacity(side * side * 4);
            for row in 0..side {
                let from = ((y + row) * width + x) * 4;
                rgba.extend_from_slice(&atlas.image.rgba[from..from + side * 4]);
            }
            let source = twin.map_or(name, |i| tiles[i].0);
            let rule = rules.get(source).copied().unwrap_or_default();
            let mut copies = finish_texture(&mut rgba, side as u32, rule);
            if twin.is_some() {
                for image in copies.iter_mut().chain([&mut rgba]) {
                    for pixel in image.as_chunks_mut::<4>().0 {
                        pixel[3] = 255;
                    }
                }
            }
            (rgba, copies)
        })
        .collect();
    let places: Vec<[usize; 3]> = tiles.iter().map(|(_, at)| *at).collect();
    let blank = |level: u32| {
        let side = |v: u32| (v >> level).max(1);
        let (width, height) = (side(atlas.image.width), side(atlas.image.height));
        Image {
            width,
            height,
            rgba: vec![0; width as usize * height as usize * 4],
        }
    };
    let mut mips: Vec<Image> = (1..=levels).map(blank).collect();
    for (&[x, y, side], (rgba, copies)) in places.iter().zip(&finished) {
        put(&mut atlas.image, [x, y, side], rgba);
        for ((level, mip), copy) in (1..).zip(&mut mips).zip(copies) {
            put(mip, [x >> level, y >> level, side >> level], copy);
        }
    }
    let gutter = atlas.gutter as usize;
    if gutter > 0 {
        for &[x, y, side] in &places {
            repeat_edges(&mut atlas.image, [x, y, side], gutter);
            for (level, mip) in (1..).zip(&mut mips) {
                let at = [x >> level, y >> level, side >> level];
                repeat_edges(mip, at, gutter >> level);
            }
        }
    }
    atlas.mips = Some(mips);
}

fn put(image: &mut Image, [x, y, side]: [usize; 3], rgba: &[u8]) {
    let width = image.width as usize;
    for (row, line) in rgba.chunks_exact(side.max(1) * 4).enumerate() {
        let to = ((y + row) * width + x) * 4;
        image.rgba[to..to + line.len()].copy_from_slice(line);
    }
}

fn repeat_edges(image: &mut Image, [x, y, side]: [usize; 3], by: usize) {
    if side == 0 {
        return;
    }
    let width = image.width as usize;
    for row in y - by..y + side + by {
        for column in x - by..x + side + by {
            let from = row.clamp(y, y + side - 1) * width + column.clamp(x, x + side - 1);
            image
                .rgba
                .copy_within(from * 4..from * 4 + 4, (row * width + column) * 4);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [255, 40, 128, 255];
    const GREEN: [u8; 4] = [0, 200, 128, 255];
    const CLEAR: [u8; 4] = [255, 255, 0, 0];

    fn rule(strategy: MipStrategy) -> MipRule {
        MipRule {
            strategy,
            cutoff_bias: 0.0,
        }
    }

    /// A square texture whose rows are all alike.
    fn columns(row: &[[u8; 4]]) -> Vec<u8> {
        row.concat().repeat(row.len())
    }

    fn alpha(rgba: &[u8]) -> Vec<u8> {
        rgba.iter().skip(3).step_by(4).copied().collect()
    }

    #[test]
    fn the_strategy_is_read_from_the_mcmeta() {
        let read = |json: &str| MipRule::from_mcmeta(json.as_bytes());
        assert_eq!(
            read(r#"{"texture":{"mipmap_strategy":"dark_cutout"}}"#),
            rule(MipStrategy::DarkCutout)
        );
        assert_eq!(
            read(r#"{"texture":{"alpha_cutoff_bias":0.1}}"#),
            MipRule {
                strategy: MipStrategy::Auto,
                cutoff_bias: 0.1
            }
        );
        for json in [r#"{"animation":{}}"#, "", "[1]", "not json"] {
            assert_eq!(read(json), MipRule::default());
        }
    }

    #[test]
    fn colours_are_averaged_as_light() {
        let mut texture = columns(&[RED, GREEN]);
        let copies = finish_texture(&mut texture, 2, rule(MipStrategy::Auto));
        // The real client shows 186 for one part 255 and one part 0.
        assert_eq!(copies, vec![vec![186, 148, 128, 255]]);
    }

    #[test]
    fn clear_pixels_of_leaves_are_dark_and_count_as_black() {
        let mut texture = columns(&[RED, CLEAR, GREEN, GREEN]);
        let copies = finish_texture(&mut texture, 4, rule(MipStrategy::DarkCutout));
        // Three quarters of the darkest colour, whatever the file says under the clear pixels.
        assert_eq!(texture[4..8], [0, 150, 96, 0]);
        assert_eq!(copies[0][..3], [186, 29, 93]);
        assert_eq!(copies[0][4..7], [0, 200, 128]);
    }

    #[test]
    fn clear_pixels_of_other_cutouts_take_the_colour_beside_them() {
        let mut texture = columns(&[RED, CLEAR, GREEN, CLEAR]);
        let copies = finish_texture(&mut texture, 4, rule(MipStrategy::Auto));
        assert_eq!(texture[4..8], [255, 40, 128, 0]);
        assert_eq!(texture[12..16], [0, 200, 128, 0]);
        assert_eq!(copies[0][..3], [255, 40, 128]);
        assert_eq!(copies[0][4..7], [0, 200, 128]);
    }

    #[test]
    fn the_mean_keeps_hidden_colours_and_the_plain_alpha() {
        let mut texture = columns(&[RED, CLEAR]);
        let before = texture.clone();
        let copies = finish_texture(&mut texture, 2, rule(MipStrategy::Mean));
        assert_eq!(texture, before);
        assert_eq!(copies, vec![vec![255, 188, 93, 128]]);
    }

    /// The columns of the test pack that are drawn, first column in the highest bit.
    const HALF: u64 = 0xEC87_AAC1_996B_32D1;
    const QUARTER: u64 = 0x0816_8130_2A02_80A1;
    const MOST: u64 = 0xCB66_F9FA_FBFD_DDEF;

    /// Between which growths over the plain mean each smaller copy starts to have holes.
    fn scales(drawn: u64, strategy: MipStrategy) -> Vec<[f32; 2]> {
        let row: Vec<[u8; 4]> = (0..64)
            .map(|i| [9, 9, 9, if drawn >> (63 - i) & 1 == 1 { 255 } else { 0 }])
            .collect();
        let mean = finish_texture(&mut columns(&row), 64, rule(MipStrategy::Mean));
        let copies = finish_texture(&mut columns(&row), 64, rule(strategy));
        mean.iter()
            .zip(&copies)
            .map(|(mean, copy)| {
                let pairs = || alpha(mean).into_iter().zip(alpha(copy));
                let solid = pairs().filter(|p| p.1 >= 128).map(|p| p.0).min();
                let holes = pairs().filter(|p| p.1 < 128).map(|p| p.0).max();
                [holes, solid].map(|mean| match mean {
                    Some(mean) if mean > 0 => 127.5 / f32::from(mean),
                    _ => f32::INFINITY,
                })
            })
            .collect()
    }

    #[test]
    fn the_alpha_of_smaller_copies_is_near_the_real_clients() {
        // Read from oracle run 52103816001: where each copy starts to have holes.
        let real: [(u64, MipStrategy, &[f32]); 9] = [
            (HALF, MipStrategy::Cutout, &[1.05, 1.02, 1.08, 1.05]),
            (QUARTER, MipStrategy::Cutout, &[1.44, 1.80, 1.75, 1.84]),
            (MOST, MipStrategy::Cutout, &[1.05, 0.81, 0.79, 0.78]),
            (HALF, MipStrategy::DarkCutout, &[1.12, 1.06, 1.22, 1.16]),
            (QUARTER, MipStrategy::DarkCutout, &[1.14, 1.45, 1.61, 1.86]),
            (MOST, MipStrategy::DarkCutout, &[0.95, 0.86, 0.83, 0.79]),
            (HALF, MipStrategy::StrictCutout, &[0.67, 0.64]),
            (QUARTER, MipStrategy::StrictCutout, &[0.84, 0.95]),
            (MOST, MipStrategy::StrictCutout, &[0.60, 0.54, 0.52]),
        ];
        let (mut sum, mut count) = (0.0, 0.0);
        for (drawn, strategy, real) in real {
            let ours = scales(drawn, strategy);
            for ([holes, solid], real) in ours.iter().zip(real) {
                let (low, high) = (holes.min(*solid), holes.max(*solid));
                let off = (low / real - 1.0).max(1.0 - high / real).max(0.0);
                assert!(off < 0.12, "{strategy:?}: {low} to {high} for {real}");
                sum += off;
                count += 1.0;
            }
        }
        assert!(sum / count < 0.03, "{}", sum / count);
    }

    #[test]
    fn an_atlas_gets_copies_and_opaque_leaves_without_holes() {
        let image = |rgba: Vec<u8>| Image {
            width: 4,
            height: 4,
            rgba,
        };
        let leaf = columns(&[RED, CLEAR, GREEN, GREEN]);
        let mut atlas = crate::pack_atlas(vec![
            ("oak_leaves".to_string(), image(leaf)),
            ("stone".to_string(), image([9, 9, 9, 255].repeat(16))),
        ])
        .unwrap();
        let rules = HashMap::from([("oak_leaves".to_string(), rule(MipStrategy::DarkCutout))]);
        finish_atlas(&mut atlas, &rules);
        let mips = atlas.mips.as_ref().unwrap();
        assert_eq!(mips.len(), 2);
        let texel = |image: &Image, name: &str, level: u32| -> [u8; 4] {
            let (x, y, _) = crate::animation::tile_origin(&atlas, name).unwrap();
            let (x, y) = ((x + 1) >> level, y >> level);
            let at = ((y * image.width + x) * 4) as usize;
            image.rgba[at..at + 4].try_into().unwrap()
        };
        assert_eq!(texel(&atlas.image, "oak_leaves", 0), [0, 150, 96, 0]);
        assert_eq!(
            texel(&atlas.image, "oak_leaves_opaque", 0),
            [0, 150, 96, 255]
        );
        assert_eq!(texel(&mips[0], "oak_leaves_opaque", 1), [186, 29, 93, 255]);
        assert_eq!(texel(&mips[1], "stone", 2), [9, 9, 9, 255]);
    }

    /// The number of copies of an atlas of one-coloured textures, after checking that every copy
    /// the terrain shader may read of them is there: as many as the side can be halved.
    fn copies(tiles: &[(&str, u32)]) -> usize {
        const COLOUR: [u8; 4] = [200, 100, 50, 255];
        let images = tiles
            .iter()
            .map(|&(name, side)| {
                let image = Image {
                    width: side,
                    height: side,
                    rgba: COLOUR.repeat((side * side) as usize),
                };
                (name.to_string(), image)
            })
            .collect();
        let mut atlas = crate::atlas::pack_atlas_unscaled(images).unwrap();
        finish_atlas(&mut atlas, &HashMap::new());
        let mips = atlas.mips.as_ref().unwrap();
        for &(name, side) in tiles {
            let (x, y, _) = crate::animation::tile_origin(&atlas, name).unwrap();
            for (level, mip) in (1..=side.trailing_zeros()).zip(mips) {
                for i in 0..(side >> level).pow(2) {
                    let (dx, dy) = (i % (side >> level), i / (side >> level));
                    let at = ((y >> level) + dy) * mip.width + (x >> level) + dx;
                    let texel = &mip.rgba[at as usize * 4..][..4];
                    assert_eq!(texel, COLOUR, "{name} {side} copy {level}");
                }
            }
        }
        mips.len()
    }

    #[test]
    fn every_copy_repeats_the_outer_texels_around_each_tile() {
        let tile = |first: u8| Image {
            width: 16,
            height: 16,
            rgba: (0..=255u8).flat_map(|i| [i, first, i % 16, 255]).collect(),
        };
        let tiles = vec![("a".to_string(), tile(10)), ("b".to_string(), tile(200))];
        let mut atlas = crate::atlas::pack_atlas_unscaled(tiles).unwrap();
        finish_atlas(&mut atlas, &HashMap::new());
        let mips = atlas.mips.as_ref().unwrap();
        assert_eq!(mips.len(), 4);
        for name in ["a", "b"] {
            let (x, y, side) = crate::animation::tile_origin(&atlas, name).unwrap();
            for (level, image) in std::iter::once(&atlas.image).chain(mips).enumerate() {
                let [x, y, side] = [x, y, side].map(|v| (v >> level) as usize);
                let gutter = atlas.gutter as usize >> level;
                let texel = |column: usize, row: usize| {
                    &image.rgba[(row * image.width as usize + column) * 4..][..4]
                };
                for row in y - gutter..y + side + gutter {
                    for column in x - gutter..x + side + gutter {
                        let nearest =
                            texel(column.clamp(x, x + side - 1), row.clamp(y, y + side - 1));
                        assert_eq!(texel(column, row), nearest, "{name} copy {level}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_texture_that_halves_least_limits_the_whole_atlas() {
        for (sides, wanted) in [
            (&[16, 32, 64][..], 4),
            (&[16, 48, 96], 4),
            (&[16, 24, 48, 64, 96], 3),
            (&[16, 100], 2),
            (&[16, 24, 10], 1),
            (&[16, 2], 1),
            (&[16, 10, 2, 1], 0),
        ] {
            let names: Vec<String> = sides.iter().map(|side| format!("t{side}")).collect();
            let tiles: Vec<(&str, u32)> = names
                .iter()
                .map(String::as_str)
                .zip(sides.iter().copied())
                .collect();
            assert_eq!(copies(&tiles), wanted, "{sides:?}");
        }
    }

    #[test]
    fn chests_and_beds_do_not_limit_the_blocks() {
        assert_eq!(copies(&[("stone", 16), ("entity/chest/normal", 28)]), 4);
    }

    #[test]
    fn a_broken_size_gives_no_copies() {
        assert!(finish_texture(&mut [0; 12], 2, MipRule::default()).is_empty());
        assert!(finish_texture(&mut [], 0, MipRule::default()).is_empty());
    }
}
