//! Whole entity boxes sent to the GPU as one record each; `entity_boxes.wgsl` turns a record
//! into the box's faces.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

#[cfg(test)]
use crate::entities::EntityVertex;
use crate::entities::sheet_uv;
#[cfg(test)]
use crate::player_model::FACE_POINTS;
use crate::player_model::{SkinBox, box_uvs};
use crate::ui::Color;

/// A box the vertex shader `vs_box` turns into the 24 vertices of its faces.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub(crate) struct BoxInstance {
    /// Bit 0 of the index picks the far x, bit 1 the far y and bit 2 the far z.
    corners: [[f32; 3]; 8],
    /// The six places across the sheet the faces take their sides from, from left to right.
    u: [f32; 6],
    /// The top of the box's picture, the line under its top and bottom faces, and its bottom.
    v: [f32; 2],
    v_end: f32,
    extra: [f32; 2],
    lamp_blue: f32,
    /// One per face, in the order of `FACE_POINTS`.
    light: [f32; 6],
    lamp: [f32; 2],
    color: Color,
    mirror: f32,
}

pub(crate) const BOX_SIZE: usize = std::mem::size_of::<BoxInstance>();
const BOX_ATTRIBUTES: [wgpu::VertexAttribute; 15] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x3,
    4 => Float32x3, 5 => Float32x3, 6 => Float32x3, 7 => Float32x3,
    8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Float32x4,
    12 => Float32x4, 13 => Float32x4, 14 => Float32
];
pub(crate) const QUADS_PER_BOX: u32 = 6;

/// One record per instance, read by `vs_box`.
pub(crate) const BOX_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: BOX_SIZE as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &BOX_ATTRIBUTES,
};

impl BoxInstance {
    pub(crate) fn new(
        corners: [Vec3; 8],
        b: &SkinBox,
        (origin, scale): ((u32, u32), f32),
        light: [f32; 6],
        color: Color,
        [red, green, blue]: [f32; 3],
        extra: [f32; 2],
    ) -> Self {
        let [front, back, side, _, top, bottom] = box_uvs(&SkinBox {
            mirror: false,
            ..*b
        });
        let across = [side[0], front[0], front[2], bottom[2], back[0], back[2]]
            .map(|u| sheet_uv(origin, u * scale, 0.0)[0]);
        let down = [top[1], front[1], front[3]].map(|v| sheet_uv(origin, 0.0, v * scale)[1]);
        Self {
            corners: corners.map(|c| c.to_array()),
            u: across,
            v: [down[0], down[1]],
            v_end: down[2],
            extra,
            lamp_blue: blue,
            light,
            lamp: [red, green],
            color,
            mirror: if b.mirror { 1.0 } else { 0.0 },
        }
    }

    /// What `vs_box` in entities.wgsl makes of this box, step for step.
    #[cfg(test)]
    pub(crate) fn vertices(&self) -> [EntityVertex; 24] {
        const FACE_SIDES: [[usize; 2]; 6] = [[1, 2], [4, 5], [0, 1], [2, 4], [1, 2], [2, 3]];
        std::array::from_fn(|index| {
            let (face, corner) = (index / 4, index % 4);
            let mirrored = self.mirror > 0.5;
            let sides = if mirrored && (face == 2 || face == 3) {
                FACE_SIDES[5 - face]
            } else {
                FACE_SIDES[face]
            };
            let right = (corner == 1 || corner == 2) != mirrored;
            let v = match (face < 4, corner >= 2) {
                (true, false) => self.v[1],
                (true, true) => self.v_end,
                (false, false) => self.v[0],
                (false, true) => self.v[1],
            };
            let lamp = [self.lamp[0], self.lamp[1], self.lamp_blue];
            let [r, g, b, a] = self.color;
            let [r, g, b] = [(r, lamp[0]), (g, lamp[1]), (b, lamp[2])]
                .map(|(c, lamp)| (c * self.light[face]).min(1.0) * lamp);
            EntityVertex {
                pos: self.corners[FACE_POINTS[face][corner]],
                uv: [self.u[sides[usize::from(right)]], v],
                color: [r, g, b, a],
                extra: self.extra,
            }
        })
    }
}
