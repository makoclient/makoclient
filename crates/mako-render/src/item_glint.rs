//! The shine that the 1.8.9 client draws over enchanted items.

use glam::Vec3;
use mako_assets::HeldQuad;

use crate::entities::{EntityMesh, EntityVertex, ITEM_GLINT, Layer, lamp_bytes};

const ICON: f32 = 16.0;
/// The shine repeats eight times over the atlas of the client.
pub(crate) const TILES: f32 = 8.0 / 512.0;

/// The corners of `quad` in the atlas of the client. The thin edges of a flat item show one pixel,
/// whose place the client stretches a little towards the end of the texture.
fn corners_in_atlas(quad: &HeldQuad, shift: [f32; 2]) -> [[f32; 2]; 4] {
    let moved = quad.uv.map(|[u, v]| [u + shift[0], v + shift[1]]);
    if moved[0] != moved[2] {
        return moved;
    }
    let pixel = moved[0].map(|at| (at - 0.5).rem_euclid(ICON));
    let [left, top] = [0, 1].map(|axis| moved[0][axis] - 0.5 - pixel[axis]);
    let stretched = pixel.map(|at| at * ICON / (ICON - 1.0));
    quad.corners.map(|[x, y, _]| {
        if quad.normal[0] == 0.0 {
            [left + x * ICON, top + stretched[1]]
        } else {
            [left + stretched[0], top + (1.0 - y) * ICON]
        }
    })
}

impl EntityMesh {
    pub(crate) fn item_glint(&mut self, corners: [Vec3; 4], quad: &HeldQuad, shift: [f32; 2]) {
        let [r, g, b] = self.glint_tint.map(|c| (c * 255.0).round() / 255.0);
        let lamp = lamp_bytes(self.lamp);
        let uv = corners_in_atlas(quad, shift);
        let batch = &mut self.batches[Layer::Glint as usize];
        for (pos, uv) in corners.iter().zip(uv) {
            batch.vertices.push(EntityVertex {
                pos: pos.to_array(),
                uv: uv.map(|at| at * TILES),
                color: [r, g, b, ITEM_GLINT],
                extra: [0.0; 2],
                lamp,
            });
        }
    }
}
