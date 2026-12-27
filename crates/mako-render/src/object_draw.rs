//! Boats, carts, projectiles and other loose things of 1.8.9, see docs/block-mesh-oracle.md.

use glam::{Mat3, Mat4, Vec3};
use mako_assets::MobTexture;
use mako_physics::orb_color;

pub use crate::cart_place::{CartBlock, cart_block_matrix};
use crate::cart_place::{cart_root, on_cart};
use crate::entities::{EntityMesh, HeldItem, Turned, sheet_uv};
pub use crate::gaze::Gaze;
pub(crate) use crate::gaze::{even, shift, turn_y};
use crate::gaze::{turn_x, turn_z, upside_down};
use crate::mob_model::{cube_box, texture_origin};
use crate::mob_parts::{
    BOAT, CRYSTAL_BASE, CRYSTAL_CORE, CRYSTAL_GLASS, Cube, KNOT, MINECART, Part, SKULL,
};
use crate::mob_rig::joint;
use crate::objects::{CartTilt, xp_icon};

const WHITE: [f32; 4] = [1.0; 4];
const ORB_SIZE: f32 = 0.3;
const CRYSTAL_TEXTURE_SCALE: f32 = 2.0;
const CRYSTAL_SHRINK: f32 = 0.875;
const ARROW_SCALE: f32 = 0.05625;
const LINE_SEGMENTS: usize = 16;

/// Texture coordinates of a quad that the client lists from the bottom left around.
fn upright(origin: (u32, u32), [u0, v0, u1, v1]: [f32; 4]) -> [[f32; 2]; 4] {
    [[u0, v1], [u1, v1], [u1, v0], [u0, v0]].map(|[u, v]| sheet_uv(origin, u, v))
}

/// A quad of height and width one whose lower edge is a quarter below the middle.
const RAISED: [[f32; 3]; 4] = [
    [-0.5, -0.25, 0.0],
    [0.5, -0.25, 0.0],
    [0.5, 0.75, 0.0],
    [-0.5, 0.75, 0.0],
];

impl EntityMesh {
    fn box_parts(&mut self, parts: &[Part], root: Mat4, texture: MobTexture) {
        let origin = texture_origin(texture);
        for part in parts {
            let m = root * joint(part.pivot, part.angles);
            for cube in part.cubes {
                self.skin_box(
                    &cube_box(cube),
                    m,
                    Mat3::IDENTITY,
                    origin,
                    WHITE,
                    [1.0, 0.0],
                );
            }
        }
    }

    pub fn boat(&mut self, position: Vec3, yaw: f32, wobble: f32, lamp: [f32; 3]) {
        let root = Mat4::from_translation(position + Vec3::Y * 0.25)
            * turn_y(180.0 - yaw)
            * turn_x(wobble)
            * upside_down();
        self.lit_by(lamp, |mesh| mesh.box_parts(&BOAT, root, MobTexture::Boat));
    }

    pub fn minecart(
        &mut self,
        id: i32,
        position: Vec3,
        tilt: CartTilt,
        content: Option<CartBlock<'_>>,
        (lamp, brightness): ([f32; 3], f32),
    ) {
        let root = cart_root(id, position, &tilt);
        self.lit_by(lamp, |mesh| {
            if let Some(block) = content {
                let m = root * on_cart(block.offset) * even(block.grow);
                if block.chest {
                    mesh.turned_block(m, block.held, Turned::Chest, 1.0, 0.0);
                } else {
                    mesh.turned_block(m, block.held, Turned::Block, brightness, block.flash);
                }
            }
            mesh.box_parts(&MINECART, root * upside_down(), MobTexture::Minecart);
        });
    }

    /// `grow` and `flash`: how a lit fuse swells and whitens the block.
    pub fn primed_tnt(
        &mut self,
        position: Vec3,
        held: &HeldItem<'_>,
        (grow, flash): (f32, f32),
        (lamp, brightness): ([f32; 3], f32),
    ) {
        let m =
            Mat4::from_translation(position + Vec3::Y * 0.5) * even(grow) * shift(-0.5, -0.5, 0.5);
        self.lit_by(lamp, |mesh| {
            mesh.turned_block(m, held, Turned::Block, brightness, flash);
        });
    }

    pub fn end_crystal(&mut self, position: Vec3, age: f32, lamp: [f32; 3]) {
        let origin = texture_origin(MobTexture::EndCrystal);
        let spin = turn_y(age * 3.0);
        let hover = (age * 0.2).sin() / 2.0 + 0.5;
        let hover = (hover * hover + hover) * 0.2;
        let axis = Vec3::new(1.0, 0.0, 1.0).normalize();
        let tilt = Mat4::from_axis_angle(axis, 60f32.to_radians());
        let base = Mat4::from_translation(position) * even(2.0) * shift(0.0, -0.5, 0.0);
        let outer = base * spin * shift(0.0, 0.8 + hover, 0.0) * tilt;
        let inner = outer * even(CRYSTAL_SHRINK) * tilt * spin;
        let core = inner * even(CRYSTAL_SHRINK) * tilt * spin;
        self.raw_normals = true;
        self.lit_by(lamp, |mesh| {
            for (cube, m) in [
                (&CRYSTAL_BASE, base),
                (&CRYSTAL_GLASS, outer),
                (&CRYSTAL_GLASS, inner),
                (&CRYSTAL_CORE, core),
            ] {
                let sheet = (origin, CRYSTAL_TEXTURE_SCALE);
                mesh.scaled_box(&cube_box(cube), m, Mat3::IDENTITY, sheet, WHITE, [1.0, 0.0]);
            }
        });
        self.raw_normals = false;
    }

    fn open_box(&mut self, cube: &Cube, m: Mat4, texture: MobTexture, lamp: [f32; 3]) {
        let origin = texture_origin(texture);
        self.living_in(lamp, |mesh| {
            mesh.skin_box(
                &cube_box(cube),
                m,
                Mat3::IDENTITY,
                origin,
                WHITE,
                [1.0, 0.0],
            );
        });
    }

    pub fn leash_knot(&mut self, position: Vec3, lamp: [f32; 3]) {
        let m = Mat4::from_translation(position) * upside_down();
        self.open_box(&KNOT, m, MobTexture::LeashKnot, lamp);
    }

    pub fn wither_skull(
        &mut self,
        position: Vec3,
        yaw: f32,
        pitch: f32,
        blue: bool,
        lamp: [f32; 3],
    ) {
        let texture = if blue {
            MobTexture::WitherInvulnerable
        } else {
            MobTexture::Wither
        };
        let m = Mat4::from_translation(position) * upside_down() * turn_y(yaw) * turn_x(pitch);
        self.open_box(&SKULL, m, texture, lamp);
    }

    /// `shake`: ticks that an arrow that has just hit still trembles.
    pub fn arrow(&mut self, position: Vec3, yaw: f32, pitch: f32, shake: f32, lamp: [f32; 3]) {
        let place = Mat4::from_translation(position);
        self.lit_by(lamp, |mesh| mesh.arrow_in(place, [yaw, pitch, shake], true));
    }

    /// An arrow in the lamp of the mesh, from where `place` puts it.
    pub(crate) fn arrow_in(&mut self, place: Mat4, [yaw, pitch, shake]: [f32; 3], lit: bool) {
        let tremble = if shake > 0.0 {
            -(shake * 3.0).sin() * shake
        } else {
            0.0
        };
        let m = place
            * turn_y(yaw - 90.0)
            * turn_z(pitch)
            * turn_z(tremble)
            * turn_x(45.0)
            * even(ARROW_SCALE)
            * shift(-4.0, 0.0, 0.0);
        let origin = texture_origin(MobTexture::Arrow);
        let tail =
            [[0.0, 5.0], [5.0, 5.0], [5.0, 10.0], [0.0, 10.0]].map(|[u, v]| sheet_uv(origin, u, v));
        let side =
            [[0.0, 0.0], [16.0, 0.0], [16.0, 5.0], [0.0, 5.0]].map(|[u, v]| sheet_uv(origin, u, v));
        let back = [[-2.0, -2.0], [-2.0, 2.0], [2.0, 2.0], [2.0, -2.0]].map(|[y, z]| [-7.0, y, z]);
        let front = [back[3], back[2], back[1], back[0]];
        // The client gives normals of the length of the scale, so an arrow is nearly unlit.
        let along = Vec3::X * ARROW_SCALE;
        let mut card = |m, corners, uv, normal| {
            if lit {
                self.gl_quad(m, corners, uv, normal, WHITE);
            } else {
                self.gl_card(m, corners, uv, WHITE);
            }
        };
        card(m, back, tail, along);
        card(m, front, tail, -along);
        for quarter in 1..=4 {
            let m = m * turn_x(90.0 * quarter as f32);
            let corners =
                [[-8.0, -2.0], [8.0, -2.0], [8.0, 2.0], [-8.0, 2.0]].map(|[x, y]| [x, y, 0.0]);
            card(m, corners, side, Vec3::Z * ARROW_SCALE);
        }
    }

    pub fn xp_orb(&mut self, position: Vec3, count: i16, age: f32, gaze: Gaze, lamp: [f32; 3]) {
        let icon = u32::from(xp_icon(count));
        let (u, v) = ((icon % 4 * 16) as f32, (icon / 4 * 16) as f32);
        let origin = texture_origin(MobTexture::ExperienceOrb);
        let uv = upright(origin, [u, v, u + 16.0, v + 16.0]);
        let [red, green, blue] = orb_color(age).map(|channel| f32::from(channel) / 255.0);
        let m = Mat4::from_translation(position) * gaze.front() * even(ORB_SIZE);
        self.raw_normals = true;
        self.lit_by(lamp, |mesh| {
            mesh.gl_quad(m, RAISED, uv, Vec3::Y, [red, green, blue, 1.0]);
        });
        self.raw_normals = false;
    }

    /// `icon`: place of the item's picture in the icon atlas and its size.
    pub fn fireball(
        &mut self,
        position: Vec3,
        icon: [f32; 3],
        size: f32,
        gaze: Gaze,
        lamp: [f32; 3],
    ) {
        let [u, v, span] = icon;
        let uv = [[u, v + span], [u + span, v + span], [u + span, v], [u, v]]
            .map(|[u, v]| crate::entities::held_uv(u, v));
        let m = Mat4::from_translation(position) * even(size) * gaze.front();
        self.lit_by(lamp, |mesh| mesh.gl_quad(m, RAISED, uv, Vec3::Y, WHITE));
    }

    pub fn bobber(&mut self, position: Vec3, gaze: Gaze, lamp: [f32; 3]) {
        let uv = upright(
            texture_origin(MobTexture::Particles),
            [8.0, 16.0, 16.0, 24.0],
        );
        let m =
            Mat4::from_translation(position) * even(0.5) * gaze.front() * shift(0.0, -0.25, 0.0);
        self.lit_by(lamp, |mesh| mesh.gl_quad(m, RAISED, uv, Vec3::Y, WHITE));
    }

    /// `half`: half the width of the line at a distance of one block from the camera at `eye`.
    pub fn fishing_line(&mut self, bobber: Vec3, hand: Vec3, eye: Vec3, half: f32) {
        let start = bobber + Vec3::Y * 0.25;
        let reach = hand - start;
        let point = |i: usize| {
            let k = i as f32 / LINE_SEGMENTS as f32;
            start + Vec3::new(reach.x * k, reach.y * (k * k + k) * 0.5, reach.z * k)
        };
        for i in 0..LINE_SEGMENTS {
            let (a, b) = (point(i), point(i + 1));
            let toward = eye - a.midpoint(b);
            self.ribbon(a, b, half * toward.length(), toward, [0.0, 0.0, 0.0, 1.0]);
        }
    }

    /// Thrown things, which show their item.
    pub fn thrown_item(&mut self, position: Vec3, held: &HeldItem<'_>, gaze: Gaze, lamp: [f32; 3]) {
        let size = if held.model.block { 0.25 } else { 0.5 };
        let m =
            Mat4::from_translation(position) * gaze.back() * even(size) * shift(-0.5, -0.5, -0.5);
        self.held_lit(m, held, lamp, 0.0);
    }
}
