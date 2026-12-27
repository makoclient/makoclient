//! Where the 1.8.9 client puts the textures of blocks and items in its own atlas. The shine of
//! enchanted items lies over that atlas, so it starts at another spot on every item.

use std::collections::HashMap;

const TEXTURES: &str = "assets/minecraft/textures/";
const CELL: u32 = 16;
/// Files that no model of the client uses, so they are not in its atlas.
const UNUSED: [&str; 5] = [
    "blocks/flower_paeonia",
    "items/banner_base",
    "items/banner_overlay",
    "items/quiver",
    "items/ruby",
];
/// Textures of twice the size, which come first.
const BIG: [&str; 2] = ["blocks/lava_flow", "blocks/water_flow"];

/// The way from an icon in our atlas to the same texture in that of the client, by its corner.
#[derive(Debug, Default)]
pub struct ClientAtlas(HashMap<[u32; 2], [f32; 2]>);

/// The cell of the `index`th small texture: the atlas doubles in width, filled column by column,
/// and then in height, filled row by row.
fn cell(index: u32) -> [u32; 2] {
    // The big ones take the first eight cells of an atlas of four by four.
    let (mut width, mut height, mut start) = (4, 2, 0);
    loop {
        let (across, size) = if width <= height {
            (true, width * height)
        } else {
            (
                false,
                width * if width == 4 && height == 2 { 2 } else { height },
            )
        };
        let at = index - start;
        if at < size {
            return if across {
                [width + at / height, at % height]
            } else {
                [at % width, height + at / width]
            };
        }
        start += size;
        if across {
            width *= 2;
        } else {
            height += size / width;
        }
    }
}

/// Sorted names without the path and the ending, such as `blocks/stone`.
fn places<'a>(names: impl Iterator<Item = &'a str>) -> impl Iterator<Item = (&'a str, [f32; 2])> {
    let small = names.filter(|name| !UNUSED.contains(name) && !BIG.contains(name));
    small.zip(0..).map(|(name, index)| {
        let [x, y] = cell(index);
        (name, [(x * CELL) as f32, (y * CELL) as f32])
    })
}

impl ClientAtlas {
    /// `files`: every file of the jar.
    pub fn new(files: &[String], icons: &HashMap<String, [f32; 3]>) -> Self {
        let mut names: Vec<_> = files
            .iter()
            .filter_map(|file| {
                let name = file.strip_prefix(TEXTURES)?.strip_suffix(".png")?;
                let known = ["blocks/", "items/"]
                    .iter()
                    .any(|dir| name.starts_with(dir));
                known.then_some(name)
            })
            .collect();
        names.sort_unstable();
        names.dedup();
        Self(
            places(names.into_iter())
                .filter_map(|(name, [x, y])| {
                    let [u, v, _] = *icons.get(name)?;
                    Some(([u as u32, v as u32], [x - u, y - v]))
                })
                .collect(),
        )
    }

    pub fn shift(&self, [u, v, _]: [f32; 3]) -> Option<[f32; 2]> {
        self.0.get(&[u as u32, v as u32]).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_atlas_grows_to_the_right_and_then_down() {
        let cells = [0, 3, 4, 7, 8, 9, 24, 31, 32, 64];
        assert_eq!(
            cells.map(cell),
            [
                [0, 2],
                [3, 2],
                [0, 3],
                [3, 3],
                [4, 0],
                [4, 1],
                [0, 4],
                [7, 4],
                [0, 5],
                [9, 0]
            ]
        );
    }
}
