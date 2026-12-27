//! Crossed plant quads and the random spot they stand at, after the real 1.8.9 client. See
//! docs/block-mesh-oracle.md.

use crate::block_variants::position_random;
use crate::face_light::VertexLight;
use crate::vertex::{FACE_CROSS, MODEL_BIAS, PLANT_BITS, PackedVertex, VertexFields};

const UNITS: u32 = 128 << PLANT_BITS;
/// The cross reaches from 0.8 to 15.2 sixteenths.
const REACH: [f32; 2] = [0.05, 0.95];

/// Which end of the block every corner lies at. The shader draws both sides of the two quads.
const QUADS: [[[usize; 3]; 4]; 2] = [
    [[0, 1, 0], [0, 0, 0], [1, 0, 1], [1, 1, 1]],
    [[1, 1, 0], [1, 0, 0], [0, 0, 1], [0, 1, 1]],
];

/// How far the plant at a position stands from the middle of its block, in blocks.
pub fn plant_offset(id: u16, x: i32, z: i32) -> [f32; 3] {
    if !matches!(id, 31 | 37 | 38 | 175) {
        return [0.0; 3];
    }
    let random = position_random(x, 0, z);
    let part = |shift: i64| (random >> shift & 15) as f32 / 15.0;
    let y = if id == 31 {
        (part(20) - 1.0) * 0.2
    } else {
        0.0
    };
    [(part(16) - 0.5) * 0.5, y, (part(24) - 0.5) * 0.5]
}

pub fn emit_cross(
    list: &mut Vec<PackedVertex>,
    (tile, tint): (u32, u32),
    origin: [u32; 3],
    offset: [f32; 3],
    light: VertexLight,
) {
    // Cross positions carry one extra block, so an offset at the section edge never goes below zero.
    let at = |axis: usize, end: usize| {
        let inside = if axis == 1 { end as f32 } else { REACH[end] };
        let shifted = ((inside + offset[axis]) * UNITS as f32).round() as i32;
        (origin[axis] * UNITS + (MODEL_BIAS << PLANT_BITS)).saturating_add_signed(shifted)
    };
    for quad in QUADS {
        for (corner, [x, y, z]) in quad.into_iter().enumerate() {
            list.push(PackedVertex::pack_plant(VertexFields {
                x: at(0, x),
                y: at(1, y),
                z: at(2, z),
                corner: corner as u32,
                face: FACE_CROSS,
                tile,
                overlay: 0,
                tint,
                rotation: 0,
                sky: light.sky,
                block: light.block,
                ao: 0,
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plants_stand_at_a_fixed_spot_within_a_quarter_block() {
        for x in -20..20 {
            for z in -20..20 {
                let [dx, dy, dz] = plant_offset(31, x, z);
                assert!(dx.abs() <= 0.25 && dz.abs() <= 0.25 && (-0.2..=0.0).contains(&dy));
                assert_eq!(plant_offset(37, x, z), [dx, 0.0, dz]);
            }
        }
        assert_ne!(plant_offset(31, 5, 7), plant_offset(31, 6, 7));
        assert_eq!(plant_offset(6, 5, 7), [0.0; 3]);
    }

    #[test]
    fn a_lowered_plant_at_the_section_corner_keeps_its_place() {
        let mut list = Vec::new();
        let offset = [-0.25, -0.2, -0.25];
        emit_cross(&mut list, (1, 0), [0; 3], offset, VertexLight::flat(0xF0));
        assert_eq!(list.len(), 8);
        let [x, y, z] = list[1].local_position();
        assert!([x, y, z].iter().all(|v| (v + 0.2).abs() < 0.0003));
    }
}
