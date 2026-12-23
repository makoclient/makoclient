//! Light and ambient occlusion of 1.8.9 block faces, after the real client's block model renderer.
//! See docs/block-mesh-oracle.md.

use std::cell::RefCell;

use mako_world::{BlockState, SECTION_SIZE};

use crate::block_flags::{
    BARRIER, EMISSION_SHIFT, FLAG_CLEAR, FLAG_FULL_CUBE, FLAG_LEAVES, FLAG_NEIGHBOUR_LIGHT,
    FLAG_OCCLUDES, FLAG_OWN_CULLING, FLAG_SHADES, FLAG_SLAB, SPECIAL_LIGHT,
};

/// Smooth light looks one cell past the faced cell, and see-through cells take their neighbours' light.
pub const BORDER: usize = 2;
pub const PAD: usize = SECTION_SIZE + 2 * BORDER;
pub const PAD_LAYER: usize = PAD * PAD;
pub const PAD_VOLUME: usize = PAD * PAD * PAD;

/// Up, down, north, south, east, west.
pub const FACE_OFFSETS: [isize; 6] = [
    PAD_LAYER as isize,
    -(PAD_LAYER as isize),
    -(PAD as isize),
    PAD as isize,
    1,
    -1,
];
pub const POSITIVE_FACES: [bool; 6] = [true, false, false, true, true, false];
pub const FACE_NORMAL_AXIS: [usize; 6] = [1, 1, 2, 2, 0, 0];
pub const FACE_AXES: [[usize; 2]; 6] = [[0, 2], [0, 2], [0, 1], [0, 1], [1, 2], [1, 2]];
const AXIS_STEPS: [isize; 3] = [1, PAD_LAYER as isize, PAD as isize];

/// Light in 1/16 levels and the share of light that ambient occlusion takes away.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VertexLight {
    pub sky: u32,
    pub block: u32,
    pub shadow: f32,
}

impl VertexLight {
    pub const fn flat(level: u8) -> Self {
        Self {
            sky: (level >> 4) as u32 * 16,
            block: (level & 15) as u32 * 16,
            shadow: 0.0,
        }
    }
}

fn max_light(a: u8, b: u8) -> u8 {
    ((a >> 4).max(b >> 4) << 4) | (a & 15).max(b & 15)
}

/// Light at the four corners of a block face, by the low or high side on both [`FACE_AXES`].
pub type FaceCorners = [[VertexLight; 2]; 2];

/// The real client keeps the light of a cell as its first reader saw it. Liquids leave out the glow of
/// the block in the cell and all others count it, so for glowing cells darker than their glow the block
/// that is built first decides. Such cells are rare; `true` marks those first read by a liquid.
#[derive(Default)]
pub struct FirstReads(RefCell<Vec<(usize, bool)>>);

impl FirstReads {
    fn without_glow(&self, i: usize, liquid: bool) -> bool {
        let mut reads = self.0.borrow_mut();
        if let Some((_, first)) = reads.iter().find(|(cell, _)| *cell == i) {
            return *first;
        }
        reads.push((i, liquid));
        liquid
    }
}

pub struct Cells<'a> {
    pub padded: &'a [BlockState; PAD_VOLUME],
    pub light: &'a [u8; PAD_VOLUME],
    pub flags: &'a [u32],
    pub fancy: bool,
    pub first_reads: FirstReads,
    /// Draw all faces, as if there was nothing beside the blocks.
    pub uncovered: bool,
}

impl Cells<'_> {
    pub fn flags(&self, i: usize) -> u32 {
        self.flags[usize::from(self.padded[i].0)]
    }

    pub fn occludes(&self, i: usize) -> bool {
        let flags = self.flags(i);
        flags & FLAG_OCCLUDES != 0 || (!self.fancy && flags & FLAG_LEAVES != 0)
    }

    /// Whether the block is of a material that counts as solid for the height of liquids.
    pub fn is_solid(&self, i: usize) -> bool {
        let id = self.padded[i].id();
        id == BARRIER || !(self.flags(i) & FLAG_CLEAR != 0 || (8..=11).contains(&id))
    }

    pub fn is_full_cube(&self, i: usize) -> bool {
        self.flags(i) & FLAG_FULL_CUBE != 0
    }

    /// Whether opaque cubes hide every face of the block, whatever shape it has.
    pub fn is_buried(&self, i: usize) -> bool {
        !self.uncovered
            && self.flags(i) & FLAG_OWN_CULLING == 0
            && FACE_OFFSETS
                .iter()
                .all(|offset| self.occludes(i.wrapping_add_signed(*offset)))
    }

    fn cell_light(&self, i: usize) -> u8 {
        self.read(i, false)
    }

    fn read(&self, i: usize, liquid: bool) -> u8 {
        let level = self.light_at(i);
        let glow = (self.flags(i) >> EMISSION_SHIFT & 15) as u8;
        if glow <= level & 15 || self.first_reads.without_glow(i, liquid) {
            return level;
        }
        max_light(level, glow)
    }

    /// The light a block gets from a cell: a dark slab passes on the light of the cell below it.
    pub fn brightness(&self, i: usize) -> u8 {
        self.brightness_of(i, self.flags(i))
    }

    fn brightness_of(&self, i: usize, flags: u32) -> u8 {
        if flags & SPECIAL_LIGHT == 0 {
            return self.light[i];
        }
        let level = self.cell_light(i);
        if level == 0 && flags & FLAG_SLAB != 0 && i >= PAD_LAYER {
            return self.cell_light(i - PAD_LAYER);
        }
        level
    }

    /// Liquids take the brighter one of a cell and the cell above it.
    pub fn liquid_light(&self, i: usize) -> VertexLight {
        VertexLight::flat(max_light(
            self.read(i, true),
            self.read(i + PAD_LAYER, true),
        ))
    }

    /// Like [`Self::cell_light`] without the block's own glow.
    fn light_at(&self, i: usize) -> u8 {
        if self.flags(i) & FLAG_NEIGHBOUR_LIGHT == 0 {
            return self.light[i];
        }
        FACE_OFFSETS.iter().fold(0, |best, offset| {
            self.light
                .get(i.wrapping_add_signed(*offset))
                .map_or(best, |l| max_light(best, *l))
        })
    }

    /// Smooth light of one face of the block in cell `i`. `outward` faces lie on the block boundary and
    /// are lit by the cells in front of the block, the others by the cells around the block itself.
    pub fn smooth(&self, i: usize, face: usize, outward: bool) -> FaceCorners {
        let front = i.wrapping_add_signed(FACE_OFFSETS[face]);
        let base = if outward { front } else { i };
        let [t1, t2] = FACE_AXES[face].map(|axis| AXIS_STEPS[axis]);
        let level = self.light[base];
        let plain = |step: isize| {
            let cell = base.wrapping_add_signed(step);
            self.light[cell] == level && self.flags(cell) & (SPECIAL_LIGHT | FLAG_SHADES) == 0
        };
        let around = [0, -t1, t1, -t2, t2, -t1 - t2, t2 - t1, t1 - t2, t1 + t2];
        if outward && around.into_iter().all(plain) {
            return [[VertexLight::flat(level); 2]; 2];
        }
        let read = |cell: usize| {
            let flags = self.flags(cell);
            (self.brightness_of(cell, flags), flags & FLAG_SHADES != 0)
        };
        let side = |step: isize| {
            let cell = base.wrapping_add_signed(step);
            let beyond = cell.wrapping_add_signed(FACE_OFFSETS[face]);
            let open = self.flags(beyond) & FLAG_CLEAR != 0;
            let (light, shades) = read(cell);
            (light, shades, open)
        };
        let rows = [side(-t1), side(t1)];
        let columns = [side(-t2), side(t2)];
        let center = if outward || !self.occludes(front) {
            self.brightness(front)
        } else {
            self.brightness(i)
        };
        let center_shades = self.flags(base) & FLAG_SHADES != 0;
        std::array::from_fn(|a| {
            std::array::from_fn(|b| {
                let (row, column) = (rows[a], columns[b]);
                let (light, shaded) = if row.2 || column.2 {
                    let steps = [-t1, t1][a] + [-t2, t2][b];
                    let cell = base.wrapping_add_signed(steps);
                    read(cell)
                } else if face == 2 {
                    // Vanilla repeats the vertical neighbour on north faces, the first axis elsewhere.
                    (column.0, column.1)
                } else {
                    (row.0, row.1)
                };
                // Sky light in the upper half, block light in the lower one, so both add up at once.
                let spread = |l: u8| {
                    let l = u32::from(if l == 0 { center } else { l });
                    (l >> 4) << 16 | (l & 15)
                };
                let sum = spread(center) + spread(row.0) + spread(column.0) + spread(light);
                let count = [row.1, column.1, shaded, center_shades]
                    .map(u32::from)
                    .iter()
                    .sum::<u32>();
                VertexLight {
                    sky: (sum >> 16) * 4,
                    block: (sum & 0xFFFF) * 4,
                    shadow: count as f32 * 0.2,
                }
            })
        })
    }
}

/// Light inside a face at `(u, v)` from 0 to 1 on both [`FACE_AXES`], rounded down like the real client.
pub fn mix_corners(corners: &FaceCorners, u: f32, v: f32) -> VertexLight {
    let (mut sky, mut block, mut shadow) = (0.0f32, 0.0f32, 0.0f32);
    for (row, wu) in corners.iter().zip([1.0 - u, u]) {
        for (light, wv) in row.iter().zip([1.0 - v, v]) {
            sky += light.sky as f32 * (wu * wv);
            block += light.block as f32 * (wu * wv);
            shadow += light.shadow * (wu * wv);
        }
    }
    // Corners outside the block can fall below zero, which wraps around in the real client.
    let byte = |v: f32| (v as i32 & 0xFF) as u32;
    VertexLight {
        sky: byte(sky),
        block: byte(block),
        shadow,
    }
}

#[cfg(test)]
mod tests;
