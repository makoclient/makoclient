//! Where carts and the blocks in them are drawn.

use glam::{Mat4, Vec3};

use crate::entities::HeldItem;
use crate::gaze::{even, shift, turn_x, turn_y, turn_z};
use crate::objects::CartTilt;

const CART_LIFT: f32 = 0.375;
const CART_BLOCK: f32 = 0.75;

/// So that carts in the same place do not flicker.
fn cart_nudge(id: i32) -> Vec3 {
    let l = i64::from(id).wrapping_mul(493_286_711);
    let l = l
        .wrapping_mul(l)
        .wrapping_mul(4_392_167_121)
        .wrapping_add(l.wrapping_mul(98_761));
    let axis = |bits: u32| (((l >> bits & 7) as f32 + 0.5) / 8.0 - 0.5) * 0.004;
    Vec3::new(axis(16), axis(20), axis(24))
}

/// A block shown in a cart.
#[derive(Clone, Copy)]
pub struct CartBlock<'a> {
    pub held: &'a HeldItem<'a>,
    /// Sixteenths above the floor.
    pub offset: i32,
    /// Chests are drawn like their item.
    pub chest: bool,
    pub grow: f32,
    pub flash: f32,
}

pub(crate) fn cart_root(id: i32, position: Vec3, tilt: &CartTilt) -> Mat4 {
    Mat4::from_translation(position + cart_nudge(id) + Vec3::Y * CART_LIFT)
        * turn_y(180.0 - tilt.yaw)
        * turn_z(-tilt.pitch)
        * turn_x(tilt.wobble)
}

pub(crate) fn on_cart(offset: i32) -> Mat4 {
    even(CART_BLOCK) * shift(-0.5, (offset - 8) as f32 / 16.0, 0.5)
}

/// Where the corner of the block in a cart is.
pub fn cart_block_matrix(id: i32, position: Vec3, tilt: &CartTilt, offset: i32) -> Mat4 {
    cart_root(id, position, tilt) * on_cart(offset)
}
