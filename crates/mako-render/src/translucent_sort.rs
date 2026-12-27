//! Draws the translucent quads of the nearest sections from back to front, like the real 1.8.9 client.

use std::collections::HashMap;
use std::ops::Range;

use bytemuck::cast_slice;
use glam::Vec3;

use crate::queue_gate::GatedQueue;
use crate::vertex::PackedVertex;

/// How many sections the real client sorts again when the camera moves.
pub const SORTED_SECTIONS: usize = 15;
const MOVED_SQUARED: f32 = 1.0;
const INDICES_PER_QUAD: u32 = 6;
/// Four corners in 1/128 block, shifted by one block so that they are never negative.
const CENTRE_SCALE: f32 = 4.0 * 128.0;
const CENTRE_SHIFT: f32 = 1.0;

type Centres = Box<[[u16; 3]]>;

#[derive(Default)]
pub struct TranslucentSort {
    centres: HashMap<u32, Centres>,
    ranges: HashMap<u32, Range<u32>>,
    buffer: Option<wgpu::Buffer>,
    near: Vec<u32>,
    sorted_from: Option<Vec3>,
}

fn centres(vertices: &[PackedVertex]) -> Centres {
    vertices
        .as_chunks::<4>()
        .0
        .iter()
        .map(|quad| {
            let sum = quad
                .iter()
                .map(|v| Vec3::from_array(v.position()))
                .sum::<Vec3>();
            ((sum / 4.0 + CENTRE_SHIFT) * CENTRE_SCALE)
                .round()
                .to_array()
                .map(|c| c as u16)
        })
        .collect()
}

fn push_sorted(centres: &[[u16; 3]], eye: Vec3, order: &mut Vec<(f32, u32)>, out: &mut Vec<u32>) {
    order.clear();
    order.extend(centres.iter().enumerate().map(|(i, c)| {
        let centre = Vec3::from_array(c.map(f32::from)) / CENTRE_SCALE - CENTRE_SHIFT;
        (centre.distance_squared(eye), i as u32)
    }));
    order.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, quad) in order {
        let v = *quad * 4;
        out.extend([v, v + 1, v + 2, v, v + 2, v + 3]);
    }
}

impl TranslucentSort {
    pub fn insert(&mut self, slot: u32, vertices: &[PackedVertex]) {
        self.centres.insert(slot, centres(vertices));
        self.sorted_from = None;
    }

    pub fn remove(&mut self, slot: u32) {
        self.centres.remove(&slot);
        self.ranges.remove(&slot);
        self.sorted_from = None;
    }

    pub fn disable(&mut self) {
        self.ranges.clear();
        self.sorted_from = None;
    }

    /// Sorts the given sections (slot and lowest corner, nearest first) when the camera moved a block or they changed.
    pub fn refresh(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        near: impl Iterator<Item = (u32, Vec3)>,
        eye: Vec3,
    ) {
        let near: Vec<(u32, Vec3)> = near.take(SORTED_SECTIONS).collect();
        let still = self
            .sorted_from
            .is_some_and(|from| from.distance_squared(eye) <= MOVED_SQUARED);
        if still && near.iter().map(|(slot, _)| slot).eq(&self.near) {
            return;
        }
        self.near = near.iter().map(|(slot, _)| *slot).collect();
        self.sorted_from = Some(eye);
        self.ranges.clear();
        let mut order = Vec::new();
        let mut indices = Vec::new();
        for (slot, min) in near {
            if let Some(centres) = self.centres.get(&slot) {
                let start = indices.len() as u32;
                push_sorted(centres, eye - min, &mut order, &mut indices);
                self.ranges.insert(slot, start..indices.len() as u32);
            }
        }
        self.write(device, queue, &indices);
    }

    fn write(&mut self, device: &wgpu::Device, queue: &GatedQueue, indices: &[u32]) {
        if indices.is_empty() {
            return;
        }
        let bytes: &[u8] = cast_slice(indices);
        let size = bytes.len() as u64;
        let buffer = match self.buffer.take().filter(|b| b.size() >= size) {
            Some(buffer) => buffer,
            None => device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sorted translucent indices"),
                size: size.next_power_of_two(),
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        };
        queue.write_buffer(&buffer, 0, bytes);
        self.buffer = Some(buffer);
    }

    /// The index buffer and range that draw the whole translucent part of a section in order.
    pub fn sorted(&self, slot: u32) -> Option<(&wgpu::Buffer, Range<u32>)> {
        Some((self.buffer.as_ref()?, self.ranges.get(&slot)?.clone()))
    }

    pub fn quads(&self, slot: u32) -> Option<u32> {
        let range = self.ranges.get(&slot)?;
        Some(range.len() as u32 / INDICES_PER_QUAD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_quads_come_first_and_equal_ones_keep_their_order() {
        let at = |x: f32| [((x + CENTRE_SHIFT) * CENTRE_SCALE) as u16, 0, 0];
        let centres = [at(1.0), at(9.0), at(1.0), at(4.0)];
        let (mut order, mut out) = (Vec::new(), Vec::new());
        push_sorted(&centres, Vec3::ZERO, &mut order, &mut out);
        let quads: Vec<u32> = out.iter().step_by(6).map(|i| i / 4).collect();
        assert_eq!(quads, [1, 3, 0, 2]);
        assert_eq!(out[..6], [4, 5, 6, 4, 6, 7]);
    }
}
