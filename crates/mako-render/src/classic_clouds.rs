//! The clouds of 1.8.9: the same large quads, which matter because the fog is worked out at their corners.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use crate::clouds::{CELL, GRID, HEIGHT, LAYER_OFFSET, THICKNESS, Z_SHIFT_CELLS};

/// Cells along the side of one block of clouds.
const BLOCK: i32 = 8;
const BLOCKS: Range<i32> = -3..5;
const FAST_REACH: i32 = 256;
const FAST_STEP: usize = 32;
const FAST_SPAN: f64 = 2048.0;
const DRIFT: f64 = 0.03_f32 as f64;
/// Keeps coplanar faces of neighbours apart, in cells and in blocks alike.
const GAP: f32 = 1.0 / 1024.0;
/// How near the layer must be for its lower or upper side to be drawn.
const SIDE_REACH: f32 = 5.0;
const BOTTOM: f32 = 0.7;
const TOP: f32 = 1.0;
const X_SIDE: f32 = 0.9;
const Z_SIDE: f32 = 0.8;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub(crate) struct Vertex {
    pub pos: [f32; 3],
    pub shade: f32,
    pub uv: [f32; 2],
}

fn push(out: &mut Vec<Vertex>, points: [[f32; 3]; 4], uvs: [[f32; 2]; 4], shade: f32) {
    out.extend([0, 1, 2, 0, 2, 3].map(|i| Vertex {
        pos: points[i],
        shade,
        uv: uvs[i],
    }));
}

/// Every part of the clouds in one buffer.
pub(crate) struct Mesh {
    pub vertices: Vec<Vertex>,
    fast: Range<u32>,
    bottom: Range<u32>,
    top: Range<u32>,
    sides: Range<u32>,
}

pub(crate) fn mesh() -> Mesh {
    let mut out = Vec::new();
    let mut part = |build: &dyn Fn(&mut Vec<Vertex>)| {
        let start = out.len() as u32;
        build(&mut out);
        start..out.len() as u32
    };
    let layer = |y: f32, shade: f32| {
        move |out: &mut Vec<Vertex>| {
            for x in BLOCKS {
                for z in BLOCKS {
                    flat(out, x, z, y, shade);
                }
            }
        }
    };
    let fast = part(&fast);
    let bottom = part(&layer(0.0, BOTTOM));
    let top = part(&layer(THICKNESS - GAP, TOP));
    let sides = part(&|out| {
        for x in BLOCKS {
            for z in BLOCKS {
                walls(out, x, z);
            }
        }
    });
    Mesh {
        vertices: out,
        fast,
        bottom,
        top,
        sides,
    }
}

fn fast(out: &mut Vec<Vertex>) {
    let step = FAST_STEP as i32;
    for x in (-FAST_REACH..FAST_REACH).step_by(FAST_STEP) {
        for z in (-FAST_REACH..FAST_REACH).step_by(FAST_STEP) {
            let corners = [[x, z + step], [x + step, z + step], [x + step, z], [x, z]]
                .map(|c| c.map(|v| v as f32));
            push(
                out,
                corners.map(|[x, z]| [x, 0.0, z]),
                corners.map(|c| c.map(|v| v / FAST_SPAN as f32)),
                1.0,
            );
        }
    }
}

fn flat(out: &mut Vec<Vertex>, x: i32, z: i32, y: f32, shade: f32) {
    let corners = [[0, 1], [1, 1], [1, 0], [0, 0]]
        .map(|[dx, dz]| [((x + dx) * BLOCK) as f32, ((z + dz) * BLOCK) as f32]);
    push(
        out,
        corners.map(|[x, z]| [x * CELL, y, z * CELL]),
        corners.map(|c| c.map(|v| v / GRID as f32)),
        shade,
    );
}

fn walls(out: &mut Vec<Vertex>, x: i32, z: i32) {
    let texel = |v: f32| v / GRID as f32;
    let (x0, z0) = ((x * BLOCK) as f32, (z * BLOCK) as f32);
    let (x1, z1) = (x0 + BLOCK as f32, z0 + BLOCK as f32);
    for (shown, shift) in [(x > -1, 0.0), (x <= 1, 1.0 - GAP)] {
        for i in (0..BLOCK).filter(|_| shown) {
            let at = x0 + i as f32;
            let (px, u) = ((at + shift) * CELL, texel(at + 0.5));
            let ends = [(0.0, z1), (THICKNESS, z1), (THICKNESS, z0), (0.0, z0)];
            push(
                out,
                ends.map(|(y, z)| [px, y, z * CELL]),
                ends.map(|(_, z)| [u, texel(z)]),
                X_SIDE,
            );
        }
    }
    for (shown, shift) in [(z > -1, 0.0), (z <= 1, 1.0 - GAP)] {
        for i in (0..BLOCK).filter(|_| shown) {
            let at = z0 + i as f32;
            let (pz, v) = ((at + shift) * CELL, texel(at + 0.5));
            let ends = [(THICKNESS, x0), (THICKNESS, x1), (0.0, x1), (0.0, x0)];
            push(
                out,
                ends.map(|(y, x)| [x * CELL, y, pz]),
                ends.map(|(_, x)| [texel(x), v]),
                Z_SIDE,
            );
        }
    }
}

/// Where the mesh lies around feet at `feet`, and which part of the picture it shows.
pub(crate) struct Place {
    pub offset: Vec3,
    pub uv: [f32; 2],
}

pub(crate) fn place(feet: Vec3, ticks: f64, fancy: bool) -> Place {
    let x = f64::from(feet.x) + ticks * DRIFT;
    let z = f64::from(feet.z);
    let y = (HEIGHT + LAYER_OFFSET) as f32 - feet.y;
    if !fancy {
        return Place {
            offset: Vec3::new(0.0, y, 0.0),
            uv: [x, z].map(|v| (v / FAST_SPAN).rem_euclid(1.0) as f32),
        };
    }
    let cells = [
        x / f64::from(CELL),
        z / f64::from(CELL) + f64::from(Z_SHIFT_CELLS),
    ];
    let within = cells.map(|v| (v - v.floor()) as f32 * CELL);
    Place {
        offset: Vec3::new(-within[0], y, -within[1]),
        uv: cells.map(|v| (v.floor() / GRID as f64).rem_euclid(1.0) as f32),
    }
}

impl Mesh {
    /// What is drawn when the layer lies `height` above the feet.
    pub fn parts(&self, height: f32, fancy: bool) -> [Range<u32>; 3] {
        if !fancy {
            return [self.fast.clone(), 0..0, 0..0];
        }
        let shown = |part: &Range<u32>, shown: bool| if shown { part.clone() } else { 0..0 };
        [
            shown(&self.bottom, height > -SIDE_REACH),
            shown(&self.top, height <= SIDE_REACH),
            self.sides.clone(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clouds_drift_west() {
        let at = |ticks| place(Vec3::new(5.0, 64.0, 5.0), ticks, true).offset.x;
        assert!((at(20.0) - at(0.0) + 0.6).abs() < 1e-4);
    }

    #[test]
    fn only_the_near_side_of_the_layer_is_drawn() {
        let mesh = mesh();
        let [bottom, top, sides] = mesh.parts(60.0, true);
        assert!(!bottom.is_empty() && top.is_empty() && !sides.is_empty());
        let [bottom, top, _] = mesh.parts(-60.0, true);
        assert!(bottom.is_empty() && !top.is_empty());
        assert_eq!(mesh.parts(60.0, false)[0].len(), 16 * 16 * 6);
    }
}
