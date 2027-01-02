use std::borrow::Cow;
use std::collections::HashMap;

use mako_assets::{BlockAtlas, Image, UvRect};
use mako_world::blocks::render_tables;
use rayon::prelude::*;

const TILE: u32 = 16;
const CELL: u32 = 4;

#[derive(Clone, Copy)]
enum Style {
    Opaque,
    Cutout,
    Translucent(u8),
}

fn hash(name: &str) -> u32 {
    name.bytes().fold(0x811C_9DC5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

fn is_grey(name: &str) -> bool {
    name == "grass_top"
        || name == "water_still"
        || name == "water_flow"
        || name == "tallgrass"
        || name == "fern"
        || name == "reeds"
        || name.starts_with("leaves_")
        || name.starts_with("double_plant_grass")
        || name.starts_with("double_plant_fern")
}

fn style(name: &str) -> Style {
    if name == "water_still" || name == "water_flow" {
        Style::Translucent(170)
    } else if name == "ice" || name == "slime" || name.starts_with("glass_") {
        Style::Translucent(140)
    } else if name.starts_with("leaves_")
        || name.starts_with("sapling_")
        || name.starts_with("flower_")
        || name.starts_with("double_plant_")
        || (name.starts_with("mushroom_") && !name.starts_with("mushroom_block"))
        || matches!(
            name,
            "glass"
                | "web"
                | "tallgrass"
                | "fern"
                | "deadbush"
                | "reeds"
                | "mob_spawner"
                | "beacon"
        )
    {
        Style::Cutout
    } else {
        Style::Opaque
    }
}

fn base_color(name: &str) -> [u8; 3] {
    if is_grey(name) {
        return [200, 200, 200];
    }
    let h = hash(name);
    [
        64 + (h & 0x7F) as u8 + ((h >> 21) & 0x1F) as u8,
        64 + ((h >> 7) & 0x7F) as u8,
        64 + ((h >> 14) & 0x7F) as u8,
    ]
}

fn pixel(name: &str, x: u32, y: u32) -> [u8; 4] {
    let alt = ((x / CELL) + (y / CELL)).is_multiple_of(2);
    if name == "grass_side_overlay" {
        return if y < CELL {
            [200, 200, 200, 255]
        } else {
            [0, 0, 0, 0]
        };
    }
    let mut c = base_color(name);
    if name == "grass_side" {
        c = [134, 96, 67];
    }
    if !alt {
        c = c.map(|v| (u16::from(v) * 4 / 5) as u8);
    }
    let alpha = match style(name) {
        Style::Opaque => 255,
        Style::Cutout if alt => 255,
        Style::Cutout => 0,
        Style::Translucent(a) => a,
    };
    [c[0], c[1], c[2], alpha]
}

fn cell_pixel(name: &str, x: u32, y: u32) -> [u8; 4] {
    if let Some(base) = name.strip_suffix("_opaque") {
        let mut p = pixel(base, x, y);
        p[3] = 255;
        p
    } else {
        pixel(name, x, y)
    }
}

pub fn checker_atlas() -> BlockAtlas {
    let mut names: Vec<String> = Vec::new();
    for name in render_tables().texture_names().iter().skip(1) {
        names.push(name.clone());
        if name.starts_with("leaves_") {
            names.push(format!("{name}_opaque"));
        }
    }
    let columns = (names.len() as f32).sqrt().ceil() as u32;
    let rows = (names.len() as u32).div_ceil(columns);
    let width = columns * TILE;
    let height = rows * TILE;
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for (i, name) in names.iter().enumerate() {
        let (cx, cy) = (i as u32 % columns, i as u32 / columns);
        for y in 0..TILE {
            for x in 0..TILE {
                let at = (((cy * TILE + y) * width + cx * TILE + x) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&cell_pixel(name, x, y));
            }
        }
    }
    let tiles = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let (cx, cy) = (i as u32 % columns, i as u32 / columns);
            let rect = UvRect {
                u0: cx as f32 / columns as f32,
                v0: cy as f32 / rows as f32,
                u1: (cx + 1) as f32 / columns as f32,
                v1: (cy + 1) as f32 / rows as f32,
            };
            (name.clone(), rect)
        })
        .collect::<HashMap<_, _>>();
    BlockAtlas {
        image: Image {
            width,
            height,
            rgba,
        },
        tiles,
        mips: None,
        gutter: 0,
        shrunk: None,
    }
}

pub(crate) const FLAT_NORMAL: [u8; 4] = [128, 128, 255, 255];
pub(crate) const NO_SPECULAR: [u8; 4] = [0; 4];

/// Keep the stock packer (including its texture budget and downsampling). Only when a
/// pack samples a companion, copy its already decoded tiles to the base tiles' UVs.
pub(crate) fn companion(atlas: &BlockAtlas, suffix: &str, default: [u8; 4]) -> Option<Image> {
    let base = &atlas.image;
    let mut image = None;
    let rect = |uv: &UvRect| {
        // Stock UVs are inset by half a texel, checker UVs use integer edges.
        let x = |u: f32| u * base.width as f32;
        let y = |v: f32| v * base.height as f32;
        (
            x(uv.u0).floor() as usize,
            y(uv.v0).floor() as usize,
            x(uv.u1).ceil() as usize,
            y(uv.v1).ceil() as usize,
        )
    };
    let stride = base.width as usize;
    for (name, target) in &atlas.tiles {
        let source = atlas.tiles.get(&format!("{name}{suffix}")).or_else(|| {
            let leaves = name.strip_suffix("_opaque")?;
            atlas.tiles.get(&format!("{leaves}{suffix}"))
        });
        let Some(source) = source else { continue };
        let (x, y, end, bottom) = rect(target);
        let (u, v, right, down) = rect(source);
        if end > stride
            || right > stride
            || bottom > base.height as usize
            || down > base.height as usize
            || x >= end
            || y >= bottom
            || u >= right
            || v >= down
        {
            continue;
        }
        let dest = image.get_or_insert_with(|| Image {
            width: base.width,
            height: base.height,
            rgba: default.repeat(base.rgba.len() / 4),
        });
        let bytes = (end - x).min(right - u) * 4;
        for dy in 0..(bottom - y).min(down - v) {
            let from = ((v + dy) * stride + u) * 4;
            let to = ((y + dy) * stride + x) * 4;
            dest.rgba
                .get_mut(to..to + bytes)?
                .copy_from_slice(base.rgba.get(from..from + bytes)?);
        }
    }
    image
}

/// Like [`mip_chain`], for textures whose channels are plain numbers. There, alpha does not say how much a pixel
/// counts.
pub fn data_mip_chain(base: &Image, levels: u8) -> Vec<Image> {
    let mut chain = vec![base.clone()];
    for _ in 0..levels {
        let Some(last) = chain
            .last()
            .filter(|last| last.width > 1 || last.height > 1)
        else {
            break;
        };
        let next = data_half(last);
        chain.push(next);
    }
    chain
}

/// Half the size, every channel for itself.
fn data_half(src: &Image) -> Image {
    let (width, height) = ((src.width / 2).max(1), (src.height / 2).max(1));
    let texel = |x: u32, y: u32| {
        let (x, y) = (x.min(src.width - 1), y.min(src.height - 1));
        (y as usize * src.width as usize + x as usize) * 4
    };
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (2 * x, 2 * y))) {
        let group = [
            texel(x, y),
            texel(x + 1, y),
            texel(x, y + 1),
            texel(x + 1, y + 1),
        ];
        for channel in 0..4 {
            let sum: u32 = group
                .iter()
                .map(|at| u32::from(src.rgba[at + channel]))
                .sum();
            rgba.push(((sum + 2) / 4) as u8);
        }
    }
    Image {
        width,
        height,
        rgba,
    }
}

/// The picture and its smaller copies. The first level is the picture itself, not a copy.
pub fn mip_chain(base: &Image, levels: u8) -> Vec<Cow<'_, Image>> {
    let mut chain = vec![Cow::Borrowed(base)];
    for _ in 0..levels {
        let next = match chain.last() {
            Some(last) if last.width > 1 || last.height > 1 => downsample(last),
            _ => break,
        };
        chain.push(Cow::Owned(next));
    }
    chain
}

/// The picture at half its size.
pub(crate) fn downsample(src: &Image) -> Image {
    let width = (src.width / 2).max(1);
    let height = (src.height / 2).max(1);
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    downsample_into(&src.rgba, src.width, src.height, &mut rgba);
    Image {
        width,
        height,
        rgba,
    }
}

/// From this many texels on, the rows are shared between threads.
const PARALLEL_TEXELS: usize = 512 * 512;
const PARALLEL_ROWS: usize = 64;

fn downsample_into(src: &[u8], src_width: u32, src_height: u32, rgba: &mut [u8]) {
    let src = src.as_chunks::<4>().0;
    let out = rgba.as_chunks_mut::<4>().0;
    let size = (src_width as usize, src_height as usize);
    let width = (size.0 / 2).max(1);
    if out.len() >= PARALLEL_TEXELS {
        out.par_chunks_mut(width * PARALLEL_ROWS)
            .enumerate()
            .for_each(|(index, rows)| downsample_rows(src, size, index * PARALLEL_ROWS, rows));
    } else {
        downsample_rows(src, size, 0, out);
    }
}

fn downsample_rows(
    src: &[[u8; 4]],
    (src_width, src_height): (usize, usize),
    first: usize,
    out: &mut [[u8; 4]],
) {
    let width = (src_width / 2).max(1);
    let line = |y: usize| &src[y.min(src_height - 1) * src_width..][..src_width];
    for (y, row) in out.chunks_exact_mut(width).enumerate() {
        let y = 2 * (first + y);
        let (top, bottom) = (line(y), line(y + 1));
        if src_width == 1 {
            row[0] = average([top[0], top[0], bottom[0], bottom[0]]);
            continue;
        }
        let pairs = top.as_chunks::<2>().0.iter().zip(bottom.as_chunks::<2>().0);
        for (texel, (&[a, b], &[c, d])) in row.iter_mut().zip(pairs) {
            *texel = average([a, b, c, d]);
        }
    }
}

/// The mean colour weighted by alpha, so that clear texels do not darken an edge.
fn average(group: [[u8; 4]; 4]) -> [u8; 4] {
    let alpha = group[0][3];
    if group.iter().all(|texel| texel[3] == alpha) {
        return plain_average(group);
    }
    let sum_a: u32 = group.iter().map(|p| u32::from(p[3])).sum();
    let mut out = [0u8; 4];
    out[3] = ((sum_a + 2) / 4) as u8;
    for (c, slot) in out.iter_mut().enumerate().take(3) {
        let weighted: u32 = group
            .iter()
            .map(|p| u32::from(p[c]) * u32::from(p[3]))
            .sum();
        *slot = ((weighted + sum_a / 2) / sum_a) as u8;
    }
    out
}

/// With one alpha for all four texels the weights cancel out: the rounded mean of each channel,
/// two channels at a time.
fn plain_average(group: [[u8; 4]; 4]) -> [u8; 4] {
    const PAIR: u32 = 0x00FF_00FF;
    const HALF: u32 = 0x0002_0002;
    let texels = group.map(u32::from_le_bytes);
    let even = texels.iter().map(|t| t & PAIR).sum::<u32>() + HALF;
    let odd = texels.iter().map(|t| (t >> 8) & PAIR).sum::<u32>() + HALF;
    (((even >> 2) & PAIR) | (((odd >> 2) & PAIR) << 8)).to_le_bytes()
}

#[derive(Default)]
pub struct TileMips {
    buf: Vec<u8>,
}

impl TileMips {
    pub fn for_each_level(
        &mut self,
        base: &[u8],
        size: u32,
        levels: u32,
        mut each: impl FnMut(u32, u32, &[u8]),
    ) {
        let bytes = |side: u32| side as usize * side as usize * 4;
        let half = bytes(size / 2);
        if self.buf.len() < 2 * half {
            self.buf.resize(2 * half, 0);
        }
        let (mut dst, mut src) = self.buf.split_at_mut(half);
        let mut side = size;
        for level in 1..levels {
            if side < 2 {
                break;
            }
            let next = side / 2;
            let from = if level == 1 { base } else { &*src };
            downsample_into(&from[..bytes(side)], side, side, &mut dst[..bytes(next)]);
            each(level, next, &dst[..bytes(next)]);
            std::mem::swap(&mut dst, &mut src);
            side = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_mips_do_not_weigh_by_alpha() {
        let base = Image {
            width: 2,
            height: 2,
            rgba: vec![
                100, 0, 255, 0, 200, 0, 255, 255, //
                100, 0, 255, 0, 200, 0, 255, 255,
            ],
        };
        let chain = data_mip_chain(&base, 4);
        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0], base);
        assert_eq!(chain[1].rgba, [150, 0, 255, 128]);
        assert_eq!(data_mip_chain(&base, 0).len(), 1);
    }

    #[test]
    fn checker_atlas_is_consistent() {
        let atlas = checker_atlas();
        assert_eq!(
            atlas.image.rgba.len(),
            (atlas.image.width * atlas.image.height * 4) as usize
        );
        for name in render_tables().texture_names().iter().skip(1) {
            assert!(atlas.tiles.contains_key(name), "{name}");
        }
    }

    #[test]
    fn overlay_and_cutout_have_transparency() {
        assert_eq!(pixel("grass_side_overlay", 0, 8)[3], 0);
        assert_eq!(pixel("grass_side_overlay", 0, 0)[3], 255);
        assert_eq!(pixel("leaves_oak", CELL, 0)[3], 0);
        assert_eq!(pixel("stone", CELL, 0)[3], 255);
        assert_eq!(pixel("water_still", 0, 0)[3], 170);
    }

    #[test]
    fn checker_atlas_has_opaque_leaves() {
        let atlas = checker_atlas();
        assert!(atlas.tiles.contains_key("leaves_oak"));
        assert!(atlas.tiles.contains_key("leaves_oak_opaque"));
        for y in 0..TILE {
            for x in 0..TILE {
                assert_eq!(cell_pixel("leaves_oak_opaque", x, y)[3], 255);
            }
        }
        assert_eq!(cell_pixel("leaves_oak", CELL, 0)[3], 0);
    }

    fn solid_image(size: u32, rgba: [u8; 4]) -> Image {
        Image {
            width: size,
            height: size,
            rgba: rgba.repeat((size * size) as usize),
        }
    }

    #[test]
    fn tile_mips_match_the_atlas_chain() {
        let atlas = Image {
            width: 8,
            height: 8,
            rgba: (0..8 * 8 * 4).map(|i| (i * 37 % 251) as u8).collect(),
        };
        let mut tile = Vec::new();
        for y in 0..4 {
            for x in 0..4 {
                let i = ((y * 8 + x) * 4) as usize;
                tile.extend_from_slice(&atlas.rgba[i..i + 4]);
            }
        }
        let chain = mip_chain(&atlas, 3);
        let mut seen = Vec::new();
        TileMips::default().for_each_level(&tile, 4, 3, |level, size, rgba| {
            seen.push((level, size, rgba.to_vec()));
        });
        assert_eq!(seen.len(), 2);
        for (level, size, rgba) in seen {
            let expected = &chain[level as usize];
            for y in 0..size {
                for x in 0..size {
                    for c in 0..4 {
                        let got = rgba[((y * size + x) * 4 + c) as usize];
                        let want = expected.rgba[((y * expected.width + x) * 4 + c) as usize];
                        assert_eq!(got, want, "level {level} at {x},{y}");
                    }
                }
            }
        }
    }

    /// The rule the fast paths must match: weighted by alpha, or the plain mean when all is clear.
    fn reference(group: [[u8; 4]; 4]) -> [u8; 4] {
        let sum_a: u32 = group.iter().map(|p| u32::from(p[3])).sum();
        std::array::from_fn(|c| {
            if c == 3 {
                return ((sum_a + 2) / 4) as u8;
            }
            let sum = |weight: fn(&[u8; 4]) -> u32| -> u32 {
                group.iter().map(|p| u32::from(p[c]) * weight(p)).sum()
            };
            let value = (sum(|p| u32::from(p[3])) + sum_a / 2)
                .checked_div(sum_a)
                .unwrap_or((sum(|_| 1) + 2) / 4);
            value as u8
        })
    }

    #[test]
    fn averages_match_the_weighted_rule() {
        let mut seed = 0x1234_5678u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };
        for round in 0..4096 {
            let mut group: [[u8; 4]; 4] = std::array::from_fn(|_| std::array::from_fn(|_| next()));
            match round % 4 {
                0 => group.iter_mut().for_each(|p| p[3] = 255),
                1 => group.iter_mut().for_each(|p| p[3] = 0),
                2 => {
                    let alpha = next();
                    group.iter_mut().for_each(|p| p[3] = alpha);
                }
                _ => {}
            }
            assert_eq!(average(group), reference(group), "{group:?}");
        }
        assert_eq!(average([[255; 4]; 4]), [255; 4]);
    }

    #[test]
    fn large_pictures_downsample_the_same_in_parallel() {
        let (width, height) = (1024u32, 1030u32);
        let src = Image {
            width,
            height,
            rgba: (0..width * height * 4)
                .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
                .collect(),
        };
        let half = downsample(&src);
        assert_eq!((half.width, half.height), (512, 515));
        assert!(half.rgba.len() / 4 >= PARALLEL_TEXELS);
        let mut serial = vec![[0u8; 4]; 512 * 515];
        downsample_rows(
            src.rgba.as_chunks::<4>().0,
            (width as usize, height as usize),
            0,
            &mut serial,
        );
        assert_eq!(half.rgba, serial.as_flattened());
    }

    #[test]
    fn odd_and_thin_pictures_repeat_their_last_line() {
        let column = Image {
            width: 1,
            height: 3,
            rgba: vec![10, 0, 0, 255, 20, 0, 0, 255, 90, 0, 0, 255],
        };
        let half = downsample(&column);
        assert_eq!((half.width, half.height), (1, 1));
        assert_eq!(half.rgba, vec![15, 0, 0, 255]);
        let line = Image {
            width: 3,
            height: 1,
            rgba: column.rgba,
        };
        assert_eq!(downsample(&line).rgba, vec![15, 0, 0, 255]);
    }

    #[test]
    fn mip_chain_does_not_copy_the_picture() {
        let base = solid_image(8, [1, 2, 3, 255]);
        let chain = mip_chain(&base, 2);
        assert!(matches!(chain[0], Cow::Borrowed(_)));
        assert!(matches!(chain[1], Cow::Owned(_)));
    }

    #[test]
    fn mip_chain_halves_down_to_one_texel() {
        let base = solid_image(16, [9, 9, 9, 255]);
        let chain = mip_chain(&base, 4);
        let sizes: Vec<u32> = chain.iter().map(|i| i.width).collect();
        assert_eq!(sizes, vec![16, 8, 4, 2, 1]);
        assert_eq!(mip_chain(&base, 0).len(), 1);
        assert_eq!(mip_chain(&base, 8).len(), 5);
    }

    #[test]
    fn mip_average_of_four_opaque_texels() {
        let base = Image {
            width: 2,
            height: 2,
            rgba: vec![
                10, 0, 0, 255, 20, 0, 0, 255, //
                30, 0, 0, 255, 40, 0, 0, 255,
            ],
        };
        let chain = mip_chain(&base, 1);
        assert_eq!(chain.len(), 2);
        assert_eq!((chain[1].width, chain[1].height), (1, 1));
        assert_eq!(chain[1].rgba, vec![25, 0, 0, 255]);
    }

    #[test]
    fn mip_transparent_texels_do_not_darken_edges() {
        let base = Image {
            width: 2,
            height: 2,
            rgba: vec![
                255, 255, 255, 255, 0, 0, 0, 0, //
                255, 255, 255, 255, 255, 255, 255, 255,
            ],
        };
        let chain = mip_chain(&base, 1);
        assert_eq!(chain[1].rgba[3], 191);
        assert_eq!(chain[1].rgba[0], 255);
        assert_eq!(chain[1].rgba[1], 255);
        assert_eq!(chain[1].rgba[2], 255);
    }

    #[test]
    fn mip_fully_transparent_group_stays_transparent() {
        let base = solid_image(2, [7, 8, 9, 0]);
        let chain = mip_chain(&base, 1);
        assert_eq!(chain[1].rgba, vec![7, 8, 9, 0]);
    }
}
