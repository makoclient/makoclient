//! The shapes of the 1.8.9 sky: two planes, the stars, the sun, the moon and the box around the End.

use std::f32::consts::{FRAC_PI_2, TAU};

use glam::{Mat4, Vec3};
use mako_physics::JavaRandom;

use crate::daylight::{Environment, FogShape};
use crate::sky::{SkyVertex, quad};

const STAR_SEED: i64 = 10842;
const STAR_COUNT: usize = 1500;
const DISTANCE: f32 = 100.0;
const SUN: f32 = 30.0;
const MOON: f32 = 20.0;
const PLANE_FROM: i32 = -384;
const PLANE_TO: i32 = 384;
const PLANE_STEP: usize = 64;
const PLANE_HEIGHT: f32 = 16.0;
/// Below the horizon a black plane lies this far under the eyes.
const BLACK_DEPTH: f32 = 4.0;
const END_REPEAT: f32 = 16.0;
const END_SHADE: f32 = 40.0 / 255.0;

/// What colours a plane, as the shader reads it.
const SKY: f32 = 0.0;
const VOID: f32 = 1.0;
const BLACK: f32 = 2.0;

/// The sky turns about the axis of the client, on which the shapes here lie.
pub(crate) fn celestial(angle: f32) -> Mat4 {
    Mat4::from_rotation_y(-FRAC_PI_2) * Mat4::from_rotation_x(TAU * angle)
}

/// Start, end or density, and which of the two.
pub(crate) fn fog_params(shape: FogShape, env: &Environment) -> [f32; 4] {
    match shape {
        FogShape::Exponential(density) => [0.0, density, 1.0, 0.0],
        FogShape::Linear { start, end } => [start, end, 0.0, 0.0],
        FogShape::Distance => [env.far * env.fog_start, env.far, 0.0, 0.0],
    }
}

fn plain(points: [[f32; 3]; 4], paint: f32, moves: f32) -> [SkyVertex; 6] {
    quad(points, [[moves, paint]; 4], [0.0; 4])
}

/// `moves`: whether the shader shifts it to the height of the horizon.
fn plane(y: f32, upward: bool, paint: f32, moves: f32, out: &mut Vec<SkyVertex>) {
    for x in (PLANE_FROM..=PLANE_TO).step_by(PLANE_STEP) {
        for z in (PLANE_FROM..=PLANE_TO).step_by(PLANE_STEP) {
            let step = PLANE_STEP as f32;
            let (mut near, mut far, z) = (x as f32, x as f32 + step, z as f32);
            if upward {
                std::mem::swap(&mut near, &mut far);
            }
            let points = [
                [near, y, z],
                [far, y, z],
                [far, y, z + step],
                [near, y, z + step],
            ];
            out.extend(plain(points, paint, moves));
        }
    }
}

pub(crate) const PLANE_VERTICES: usize = 13 * 13 * 6;
/// The sky, the dark plane at the horizon and the black one.
pub(crate) fn planes() -> Vec<SkyVertex> {
    let mut out = Vec::with_capacity(PLANE_VERTICES * 3);
    plane(PLANE_HEIGHT, false, SKY, 0.0, &mut out);
    plane(0.0, true, VOID, 1.0, &mut out);
    plane(-BLACK_DEPTH, true, BLACK, 0.0, &mut out);
    out
}

pub(crate) const PIT_VERTICES: usize = 5 * 6;
/// The black box around eyes that are `above` the horizon by a negative height.
pub(crate) fn pit(above: f32) -> Vec<SkyVertex> {
    let top = -(above + 65.0);
    let sides = [
        [
            [-1.0, top, 1.0],
            [1.0, top, 1.0],
            [1.0, -1.0, 1.0],
            [-1.0, -1.0, 1.0],
        ],
        [
            [-1.0, -1.0, -1.0],
            [1.0, -1.0, -1.0],
            [1.0, top, -1.0],
            [-1.0, top, -1.0],
        ],
        [
            [1.0, -1.0, -1.0],
            [1.0, -1.0, 1.0],
            [1.0, top, 1.0],
            [1.0, top, -1.0],
        ],
        [
            [-1.0, top, -1.0],
            [-1.0, top, 1.0],
            [-1.0, -1.0, 1.0],
            [-1.0, -1.0, -1.0],
        ],
        [
            [-1.0, -1.0, -1.0],
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [1.0, -1.0, -1.0],
        ],
    ];
    sides
        .into_iter()
        .flat_map(|side| plain(side, BLACK, 0.0))
        .collect()
}

pub(crate) const STAR_VERTICES: usize = STAR_COUNT * 6;
pub(crate) fn stars() -> Vec<SkyVertex> {
    let mut random = JavaRandom::new(STAR_SEED);
    let mut out = Vec::with_capacity(STAR_VERTICES);
    for _ in 0..STAR_COUNT {
        let at: [f64; 3] = std::array::from_fn(|_| f64::from(random.next_float() * 2.0 - 1.0));
        let size = f64::from(0.15 + random.next_float() * 0.1);
        let length = at.iter().map(|v| v * v).sum::<f64>();
        if length >= 1.0 || length <= 0.01 {
            continue;
        }
        let [x, y, z] = at.map(|v| v * (1.0 / length.sqrt()));
        let (yaw_sin, yaw_cos) = x.atan2(z).sin_cos();
        let (tilt_sin, tilt_cos) = x.hypot(z).atan2(y).sin_cos();
        let turn = random.next_double() * std::f64::consts::TAU;
        let (turn_sin, turn_cos) = turn.sin_cos();
        let corners = [0_i32, 1, 2, 3].map(|corner| {
            let a = f64::from((corner & 2) - 1) * size;
            let b = f64::from(((corner + 1) & 2) - 1) * size;
            let across = a * turn_cos - b * turn_sin;
            let along = b * turn_cos + a * turn_sin;
            let back = -across * tilt_cos;
            [
                x * 100.0 + back * yaw_sin - along * yaw_cos,
                y * 100.0 + across * tilt_sin,
                z * 100.0 + along * yaw_sin + back * yaw_cos,
            ]
            .map(|v| v as f32)
        });
        out.extend(quad(corners, [[0.0; 2]; 4], [1.0; 4]));
    }
    out.resize(STAR_VERTICES, crate::sky::BLANK);
    out
}

pub(crate) fn sun() -> [SkyVertex; 6] {
    let points =
        [[-SUN, -SUN], [SUN, -SUN], [SUN, SUN], [-SUN, SUN]].map(|[x, z]| [x, DISTANCE, z]);
    let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    quad(points, uvs, [1.0; 4])
}

pub(crate) fn moon([u0, v0, u1, v1]: [f32; 4]) -> [SkyVertex; 6] {
    let points = [[-MOON, MOON], [MOON, MOON], [MOON, -MOON], [-MOON, -MOON]]
        .map(|[x, z]| [x, -DISTANCE, z]);
    let uvs = [[u1, v1], [u0, v1], [u0, v0], [u1, v0]];
    quad(points, uvs, [1.0; 4])
}

pub(crate) const END_VERTICES: usize = 6 * 6;
pub(crate) fn end() -> Vec<SkyVertex> {
    let d = DISTANCE;
    let turns = [
        Mat4::IDENTITY,
        Mat4::from_rotation_x(FRAC_PI_2),
        Mat4::from_rotation_x(-FRAC_PI_2),
        Mat4::from_rotation_x(2.0 * FRAC_PI_2),
        Mat4::from_rotation_z(FRAC_PI_2),
        Mat4::from_rotation_z(-FRAC_PI_2),
    ];
    let points = [[-d, -d, -d], [-d, -d, d], [d, -d, d], [d, -d, -d]];
    let r = END_REPEAT;
    let uvs = [[0.0, 0.0], [0.0, r], [r, r], [r, 0.0]];
    let shade = [END_SHADE, END_SHADE, END_SHADE, 1.0];
    turns
        .into_iter()
        .flat_map(|turn| {
            let side = points.map(|p| turn.transform_point3(Vec3::from(p)).to_array());
            quad(side, uvs, shade)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shapes_fill_their_places_in_the_buffer() {
        assert_eq!(planes().len(), PLANE_VERTICES * 3);
        assert_eq!(pit(-10.0).len(), PIT_VERTICES);
        assert_eq!(stars().len(), STAR_VERTICES);
        assert_eq!(end().len(), END_VERTICES);
    }

    #[test]
    fn the_sun_is_overhead_at_noon_and_sets_in_the_west() {
        let sun = |angle: f32| celestial(angle).transform_vector3(Vec3::Y);
        assert!((sun(0.0) - Vec3::Y).length() < 1e-6);
        assert!((sun(0.25) - Vec3::NEG_X).length() < 1e-6);
    }
}
