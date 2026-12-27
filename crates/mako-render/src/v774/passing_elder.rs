//! The elder guardian that swims past the camera when it curses the player.
//!
//! Every size is measured from real frames of it (oracle run 51201428340, scenes
//! `1.21.11-shots-elder/02_black` and `03_white`, tick by tick): the outline of the see-through
//! model fits three crossed boxes of 16 x 12 x 12 texels and twelve spikes whose tips are 15.9
//! texels from the middle, all 24 texels in front of the eye and 1.6 above it. The texture's places follow from
//! those sizes: the nets of such boxes fill the texture without gaps around the places that
//! `mob_models` already uses for the front, top, bottom, eye and tail.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use glam::{Mat4, Vec3};

use super::mob_models::{MobQuad, push_cube};
use crate::mob_parts::{Cube, c};

pub const TEX_SIZE: [u32; 2] = [64, 64];

/// The middle of the body from the eye, in blocks.
const MIDDLE: Vec3 = Vec3::new(0.0, 1.6 / 16.0, -24.0 / 16.0);

const BODY: [Cube; 6] = [
    c([0.0, 0.0], [-6.0, -6.0, -8.0], [12.0, 12.0, 16.0]),
    c([0.0, 28.0], [-8.0, -6.0, -6.0], [2.0, 12.0, 12.0]),
    c([0.0, 28.0], [6.0, -6.0, -6.0], [2.0, 12.0, 12.0]).flip(),
    c([16.0, 40.0], [-6.0, -8.0, -6.0], [12.0, 2.0, 12.0]),
    c([16.0, 40.0], [-6.0, 6.0, -6.0], [12.0, 2.0, 12.0]),
    c([8.0, 0.0], [-1.0, -1.0, -8.25], [2.0, 2.0, 1.0]),
];
const TAIL: [Cube; 3] = [
    c([40.0, 0.0], [-2.0, -2.0, 7.0], [4.0, 4.0, 8.0]),
    c([0.0, 54.0], [-1.5, -1.5, 15.0], [3.0, 3.0, 7.0]),
    c([41.0, 32.0], [-1.0, -1.0, 22.0], [2.0, 2.0, 6.0]),
];
/// A spike pointing up (the model's y runs down), as far out as the frames show it.
const SPIKE: Cube = c([0.0, 0.0], [-1.0, -15.9, -1.0], [2.0, 9.0, 2.0]);

/// The model in view space (the eye at the origin looking along -z, blocks), before its swing.
pub fn quads() -> Vec<MobQuad> {
    let root = Mat4::from_translation(MIDDLE) * Mat4::from_rotation_x(PI);
    let texel = TEX_SIZE.map(|side| 1.0 / side as f32);
    let mut out = Vec::new();
    for cube in BODY.iter().chain(&TAIL) {
        push_cube(&mut out, root, cube, texel, "body", false, true);
    }
    for quarter in 0..4 {
        let around = FRAC_PI_4 + FRAC_PI_2 * quarter as f32;
        for turn in [
            Mat4::from_rotation_z(around),
            Mat4::from_rotation_x(around),
            // Turned this way the texture's sides are those of the frames.
            Mat4::from_rotation_y(around) * Mat4::from_rotation_z(-FRAC_PI_2),
        ] {
            push_cube(&mut out, root * turn, &SPIKE, texel, "spike", false, true);
        }
    }
    out
}
