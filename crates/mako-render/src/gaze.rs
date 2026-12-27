//! Turns and shifts of objects, also towards the camera.

use glam::{Mat4, Vec3};

pub(crate) fn shift(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z))
}

pub(crate) fn turn_y(degrees: f32) -> Mat4 {
    Mat4::from_rotation_y(degrees.to_radians())
}

pub(crate) fn turn_x(degrees: f32) -> Mat4 {
    Mat4::from_rotation_x(degrees.to_radians())
}

pub(crate) fn turn_z(degrees: f32) -> Mat4 {
    Mat4::from_rotation_z(degrees.to_radians())
}

pub(crate) fn even(scale: f32) -> Mat4 {
    Mat4::from_scale(Vec3::splat(scale))
}

pub(crate) fn upside_down() -> Mat4 {
    Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0))
}

/// Where the camera looks, by which the client turns flat things towards it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gaze {
    pub yaw: f32,
    pub pitch: f32,
}

impl Gaze {
    pub(crate) fn front(self) -> Mat4 {
        turn_y(180.0 - self.yaw) * turn_x(-self.pitch)
    }

    /// Items in flight show their back.
    pub(crate) fn back(self) -> Mat4 {
        turn_y(-self.yaw) * turn_x(self.pitch)
    }
}
