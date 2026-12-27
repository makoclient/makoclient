use std::collections::HashMap;

use crate::{BlockAtlas, Error, Image, MipFilter, Result, UvRect};

pub const MAX_ATLAS_SIZE: u32 = 8192;

/// The smallest size a pack's textures are cut down to so that the atlas fits.
const SMALLEST_CUT: u32 = 16;

pub fn pack_atlas(tiles: Vec<(String, Image)>) -> Result<BlockAtlas> {
    pack_with_limit(tiles, MAX_ATLAS_SIZE)
}

/// Vanilla 1.8.9 pulls texture coordinates in by this many texels against bleeding.
const NATIVE_INSET: f32 = 0.01;

/// Packs every texture at its own size, so mip levels fall where they do in the real 1.8.9 client.
pub fn pack_native_atlas(tiles: Vec<(String, Image)>) -> Result<BlockAtlas> {
    let mut cells: Vec<(u32, String, Image)> = usable_frames(tiles)
        .into_iter()
        .map(|(name, image)| (image.width.next_power_of_two(), name, image))
        .collect();
    cells.sort_by_key(|cell| std::cmp::Reverse(cell.0));
    let unit = cells
        .last()
        .map(|cell| cell.0)
        .ok_or_else(|| Error::UnsupportedImage("no usable block textures".to_string()))?;
    let units = |cell: u32| u64::from(cell / unit).pow(2);
    let mut side = unit;
    while u64::from(side / unit).pow(2) < cells.iter().map(|cell| units(cell.0)).sum() {
        side *= 2;
    }
    if side > MAX_ATLAS_SIZE {
        return Err(Error::UnsupportedImage(format!(
            "atlas of {side}x{side} exceeds {MAX_ATLAS_SIZE}"
        )));
    }
    let mut rgba = vec![0u8; side as usize * side as usize * 4];
    let mut rects = HashMap::with_capacity(cells.len());
    let mut next = 0u64;
    for (cell, name, image) in cells {
        // Along the Z-order curve, largest first, every cell lands on a multiple of its own size.
        let (x, y) = (even_bits(next) * unit, even_bits(next >> 1) * unit);
        next += units(cell);
        blit_scaled(&mut rgba, side, &image, cell, x, y);
        let low = |at: u32| (at as f32 + NATIVE_INSET) / side as f32;
        let high = |at: u32| ((at + cell) as f32 - NATIVE_INSET) / side as f32;
        let rect = UvRect {
            u0: low(x),
            v0: low(y),
            u1: high(x),
            v1: high(y),
        };
        rects.insert(name, rect);
    }
    Ok(BlockAtlas {
        image: Image {
            width: side,
            height: side,
            rgba,
        },
        tiles: rects,
        mips: MipFilter::Gamma,
    })
}

fn even_bits(value: u64) -> u32 {
    (0..32).fold(0, |out, bit| out | ((value >> (2 * bit) & 1) as u32) << bit)
}

fn usable_frames(mut tiles: Vec<(String, Image)>) -> Vec<(String, Image)> {
    tiles.sort_by(|a, b| a.0.cmp(&b.0));

    let mut frames = Vec::with_capacity(tiles.len());
    for (name, image) in tiles {
        match first_frame(image) {
            Some(frame) => frames.push((name, frame)),
            None => log::warn!("skipping texture {name}: not square and not an animation strip"),
        }
    }

    frames.retain(|(name, f)| {
        let ok = f.width <= crate::MAX_IMAGE_SIZE;
        if !ok {
            log::warn!(
                "skipping texture {name}: larger than {}",
                crate::MAX_IMAGE_SIZE
            );
        }
        ok
    });
    frames
}

fn pack_with_limit(tiles: Vec<(String, Image)>, max_size: u32) -> Result<BlockAtlas> {
    let mut frames = usable_frames(tiles);

    let mut opaque_leaves = Vec::new();
    for (name, frame) in &frames {
        let is_leaves = name.starts_with("leaves_") || name.ends_with("_leaves");
        if !is_leaves || name.ends_with("_opaque") {
            continue;
        }
        let opaque_name = format!("{name}_opaque");
        if frames
            .binary_search_by(|(n, _)| n.as_str().cmp(opaque_name.as_str()))
            .is_ok()
        {
            continue;
        }
        let mut image = frame.clone();
        // The 1.21 jar's leaf textures are black where they are clear. The real client's fast
        // leaves show those pixels as a dark leaf colour, about 0.41 of the texture's mean
        // (pale oak and oak frames of the oracle), not as black holes. 1.8.9 (`leaves_*`) keeps
        // its colour data as it is.
        let fill = name.ends_with("_leaves").then(|| clear_fill(&image));
        for pixel in image.rgba.as_chunks_mut::<4>().0 {
            if let (0, Some(fill)) = (pixel[3], fill) {
                pixel[..3].copy_from_slice(&fill);
            }
            pixel[3] = 255;
        }
        opaque_leaves.push((opaque_name, image));
    }
    frames.extend(opaque_leaves);

    let largest = frames
        .iter()
        .map(|(_, f)| f.width)
        .max()
        .ok_or_else(|| Error::UnsupportedImage("no usable block textures".to_string()))?;

    let tile_size = fitting_tile_size(frames.len(), largest, max_size);
    if tile_size < largest {
        log::warn!("textures of {largest} pixels do not fit the atlas, {tile_size} are kept");
    }
    let cols = columns(frames.len());
    let side = atlas_side(cols, tile_size);
    if side > u64::from(max_size) {
        return Err(Error::UnsupportedImage(format!(
            "atlas of {side}x{side} exceeds {max_size}"
        )));
    }
    let side = side as u32;
    let cols = cols as u32;

    let mut rgba = vec![0u8; side as usize * side as usize * 4];
    let mut uvs = HashMap::with_capacity(frames.len());
    let atlas_size = side as f32;

    for (index, (name, frame)) in frames.iter().enumerate() {
        let index = index as u32;
        let x0 = (index % cols) * tile_size;
        let y0 = (index / cols) * tile_size;
        blit_scaled(&mut rgba, side, frame, tile_size, x0, y0);
        uvs.insert(
            name.clone(),
            UvRect {
                u0: (x0 as f32 + 0.5) / atlas_size,
                v0: (y0 as f32 + 0.5) / atlas_size,
                u1: ((x0 + tile_size) as f32 - 0.5) / atlas_size,
                v1: ((y0 + tile_size) as f32 - 0.5) / atlas_size,
            },
        );
    }

    Ok(BlockAtlas {
        image: Image {
            width: side,
            height: side,
            rgba,
        },
        tiles: uvs,
        mips: MipFilter::AlphaWeighted,
    })
}

fn columns(count: usize) -> u64 {
    let count = count as u64;
    let floor = count.isqrt();
    floor + u64::from(floor * floor < count)
}

fn atlas_side(cols: u64, tile_size: u32) -> u64 {
    (cols * u64::from(tile_size)).next_power_of_two()
}

/// `wanted`, halved until `count` tiles of that size fit an atlas of `max_size`.
fn fitting_tile_size(count: usize, wanted: u32, max_size: u32) -> u32 {
    let cols = columns(count);
    let mut size = wanted;
    while size / 2 >= SMALLEST_CUT && atlas_side(cols, size) > u64::from(max_size) {
        size /= 2;
    }
    size
}

/// A block texture (one frame or a strip of them) at the size that `count` of them can have in
/// the atlas. Cutting it down before the atlas is built keeps a high-resolution pack within the
/// texture budget.
pub(crate) fn cut_to_fit(image: Image, count: usize) -> Image {
    let size = fitting_tile_size(count, image.width, MAX_ATLAS_SIZE);
    if size == image.width || !image.height.is_multiple_of(image.width) {
        return image;
    }
    let height = image.height / image.width * size;
    crate::resample(&image, size, height)
}

pub(crate) fn first_frame(image: Image) -> Option<Image> {
    let (w, h) = (image.width, image.height);
    if w == 0 || h < w || h % w != 0 {
        return None;
    }
    if h == w {
        return Some(image);
    }
    let mut rgba = image.rgba;
    rgba.truncate(w as usize * w as usize * 4);
    Some(Image {
        width: w,
        height: w,
        rgba,
    })
}

fn blit_scaled(dst: &mut [u8], dst_width: u32, src: &Image, tile_size: u32, x0: u32, y0: u32) {
    if src.width == tile_size && src.height >= tile_size {
        let row_bytes = tile_size as usize * 4;
        let dst_stride = dst_width as usize * 4;
        let x_bytes = x0 as usize * 4;
        for y in 0..tile_size as usize {
            let s = y * row_bytes;
            let d = (y0 as usize + y) * dst_stride + x_bytes;
            dst[d..d + row_bytes].copy_from_slice(&src.rgba[s..s + row_bytes]);
        }
        return;
    }
    let sw = u64::from(src.width);
    let ts = u64::from(tile_size);
    for y in 0..tile_size {
        let sy = (u64::from(y) * sw / ts) as usize;
        for x in 0..tile_size {
            let sx = (u64::from(x) * sw / ts) as usize;
            let s = (sy * src.width as usize + sx) * 4;
            let d = ((y0 + y) as usize * dst_width as usize + (x0 + x) as usize) * 4;
            dst[d..d + 4].copy_from_slice(&src.rgba[s..s + 4]);
        }
    }
}

/// How much of the mean opaque colour fast leaves show in place of the clear pixels (measured
/// against the real 1.21.11 client's fast graphics).
const CLEAR_FILL: f32 = 0.41;

/// The colour that replaces the clear pixels of a leaf texture in its opaque variant.
fn clear_fill(image: &Image) -> [u8; 3] {
    let mut sum = [0u64; 3];
    let mut count = 0u64;
    for pixel in image.rgba.as_chunks::<4>().0 {
        if pixel[3] > 0 {
            for (total, channel) in sum.iter_mut().zip(pixel) {
                *total += u64::from(*channel);
            }
            count += 1;
        }
    }
    if count == 0 {
        return [0; 3];
    }
    sum.map(|total| (total as f32 / count as f32 * CLEAR_FILL).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Image {
        Image {
            width: w,
            height: h,
            rgba: rgba.repeat((w * h) as usize),
        }
    }

    fn pixel(atlas: &BlockAtlas, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * atlas.image.width + x) * 4) as usize;
        [
            atlas.image.rgba[i],
            atlas.image.rgba[i + 1],
            atlas.image.rgba[i + 2],
            atlas.image.rgba[i + 3],
        ]
    }

    #[test]
    fn packs_into_power_of_two_with_inset_uvs() {
        let atlas = pack_atlas(vec![
            ("b".to_string(), solid(16, 16, [2, 0, 0, 255])),
            ("a".to_string(), solid(16, 16, [1, 0, 0, 255])),
            ("c".to_string(), solid(16, 16, [3, 0, 0, 255])),
        ])
        .unwrap();
        assert_eq!(atlas.image.width, 32);
        assert_eq!(atlas.image.height, 32);
        assert_eq!(atlas.tiles.len(), 3);
        let a = atlas.tiles["a"];
        assert_eq!(a.u0, 0.5 / 32.0);
        assert_eq!(a.v0, 0.5 / 32.0);
        assert_eq!(a.u1, 15.5 / 32.0);
        assert_eq!(a.v1, 15.5 / 32.0);
        let c = atlas.tiles["c"];
        assert_eq!(c.u0, 0.5 / 32.0);
        assert_eq!(c.v0, 16.5 / 32.0);
        assert_eq!(pixel(&atlas, 0, 0), [1, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 16, 0), [2, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 0, 16), [3, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 16, 16), [0, 0, 0, 0]);
    }

    #[test]
    fn native_atlas_keeps_sizes_and_aligns_every_cell() {
        let atlas = pack_native_atlas(vec![
            ("a".to_string(), solid(16, 16, [1, 0, 0, 255])),
            ("flow".to_string(), solid(32, 64, [2, 0, 0, 255])),
            ("b".to_string(), solid(16, 16, [3, 0, 0, 255])),
        ])
        .unwrap();
        assert_eq!(atlas.image.width, 64);
        for (name, side, red) in [("a", 16, 1), ("flow", 32, 2), ("b", 16, 3)] {
            let (x, y, size) = atlas.tiles[name].cell(64);
            assert_eq!((size, x % size, y % size), (side, 0, 0));
            assert_eq!(pixel(&atlas, x, y)[0], red);
            assert_eq!(pixel(&atlas, x + size - 1, y + size - 1)[0], red);
        }
    }

    #[test]
    fn output_is_deterministic_regardless_of_input_order() {
        let tiles = vec![
            ("x".to_string(), solid(4, 4, [9, 9, 9, 255])),
            ("y".to_string(), solid(4, 4, [8, 8, 8, 255])),
            ("z".to_string(), solid(4, 4, [7, 7, 7, 255])),
        ];
        let mut reversed = tiles.clone();
        reversed.reverse();
        let one = pack_atlas(tiles).unwrap();
        let two = pack_atlas(reversed).unwrap();
        assert_eq!(one.image, two.image);
        for (name, uv) in &one.tiles {
            assert_eq!(*uv, two.tiles[name]);
        }
    }

    #[test]
    fn animation_strip_uses_first_frame() {
        let mut strip = solid(2, 2, [10, 0, 0, 255]);
        strip.rgba.extend(solid(2, 4, [20, 0, 0, 255]).rgba);
        strip.height = 6;
        let atlas = pack_atlas(vec![("water".to_string(), strip)]).unwrap();
        assert_eq!(atlas.image.width, 2);
        assert_eq!(pixel(&atlas, 0, 0), [10, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 1, 1), [10, 0, 0, 255]);
    }

    #[test]
    fn skips_non_square_non_strip_images() {
        let atlas = pack_atlas(vec![
            ("ok".to_string(), solid(4, 4, [1, 1, 1, 255])),
            ("wide".to_string(), solid(8, 4, [1, 1, 1, 255])),
            ("odd".to_string(), solid(4, 6, [1, 1, 1, 255])),
        ])
        .unwrap();
        assert_eq!(atlas.tiles.len(), 1);
        assert!(atlas.tiles.contains_key("ok"));
    }

    #[test]
    fn smaller_tiles_are_scaled_up_nearest() {
        let small = Image {
            width: 2,
            height: 2,
            rgba: vec![
                1, 0, 0, 255, 2, 0, 0, 255, //
                3, 0, 0, 255, 4, 0, 0, 255,
            ],
        };
        let atlas = pack_atlas(vec![
            ("big".to_string(), solid(4, 4, [9, 0, 0, 255])),
            ("small".to_string(), small),
        ])
        .unwrap();
        assert_eq!(atlas.image.width, 8);
        assert_eq!(pixel(&atlas, 4, 0), [1, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 5, 1), [1, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 6, 1), [2, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 4, 3), [3, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 7, 3), [4, 0, 0, 255]);
    }

    #[test]
    fn rejects_empty_and_oversized() {
        assert!(pack_atlas(Vec::new()).is_err());
        let tiles = (0..5)
            .map(|i| (format!("t{i}"), solid(4, 4, [0, 0, 0, 255])))
            .collect();
        assert!(pack_with_limit(tiles, 8).is_err());
    }

    fn tile_pixel(atlas: &BlockAtlas, name: &str, dx: u32, dy: u32) -> [u8; 4] {
        let rect = atlas.tiles[name];
        let side = atlas.image.width as f32;
        let x0 = (rect.u0 * side - 0.5).round() as u32;
        let y0 = (rect.v0 * side - 0.5).round() as u32;
        pixel(atlas, x0 + dx, y0 + dy)
    }

    #[test]
    fn synthesizes_opaque_leaves_when_missing() {
        let mut leaf = solid(4, 4, [5, 9, 5, 255]);
        for i in 0..8 {
            leaf.rgba[i * 4 + 3] = 0;
        }
        let atlas = pack_atlas(vec![("leaves_oak".to_string(), leaf)]).unwrap();
        assert!(atlas.tiles.contains_key("leaves_oak"));
        assert!(atlas.tiles.contains_key("leaves_oak_opaque"));
        assert_eq!(tile_pixel(&atlas, "leaves_oak", 0, 0)[3], 0);
        assert_eq!(tile_pixel(&atlas, "leaves_oak_opaque", 0, 0)[3], 255);
        assert_eq!(tile_pixel(&atlas, "leaves_oak_opaque", 0, 0)[0], 5);
        assert_eq!(tile_pixel(&atlas, "leaves_oak_opaque", 3, 3)[3], 255);
    }

    #[test]
    fn keeps_provided_opaque_leaves() {
        let atlas = pack_atlas(vec![
            ("leaves_oak".to_string(), solid(4, 4, [5, 9, 5, 255])),
            ("leaves_oak_opaque".to_string(), solid(4, 4, [1, 2, 3, 255])),
        ])
        .unwrap();
        assert_eq!(atlas.tiles.len(), 2);
        assert_eq!(
            tile_pixel(&atlas, "leaves_oak_opaque", 0, 0),
            [1, 2, 3, 255]
        );
    }

    #[test]
    fn non_leaf_tiles_get_no_opaque_variant() {
        let atlas = pack_atlas(vec![("stone".to_string(), solid(4, 4, [7, 7, 7, 255]))]).unwrap();
        assert_eq!(atlas.tiles.len(), 1);
        assert!(!atlas.tiles.contains_key("stone_opaque"));
    }

    #[test]
    fn synthesizes_opaque_leaves_for_modern_leaf_names() {
        let mut leaf = solid(4, 4, [3, 8, 4, 255]);
        leaf.rgba[3] = 0;
        let atlas = pack_atlas(vec![("oak_leaves".to_string(), leaf)]).unwrap();
        assert!(atlas.tiles.contains_key("oak_leaves"));
        assert!(atlas.tiles.contains_key("oak_leaves_opaque"));
        assert_eq!(tile_pixel(&atlas, "oak_leaves", 0, 0)[3], 0);
        assert_eq!(tile_pixel(&atlas, "oak_leaves_opaque", 0, 0)[3], 255);
    }

    #[test]
    fn modern_fast_leaves_fill_clear_pixels_with_a_dark_leaf_colour() {
        let mut leaf = solid(4, 4, [100, 200, 50, 255]);
        for i in 0..4 {
            leaf.rgba[i * 4..i * 4 + 4].copy_from_slice(&[0, 0, 0, 0]);
        }
        let atlas = pack_atlas(vec![("oak_leaves".to_string(), leaf.clone())]).unwrap();
        assert_eq!(tile_pixel(&atlas, "oak_leaves", 0, 0)[3], 0);
        assert_eq!(
            tile_pixel(&atlas, "oak_leaves_opaque", 0, 0),
            [41, 82, 21, 255]
        );
        assert_eq!(
            tile_pixel(&atlas, "oak_leaves_opaque", 0, 1),
            [100, 200, 50, 255]
        );
        // 1.8.9 names keep the texture's own colour in the clear pixels.
        let old = pack_atlas(vec![("leaves_oak".to_string(), leaf)]).unwrap();
        assert_eq!(tile_pixel(&old, "leaves_oak_opaque", 0, 0), [0, 0, 0, 255]);
    }
}
