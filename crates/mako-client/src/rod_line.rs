//! Where the line of a fishing rod starts, relative to the angler.

use glam::Vec3;

const IN_HAND: Vec3 = Vec3::new(-0.36, 0.03, 0.35);
const SIDE: f32 = 0.35;
const AHEAD: f32 = 0.8;
const BELOW_EYES: f32 = 0.45;
const SNEAKING_DROP: f32 = 0.1875;
const EYE_HEIGHT: f32 = 1.62;
const SNEAKING_EYE_HEIGHT: f32 = 1.54;

/// The angles turn the other way than those of glam.
fn turn_x(v: Vec3, angle: f32) -> Vec3 {
    let (sin, cos) = angle.sin_cos();
    Vec3::new(v.x, v.y * cos + v.z * sin, v.z * cos - v.y * sin)
}

fn turn_y(v: Vec3, angle: f32) -> Vec3 {
    let (sin, cos) = angle.sin_cos();
    Vec3::new(v.x * cos + v.z * sin, v.y, v.z * cos - v.x * sin)
}

/// From the eyes of the player who looks through them.
pub fn from_eyes(yaw: f32, pitch: f32, swing: f32) -> Vec3 {
    let swing = (swing.max(0.0).sqrt() * std::f32::consts::PI).sin();
    let hand = turn_x(IN_HAND, -pitch.to_radians());
    let hand = turn_y(hand, -yaw.to_radians());
    turn_x(turn_y(hand, swing * 0.5), -swing * 0.7)
}

/// From the feet of a player who is seen from outside.
pub fn from_feet(body_yaw: f32, sneaking: bool) -> Vec3 {
    let (sin, cos) = body_yaw.to_radians().sin_cos();
    let (eyes, drop) = if sneaking {
        (SNEAKING_EYE_HEIGHT, SNEAKING_DROP)
    } else {
        (EYE_HEIGHT, 0.0)
    };
    Vec3::new(
        -cos * SIDE - sin * AHEAD,
        eyes - BELOW_EYES - drop,
        -sin * SIDE + cos * AHEAD,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_starts_on_the_right_in_front_of_the_angler() {
        assert!((from_feet(0.0, false) - Vec3::new(-0.35, 1.17, 0.8)).length() < 1e-5);
        assert!((from_feet(90.0, false) - Vec3::new(-0.8, 1.17, -0.35)).length() < 1e-5);
        assert!(from_feet(0.0, true).y < from_feet(0.0, false).y);
        assert!((from_eyes(0.0, 0.0, 0.0) - IN_HAND).length() < 1e-6);
        assert!((from_eyes(90.0, 0.0, 0.0) - Vec3::new(-0.35, 0.03, -0.36)).length() < 1e-5);
    }
}
