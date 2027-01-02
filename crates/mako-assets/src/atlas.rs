use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::{BlockAtlas, Error, Image, Result, UvRect};

/// The side of one page of the block atlas. A taller atlas is several pages, one below another.
pub const MAX_ATLAS_SIZE: u32 = 8192;
/// The most pages an atlas has: 2 GiB of texels, without the smaller copies.
pub const MAX_ATLAS_PAGES: u32 = 8;
const DEFAULT_ATLAS_PAGES: u32 = 4;

static ATLAS_PAGES: AtomicU32 = AtomicU32::new(DEFAULT_ATLAS_PAGES);

/// How many pages the machine can hold. The renderer says so before the first atlas is packed, and
/// again once it knows the graphics card.
pub fn set_atlas_pages(pages: u32) {
    ATLAS_PAGES.store(pages.clamp(1, MAX_ATLAS_PAGES), Ordering::Relaxed);
}

pub fn atlas_pages() -> u32 {
    ATLAS_PAGES.load(Ordering::Relaxed)
}

/// The smallest size a pack's textures are cut down to so that the atlas fits.
pub(crate) const SMALLEST_CUT: u32 = 16;

/// The room of the smallest texture in an atlas packed by size.
const SMALLEST_CELL: u64 = 16;

const GUTTER: u32 = 1 << crate::MIP_LEVELS;
const LARGEST_GUTTERED_SIDE: u32 = 4096;

pub fn pack_atlas(tiles: Vec<(String, Image)>) -> Result<BlockAtlas> {
    let tiles = tiles
        .into_iter()
        .map(|(name, image)| (name, Cow::Owned(image)))
        .collect();
    pack_tiles(tiles, MAX_ATLAS_SIZE, atlas_pages(), true, 0)
}

/// Like [`pack_atlas`], but every texture keeps its own size, so that its smaller copies start
/// from its own pixels, and takes only the room it needs.
pub(crate) fn pack_atlas_unscaled(tiles: Vec<(String, Image)>) -> Result<BlockAtlas> {
    let tiles = tiles
        .into_iter()
        .map(|(name, image)| (name, Cow::Owned(image)))
        .collect();
    pack_tiles(tiles, MAX_ATLAS_SIZE, atlas_pages(), false, GUTTER)
}

#[cfg(test)]
fn pack_with_limit(
    tiles: Vec<(String, Image)>,
    max_size: u32,
    fill_cells: bool,
) -> Result<BlockAtlas> {
    let tiles = tiles
        .into_iter()
        .map(|(name, image)| (name, Cow::Owned(image)))
        .collect();
    pack_tiles(tiles, max_size, 1, fill_cells, 0)
}

/// Packs tiles that may be borrowed, so that decoded textures the caller keeps are not held twice.
/// `fill_cells` scales all of them to one size where that fits one page; else each keeps its own,
/// on up to `pages` pages of `max_size`.
pub(crate) fn pack_tiles(
    mut tiles: Vec<(String, Cow<'_, Image>)>,
    max_size: u32,
    pages: u32,
    fill_cells: bool,
    gutter: u32,
) -> Result<BlockAtlas> {
    tiles.sort_by(|a, b| a.0.cmp(&b.0));

    let mut frames = Vec::with_capacity(tiles.len());
    for (name, image) in tiles {
        match first_frame_cow(image) {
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
        let mut image = Image::clone(frame);
        for pixel in image.rgba.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        opaque_leaves.push((opaque_name, Cow::Owned(image)));
    }
    frames.extend(opaque_leaves);

    let largest = frames
        .iter()
        .map(|(_, f)| f.width)
        .max()
        .ok_or_else(|| Error::UnsupportedImage("no usable block textures".to_string()))?;

    let widths: Vec<u32> = frames.iter().map(|(_, f)| f.width).collect();
    let most = max_size.min(LARGEST_GUTTERED_SIDE);
    let guttered = (gutter > 0)
        .then(|| place_by_size(&widths, largest, most, gutter))
        .filter(|&(side, size, _)| size == largest && side <= u64::from(most));
    let gutter = if guttered.is_some() { gutter } else { 0 };
    let square = |(side, size, places): (u64, u32, Vec<[u32; 3]>)| (side, side, size, places);
    let cells_fit = fill_cells
        && (pages <= 1 || atlas_side(columns(widths.len()), largest) <= u64::from(max_size));
    let (width, height, tile_size, places) = match guttered {
        Some(placed) => square(placed),
        None if cells_fit => square(place_in_cells(&widths, largest, max_size)),
        None => {
            let one = place_by_size(&widths, largest, max_size, 0);
            if pages <= 1 || (one.1 == largest && one.0 <= u64::from(max_size)) {
                square(one)
            } else {
                place_in_pages(&widths, largest, max_size, pages)
            }
        }
    };
    if tile_size < largest {
        log::warn!("textures of {largest} pixels do not fit the atlas, {tile_size} are kept");
    }
    if width > u64::from(max_size) || height > u64::from(max_size) * u64::from(pages) {
        return Err(Error::UnsupportedImage(format!(
            "atlas of {width}x{height} exceeds {pages} pages of {max_size}"
        )));
    }
    let (width, height) = (width as u32, height as u32);

    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    let mut uvs = HashMap::with_capacity(frames.len());
    let (across, down) = (width as f32, height as f32);

    for ((name, frame), [x0, y0, size]) in frames.into_iter().zip(places) {
        blit_scaled(&mut rgba, width, &frame, size, x0, y0);
        uvs.insert(
            name,
            UvRect {
                u0: (x0 as f32 + 0.5) / across,
                v0: (y0 as f32 + 0.5) / down,
                u1: ((x0 + size) as f32 - 0.5) / across,
                v1: ((y0 + size) as f32 - 0.5) / down,
            },
        );
    }

    Ok(BlockAtlas {
        image: Image {
            width,
            height,
            rgba,
        },
        tiles: uvs,
        mips: None,
        gutter,
        shrunk: (tile_size < largest).then_some([largest, tile_size]),
    })
}

/// Rows of textures across pages of `page`, the largest first. Every cell is a power of two and no
/// larger one follows a smaller one, so no texture crosses from a page into the next. Returns the
/// width and height of all pages, the largest size kept and the places.
fn place_in_pages(
    widths: &[u32],
    largest: u32,
    page: u32,
    pages: u32,
) -> (u64, u64, u32, Vec<[u32; 3]>) {
    let mut order: Vec<usize> = (0..widths.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(widths[i]));
    let page = u64::from(page);
    let mut limit = largest;
    loop {
        let mut places = vec![[0; 3]; widths.len()];
        let (mut x, mut y, mut row) = (0, 0, 0);
        for &i in &order {
            let size = widths[i].min(limit);
            let cell = u64::from(size).next_power_of_two().max(SMALLEST_CELL);
            if x + cell > page {
                (x, y) = (0, y + row);
                row = 0;
            }
            row = row.max(cell);
            places[i] = [x as u32, y as u32, size];
            x += cell;
        }
        let used = (y + row).div_ceil(page);
        if used <= u64::from(pages) || limit / 2 < SMALLEST_CUT {
            return (page, used * page, limit, places);
        }
        limit /= 2;
    }
}

/// Every texture scaled to one size, row by row. Returns the atlas side, that size and the
/// corner and size of each texture.
fn place_in_cells(widths: &[u32], largest: u32, max_size: u32) -> (u64, u32, Vec<[u32; 3]>) {
    let size = fitting_tile_size(widths.len(), largest, max_size);
    let cols = columns(widths.len());
    let place = |index: u32| [index % cols as u32 * size, index / cols as u32 * size, size];
    let places = (0..widths.len() as u32).map(place).collect();
    (atlas_side(cols, size), size, places)
}

/// Every texture at its own size, the largest first. Corners are multiples of 16, so they stay
/// whole in the smaller copies.
fn place_by_size(
    widths: &[u32],
    largest: u32,
    max_size: u32,
    gutter: u32,
) -> (u64, u32, Vec<[u32; 3]>) {
    let mut order: Vec<usize> = (0..widths.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(widths[i]));
    let mut limit = largest;
    loop {
        let cell = |i: usize| {
            u64::from(widths[i].min(limit))
                .next_power_of_two()
                .max(SMALLEST_CELL)
                + 2 * u64::from(gutter)
        };
        let mut side = u64::from(limit).next_power_of_two().max(SMALLEST_CELL);
        let mut places = vec![[0; 3]; widths.len()];
        let used = loop {
            let (mut x, mut y, mut row) = (0, 0, 0);
            for &i in &order {
                let cell = cell(i);
                if x + cell > side {
                    (x, y) = (0, y + row);
                    row = 0;
                }
                row = row.max(cell);
                places[i] = [x as u32 + gutter, y as u32 + gutter, widths[i].min(limit)];
                x += cell;
            }
            if y + row <= side {
                break side;
            }
            side *= 2;
        };
        if used <= u64::from(max_size) || limit / 2 < SMALLEST_CUT {
            return (used, limit, places);
        }
        limit /= 2;
    }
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

/// A block texture (one frame or a strip of them) no wider than `side`, which is a power of two.
pub(crate) fn cut_to(image: Image, side: u32) -> Image {
    if image.width <= side || !image.height.is_multiple_of(image.width) {
        return image;
    }
    let height = image.height / image.width * side;
    crate::resample(&image, side, height)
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

fn first_frame_cow(image: Cow<'_, Image>) -> Option<Cow<'_, Image>> {
    let image = match image {
        Cow::Owned(image) => return first_frame(image).map(Cow::Owned),
        Cow::Borrowed(image) => image,
    };
    let (w, h) = (image.width, image.height);
    if w == 0 || h < w || h % w != 0 {
        return None;
    }
    if h == w {
        return Some(Cow::Borrowed(image));
    }
    let rgba = image.rgba.get(..w as usize * w as usize * 4)?.to_vec();
    Some(Cow::Owned(Image {
        width: w,
        height: w,
        rgba,
    }))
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
    fn unscaled_tiles_keep_their_size_and_do_not_overlap() {
        let mut tiles: Vec<(String, Image)> = (0..70u8)
            .map(|i| (format!("t{i:02}"), solid(16, 16, [i, 0, 0, 255])))
            .collect();
        tiles.push(("big".to_string(), solid(64, 64, [200, 0, 0, 255])));
        tiles.push(("mid".to_string(), solid(32, 32, [201, 0, 0, 255])));
        tiles.push(("tiny".to_string(), solid(8, 8, [202, 0, 0, 255])));
        let atlas = pack_atlas_unscaled(tiles.clone()).unwrap();
        assert_eq!(atlas.image.width, 512);
        assert_eq!(atlas.gutter, 16);
        for (name, image) in &tiles {
            let (x, y, size) = crate::animation::tile_origin(&atlas, name).unwrap();
            assert_eq!(size, image.width, "{name}");
            assert!(x.is_multiple_of(16) && y.is_multiple_of(16), "{name}");
            for (dx, dy) in [(0, 0), (size - 1, 0), (0, size - 1), (size - 1, size - 1)] {
                assert_eq!(pixel(&atlas, x + dx, y + dy)[0], image.rgba[0], "{name}");
            }
        }
    }

    #[test]
    fn unscaled_tiles_are_cut_down_to_fit() {
        let tiles = (0..5)
            .map(|i| (format!("t{i}"), solid(64, 64, [1, 0, 0, 255])))
            .collect();
        let atlas = pack_with_limit(tiles, 128, false).unwrap();
        assert_eq!(atlas.image.width, 128);
        assert_eq!(crate::animation::tile_origin(&atlas, "t4").unwrap().2, 32);
    }

    #[test]
    fn textures_too_large_for_a_gutter_keep_the_tight_layout() {
        let tiles = (0..7300)
            .map(|i| (format!("t{i:04}"), solid(16, 16, [1, 0, 0, 255])))
            .collect();
        let atlas = pack_atlas_unscaled(tiles).unwrap();
        assert_eq!(atlas.gutter, 0);
        assert_eq!(atlas.image.width, 2048);
        let first = crate::animation::tile_origin(&atlas, "t0000").unwrap();
        assert_eq!(first, (0, 0, 16));
    }

    #[test]
    fn textures_too_large_for_one_page_go_onto_several() {
        let tiles: Vec<(String, Cow<'_, Image>)> = (0..9u8)
            .map(|i| (format!("t{i}"), Cow::Owned(solid(64, 64, [i, 0, 0, 255]))))
            .chain([("u".to_string(), Cow::Owned(solid(16, 16, [99, 0, 0, 255])))])
            .collect();
        let atlas = pack_tiles(tiles.clone(), 128, 4, true, 0).unwrap();
        assert_eq!((atlas.image.width, atlas.image.height), (128, 384));
        assert_eq!(atlas.shrunk, None);
        for (name, image) in &tiles {
            let (x, y, size) = crate::animation::tile_origin(&atlas, name).unwrap();
            assert_eq!(size, image.width, "{name}");
            assert_eq!(y / 128, (y + size - 1) / 128, "{name}");
            assert_eq!(pixel(&atlas, x, y)[0], image.rgba[0], "{name}");
        }
        let two = pack_tiles(tiles.clone(), 128, 2, true, 0).unwrap();
        assert_eq!((two.image.width, two.image.height), (128, 128));
        assert_eq!(two.shrunk, Some([64, 32]));
        let none = pack_tiles(tiles, 16, 1, true, 0);
        assert!(none.is_err());
    }

    #[test]
    fn rejects_empty_and_oversized() {
        assert!(pack_atlas(Vec::new()).is_err());
        let tiles = (0..5)
            .map(|i| (format!("t{i}"), solid(4, 4, [0, 0, 0, 255])))
            .collect();
        assert!(pack_with_limit(tiles, 8, true).is_err());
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
}
