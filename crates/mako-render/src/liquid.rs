//! Water and lava quads, after the real 1.8.9 client's liquid renderer. See docs/block-mesh-oracle.md.

use mako_world::blocks::{RenderTables, StateRender};
use mako_world::flow;

use crate::block_flags::FLAG_LEAVES;
use crate::face_light::{Cells, FACE_OFFSETS, PAD, PAD_LAYER, VertexLight};
use crate::mesher::FACE_SLOTS;
use crate::vertex::{FACE_CROSS, PackedVertex, VertexFields, corner_uv};

const UNITS: f32 = 128.0;
/// The surface lies this far below its height, which keeps it off the block above.
const LOWERED: f32 = 0.001;
const SOURCE_WEIGHT: f32 = 10.0;

pub struct Liquid<'a> {
    pub cells: &'a Cells<'a>,
    pub tables: &'static RenderTables,
    pub info: &'a StateRender,
    pub i: usize,
    pub origin: [u32; 3],
    pub tint: u32,
}

#[derive(Clone, Copy)]
enum Uv {
    /// A corner of the texture.
    Corner(u32, u32),
    /// Texels of a 16 texel wide texture.
    Texel(f32, f32),
}

type Corner = ([f32; 3], Uv);

struct Look {
    face: usize,
    tile: u16,
    tint: u32,
    light: VertexLight,
}

impl Liquid<'_> {
    pub fn emit(&self, lists: &mut [Vec<PackedVertex>; FACE_SLOTS]) {
        let mut heights = [[0.0; 2]; 2];
        for (x, row) in heights.iter_mut().enumerate() {
            for (z, height) in row.iter_mut().enumerate() {
                *height = self.corner_height(x, z);
            }
        }
        if !self.same(self.i + PAD_LAYER) {
            for height in heights.iter_mut().flatten() {
                *height -= LOWERED;
            }
            self.surface(lists, &heights);
        }
        if self.open(1) {
            let corners = [[0, 1], [0, 0], [1, 0], [1, 1]].map(|[x, z]| {
                let uv = Uv::Corner(x, z);
                ([x as f32, 0.0, z as f32], uv)
            });
            let look = Look {
                tint: 0,
                ..self.look(1, self.info.tex[1])
            };
            self.push(&mut lists[1], &look, corners);
        }
        for face in 2..6 {
            if self.open(face) {
                self.side(lists, face, &heights);
            }
        }
    }

    fn same(&self, cell: usize) -> bool {
        self.tables.state(self.cells.padded[cell]).group == self.info.group
    }

    fn open(&self, face: usize) -> bool {
        let cell = self.i.wrapping_add_signed(FACE_OFFSETS[face]);
        !self.same(cell) && !self.cells.occludes(cell)
    }

    fn look(&self, face: usize, tile: u16) -> Look {
        let cell = match face {
            0 => self.i,
            _ => self.i.wrapping_add_signed(FACE_OFFSETS[face]),
        };
        Look {
            face,
            tile,
            tint: self.tint,
            light: self.cells.liquid_light(cell),
        }
    }

    fn corner_height(&self, x: usize, z: usize) -> f32 {
        let base = self.i + x + z * PAD;
        let (mut depth, mut weight) = (0.0, 0.0);
        for cell in [base, base - 1, base - PAD, base - 1 - PAD] {
            if self.same(cell + PAD_LAYER) {
                return 1.0;
            }
            if self.same(cell) {
                let meta = self.cells.padded[cell].meta();
                let level = if meta >= 8 { 0 } else { meta };
                let w = if level == 0 { SOURCE_WEIGHT + 1.0 } else { 1.0 };
                depth += f32::from(level + 1) / 9.0 * w;
                weight += w;
            } else if !self.cells.is_solid(cell) {
                depth += 1.0;
                weight += 1.0;
            }
        }
        1.0 - depth / weight
    }

    fn surface(&self, lists: &mut [Vec<PackedVertex>; FACE_SLOTS], heights: &[[f32; 2]; 2]) {
        let flow = flow::flow_vector(|dx, dy, dz| {
            let offset =
                dx as isize + dz as isize * PAD as isize + dy as isize * PAD_LAYER as isize;
            self.cells.padded[self.i.wrapping_add_signed(offset)]
        });
        let flowing = flow != (0, 0);
        let (sin, cos) = flow::flow_angle(flow).sin_cos();
        let corner = |x: u32, z: u32| {
            let height = heights[x as usize][z as usize];
            let uv = if flowing {
                let [a, b] = [x, z].map(|v| v as f32 * 8.0 - 4.0);
                Uv::Texel(8.0 + a * cos + b * sin, 8.0 + b * cos - a * sin)
            } else {
                Uv::Corner(x, z)
            };
            ([x as f32, height, z as f32], uv)
        };
        let [a, b, c, d] = [corner(0, 0), corner(0, 1), corner(1, 1), corner(1, 0)];
        let look = self.look(0, self.info.tex[if flowing { 2 } else { 0 }]);
        let level = heights.iter().flatten().all(|h| *h == heights[0][0]);
        let slot = if level { 0 } else { FACE_CROSS as usize };
        self.push(&mut lists[slot], &look, [a, b, c, d]);
        if self.seen_from_below() {
            self.push(&mut lists[FACE_CROSS as usize], &look, [a, d, c, b]);
        }
    }

    /// The surface shows from below unless liquid or full blocks cover all nine cells above it.
    fn seen_from_below(&self) -> bool {
        let above = self.i + PAD_LAYER;
        [above - PAD, above, above + PAD]
            .into_iter()
            .flat_map(|row| row - 1..=row + 1)
            .any(|cell| {
                let full = self.cells.occludes(cell) || self.cells.flags(cell) & FLAG_LEAVES != 0;
                !full && !self.same(cell)
            })
    }

    fn side(&self, lists: &mut [Vec<PackedVertex>; FACE_SLOTS], face: usize, tops: &[[f32; 2]; 2]) {
        let ends: [[usize; 2]; 2] = match face {
            2 => [[0, 0], [1, 0]],
            3 => [[1, 1], [0, 1]],
            4 => [[1, 0], [1, 1]],
            _ => [[0, 1], [0, 0]],
        };
        let [from, to] = ends;
        let corner = |[x, z]: [usize; 2], u: f32, top: bool| {
            let height = if top { tops[x][z] } else { 0.0 };
            let at = [x as f32, height, z as f32];
            (at, Uv::Texel(u, (1.0 - height) * 8.0))
        };
        let quad = [
            corner(from, 0.0, true),
            corner(to, 8.0, true),
            corner(to, 8.0, false),
            corner(from, 0.0, false),
        ];
        let look = self.look(face, self.info.tex[face]);
        self.push(&mut lists[face], &look, quad);
        let [a, b, c, d] = quad;
        self.push(&mut lists[FACE_CROSS as usize], &look, [d, c, b, a]);
    }

    fn push(&self, list: &mut Vec<PackedVertex>, look: &Look, corners: [Corner; 4]) {
        for (at, uv) in corners {
            let [x, y, z] = std::array::from_fn(|i| {
                self.origin[i] * UNITS as u32 + (at[i] * UNITS).round() as u32
            });
            let corner = match uv {
                Uv::Corner(u, v) => (0..4)
                    .find(|c| corner_uv(look.face as u32, *c) == [u as f32, v as f32])
                    .unwrap_or(0),
                Uv::Texel(..) => 0,
            };
            let vertex = PackedVertex::pack_fine(VertexFields {
                x,
                y,
                z,
                corner,
                face: look.face as u32,
                tile: u32::from(look.tile),
                overlay: 0,
                tint: look.tint,
                rotation: 0,
                sky: look.light.sky,
                block: look.light.block,
                ao: 0,
            });
            list.push(match uv {
                Uv::Corner(..) => vertex,
                Uv::Texel(u, v) => vertex.with_free_uv([u, v].map(|t| (t * 16.0).round() as u32)),
            });
        }
    }
}

#[cfg(test)]
mod tests;
