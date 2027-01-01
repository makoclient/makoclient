//! The letters and backgrounds of labels in the world, one record each instead of four vertices;
//! `vs_label` in entity_records.wgsl turns a record into its quad.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use crate::entities::{Layer, SHEET_HEIGHT, SHEET_WIDTH};
use crate::frame_arena::{ArenaSlice, FrameArena};
use crate::ui::Color;

/// The layers labels are drawn in.
pub(crate) const LABEL_LAYERS: [Layer; 3] = [Layer::SeeThrough, Layer::DepthOnly, Layer::Label];

/// A flat piece of a label, read by `vs_label`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub(crate) struct LabelQuad {
    corners: [[f32; 3]; 4],
    color: Color,
    /// The left, top, right and bottom of its picture in pixels of the sheet; all zero for none.
    /// The first also holds `RECOLOURED`.
    place: [u16; 4],
}

/// Only the coloured part of the picture takes the colour, `extra.x` of 2 in `fs_main`.
const RECOLOURED: u16 = 1 << 15;

const LABEL_SIZE: usize = std::mem::size_of::<LabelQuad>();
const LABEL_ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x3, 4 => Float32x4, 5 => Uint16x4
];
pub(crate) const LABEL_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: LABEL_SIZE as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &LABEL_ATTRIBUTES,
};

/// The whole pixel at this place on the sheet, if it is one.
fn pixel(at: f32, size: u32) -> Option<u16> {
    let size = size as f32;
    let pixel = (at * size).round();
    ((0.0..=size).contains(&pixel) && pixel / size == at).then_some(pixel as u16)
}

impl LabelQuad {
    /// `None` for a quad a record would not give back bit for bit.
    fn new(corners: &[Vec3; 4], uv: &[[f32; 2]; 4], color: Color, extra: [f32; 2]) -> Option<Self> {
        let [[left, top], [right, _], [_, bottom], _] = *uv;
        let upright = *uv == [[left, top], [right, top], [right, bottom], [left, bottom]];
        let mut place = [
            pixel(left, SHEET_WIDTH)?,
            pixel(top, SHEET_HEIGHT)?,
            pixel(right, SHEET_WIDTH)?,
            pixel(bottom, SHEET_HEIGHT)?,
        ];
        let pictured = place != [0; 4];
        let known = if pictured && extra == [2.0, 0.0] {
            place[0] |= RECOLOURED;
            true
        } else {
            extra == [if pictured { 1.0 } else { 0.0 }, 0.0]
        };
        let holds = upright && known && corners.iter().all(|c| c.is_finite());
        holds.then_some(Self {
            corners: corners.map(|c| c.to_array()),
            color,
            place,
        })
    }
}

/// The labels of a mesh in drawing order.
#[derive(Debug, Default)]
pub(crate) struct LabelQuads {
    /// Whether this mesh keeps them as records.
    on: bool,
    layers: [Vec<LabelQuad>; LABEL_LAYERS.len()],
}

impl LabelQuads {
    pub(crate) fn kept() -> Self {
        Self {
            on: true,
            ..Self::default()
        }
    }

    /// `false` for a quad that has to be drawn from vertices.
    pub(crate) fn push(
        &mut self,
        layer: Layer,
        corners: &[Vec3; 4],
        uv: &[[f32; 2]; 4],
        color: Color,
        extra: [f32; 2],
    ) -> bool {
        if !self.on {
            return false;
        }
        let Some(index) = LABEL_LAYERS.iter().position(|label| *label == layer) else {
            return false;
        };
        let Some(quad) = LabelQuad::new(corners, uv, color, extra) else {
            return false;
        };
        self.layers[index].push(quad);
        true
    }

    pub(crate) fn clear(&mut self) {
        self.layers.iter_mut().for_each(Vec::clear);
    }

    pub(crate) fn records(&self) -> bool {
        self.on
    }

    /// Takes the quads of `other`, keeping the room it has.
    pub(crate) fn copy_from(&mut self, other: &Self) {
        for (mine, theirs) in self.layers.iter_mut().zip(&other.layers) {
            mine.clone_from(theirs);
        }
    }

    /// Adds the quads of `flat`, whose corners are offsets along `right` and `up`, around `anchor`.
    pub(crate) fn place(&mut self, flat: &Self, anchor: Vec3, (right, up): (Vec3, Vec3)) {
        for (mine, theirs) in self.layers.iter_mut().zip(&flat.layers) {
            mine.extend(theirs.iter().map(|quad| {
                LabelQuad {
                    corners: quad
                        .corners
                        .map(|[x, y, _]| (anchor + right * x + up * y).to_array()),
                    ..*quad
                }
            }));
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.layers.iter().map(Vec::len).sum()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.layers.iter().all(Vec::is_empty)
    }

    #[cfg(test)]
    pub(crate) fn vertices(&self, layer: usize) -> Vec<crate::entities::EntityVertex> {
        let index = LABEL_LAYERS.iter().position(|l| *l as usize == layer);
        let quads = index.map_or(&[][..], |index| self.layers[index].as_slice());
        quads.iter().flat_map(LabelQuad::vertices).collect()
    }
}

/// The labels of a frame on the GPU.
#[derive(Clone, Default)]
pub(crate) struct LabelGeometry {
    quads: Option<ArenaSlice>,
    /// Where each layer ends.
    ends: [u32; LABEL_LAYERS.len()],
}

impl LabelGeometry {
    pub(crate) fn is_empty(&self) -> bool {
        self.quads.is_none()
    }

    pub(crate) fn clear(&mut self) {
        self.quads = None;
    }

    /// Returns the most quads any one draw takes from the index buffer.
    pub(crate) fn upload(&mut self, arena: &mut FrameArena, labels: &LabelQuads) -> u32 {
        self.clear();
        if labels.is_empty() {
            return 0;
        }
        let Some(slice) = arena.reserve((labels.len() * LABEL_SIZE) as u64) else {
            return 0;
        };
        let mut written = 0;
        for (quads, end) in labels.layers.iter().zip(&mut self.ends) {
            if !quads.is_empty() {
                let at = (written * LABEL_SIZE) as u64;
                arena.write(&slice, at, bytemuck::cast_slice(quads));
            }
            written += quads.len();
            *end = written as u32;
        }
        self.quads = Some(slice);
        1
    }

    /// Draws the labels of a layer, one of `LABEL_LAYERS`. The index buffer is bound already.
    pub(crate) fn draw(
        &self,
        index: usize,
        pipeline: &wgpu::RenderPipeline,
        pass: &mut wgpu::RenderPass<'_>,
    ) {
        let Some(quads) = &self.quads else { return };
        let first = if index == 0 { 0 } else { self.ends[index - 1] };
        let end = self.ends[index];
        if end > first {
            pass.set_pipeline(pipeline);
            pass.set_vertex_buffer(0, quads.slice());
            pass.draw_indexed(0..6, 0, first..end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::EntityVertex;

    impl LabelQuad {
        /// What `vs_label` makes of it, step for step.
        pub(super) fn vertices(&self) -> [EntityVertex; 4] {
            let [left, top, right, bottom] = self.place;
            let look = match (self.place == [0; 4], left & RECOLOURED != 0) {
                (true, _) => 0.0,
                (_, false) => 1.0,
                (_, true) => 2.0,
            };
            let left = left & !RECOLOURED;
            std::array::from_fn(|index| {
                let x = if index == 1 || index == 2 {
                    right
                } else {
                    left
                };
                let y = if index >= 2 { bottom } else { top };
                EntityVertex {
                    pos: self.corners[index],
                    uv: [
                        f32::from(x) / SHEET_WIDTH as f32,
                        f32::from(y) / SHEET_HEIGHT as f32,
                    ],
                    color: self.color,
                    extra: [look, 0.0],
                }
            })
        }
    }

    #[test]
    fn the_layout_covers_the_whole_record() {
        let last = LABEL_ATTRIBUTES.last().unwrap();
        assert_eq!(last.offset + last.format.size(), LABEL_SIZE as u64);
        assert!(LABEL_SIZE * 2 < 4 * std::mem::size_of::<EntityVertex>());
    }

    #[test]
    fn a_record_gives_back_its_quad_or_is_refused() {
        let corners = [Vec3::ZERO, Vec3::X, Vec3::X - Vec3::Y, Vec3::NEG_Y];
        let color = [0.1, 0.2, 0.3, 0.4];
        let at = |x: f32, y: f32| [x / SHEET_WIDTH as f32, y / SHEET_HEIGHT as f32];
        let letter = [
            at(136.0, 48.0),
            at(144.0, 48.0),
            at(144.0, 56.0),
            at(136.0, 56.0),
        ];
        let plain = [[0.0; 2]; 4];
        for (uv, extra) in [
            (letter, [1.0, 0.0]),
            (letter, [2.0, 0.0]),
            (plain, [0.0, 0.0]),
        ] {
            let quad = LabelQuad::new(&corners, &uv, color, extra).unwrap();
            for (vertex, i) in quad.vertices().iter().zip(0..) {
                assert_eq!(vertex.pos, corners[i].to_array());
                assert_eq!((vertex.uv, vertex.extra), (uv[i], extra));
                assert_eq!(vertex.color, color);
            }
        }
        let refused = |corners, uv, extra| LabelQuad::new(&corners, &uv, color, extra).is_none();
        assert!(refused(corners, plain, [1.0, 0.0]));
        assert!(refused(corners, letter, [1.0, 0.3]));
        assert!(refused([Vec3::NAN; 4], letter, [1.0, 0.0]));
        let mut between = letter;
        between[0][0] += 0.3 / SHEET_WIDTH as f32;
        between[3][0] = between[0][0];
        assert!(refused(corners, between, [1.0, 0.0]));
        let turned = [letter[1], letter[2], letter[3], letter[0]];
        assert!(refused(corners, turned, [1.0, 0.0]));
    }
}
