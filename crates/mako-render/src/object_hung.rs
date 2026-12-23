//! Paintings, item frames, dropped items and falling blocks of 1.8.9.

use glam::{Mat4, Vec3};
use mako_assets::MobTexture;
use mako_physics::{copy_offsets, stack_copies};

use crate::entities::{EntityMesh, FrameContent, HeldItem, Turned, sheet_uv};
use crate::mob_model::texture_origin;
use crate::object_draw::{even, shift, turn_y};
use crate::objects::{PAINTING_ART, facing, painting_center};

const TILE: f32 = 16.0;
pub(crate) const ITEM_LIFT: f32 = 0.25;
const FRAME_DEPTH: f32 = 0.4375;
const MAP_PIXELS: f32 = 128.0;

/// A side of a painting's tile: corners as signs of x, y and z, texture coordinates and normal.
type Side = ([[f32; 3]; 4], [[f32; 2]; 4], Vec3);

/// The wood of the sides and the back, in sixteenths of the sheet. The edges show one line of texels.
const WOOD: [Side; 5] = [
    (
        [[1., 1., 1.], [-1., 1., 1.], [-1., -1., 1.], [1., -1., 1.]],
        [[192., 0.], [208., 0.], [208., 16.], [192., 16.]],
        Vec3::Z,
    ),
    (
        [[1., 1., -1.], [-1., 1., -1.], [-1., 1., 1.], [1., 1., 1.]],
        [[192., 0.5], [208., 0.5], [208., 0.5], [192., 0.5]],
        Vec3::Y,
    ),
    (
        [
            [1., -1., 1.],
            [-1., -1., 1.],
            [-1., -1., -1.],
            [1., -1., -1.],
        ],
        [[192., 0.5], [208., 0.5], [208., 0.5], [192., 0.5]],
        Vec3::NEG_Y,
    ),
    (
        [[1., 1., 1.], [1., -1., 1.], [1., -1., -1.], [1., 1., -1.]],
        [[192.5, 0.], [192.5, 16.], [192.5, 16.], [192.5, 0.]],
        Vec3::NEG_X,
    ),
    (
        [
            [-1., 1., -1.],
            [-1., -1., -1.],
            [-1., -1., 1.],
            [-1., 1., 1.],
        ],
        [[192.5, 0.], [192.5, 16.], [192.5, 16.], [192.5, 0.]],
        Vec3::X,
    ),
];

/// How bright the terrain draws a side.
fn block_shade(normal: Vec3) -> f32 {
    if normal.y > 0.5 {
        1.0
    } else if normal.y < -0.5 {
        0.5
    } else if normal.z.abs() > 0.5 {
        0.8
    } else {
        0.6
    }
}

fn half_turn(on: bool) -> Mat4 {
    if on { turn_y(180.0) } else { Mat4::IDENTITY }
}

impl EntityMesh {
    /// `lamp` gives the light at a point, as every block of a painting has its own.
    pub fn painting(
        &mut self,
        block: Vec3,
        motive: u8,
        direction: u8,
        lamp: impl Fn(Vec3) -> [f32; 3],
    ) {
        let Some(art) = PAINTING_ART.get(usize::from(motive)) else {
            return;
        };
        let centre = painting_center(block, art, direction);
        let left = facing(direction).cross(Vec3::Y);
        let m = Mat4::from_translation(centre)
            * turn_y(180.0 - 90.0 * f32::from(direction & 3))
            * even(1.0 / TILE);
        let sheet = texture_origin(MobTexture::Paintings);
        let (width, height) = (art.width as f32, art.height as f32);
        for column in 0..art.width / 16 {
            for row in 0..art.height / 16 {
                let (x, y) = (column as f32 * TILE, row as f32 * TILE);
                let (x0, y0) = (x - width / 2.0, y - height / 2.0);
                let (u, v) = (art.x as f32 + width - x, art.y as f32 + height - y);
                let place = |[sx, sy, sz]: [f32; 3]| {
                    [
                        x0 + TILE * (sx + 1.0) / 2.0,
                        y0 + TILE * (sy + 1.0) / 2.0,
                        sz / 2.0,
                    ]
                };
                let picture: Side = (
                    [
                        [1., -1., -1.],
                        [-1., -1., -1.],
                        [-1., 1., -1.],
                        [1., 1., -1.],
                    ],
                    [[u - TILE, v], [u, v], [u, v - TILE], [u - TILE, v - TILE]],
                    Vec3::NEG_Z,
                );
                let middle = centre
                    + left * ((x0 + TILE / 2.0) / TILE)
                    + Vec3::Y * ((y0 + TILE / 2.0) / TILE);
                self.lit_by(lamp(middle), |mesh| {
                    for (corners, uv, normal) in std::iter::once(picture).chain(WOOD) {
                        let uv = uv.map(|[u, v]| sheet_uv(sheet, u, v));
                        mesh.gl_quad(m, corners.map(place), uv, normal, [1.0; 4]);
                    }
                });
            }
        }
    }

    /// `frame`: the wooden frame, which is a block model of its own.
    pub fn item_frame(
        &mut self,
        block: Vec3,
        direction: u8,
        frame: Option<&HeldItem<'_>>,
        content: FrameContent<'_>,
        rotation: u8,
        lamp: [f32; 3],
    ) {
        let root = Mat4::from_translation(block + Vec3::splat(0.5))
            * turn_y(180.0 - 90.0 * f32::from(direction & 3));
        if let Some(frame) = frame {
            self.held_lit(root * shift(-0.5, -0.5, -0.5), frame, lamp, 0.0);
        }
        let turned = |eighths: u8| {
            root * shift(0.0, 0.0, FRAME_DEPTH)
                * Mat4::from_rotation_z((f32::from(eighths) * 45.0).to_radians())
        };
        match content {
            FrameContent::Map(Some(map)) => {
                let half = MAP_PIXELS / 2.0;
                let m = turned(rotation % 4 * 2 + 4)
                    * even(1.0 / MAP_PIXELS)
                    * shift(-half, half, -1.0)
                    * Mat4::from_scale(Vec3::new(1.0, -1.0, -1.0));
                self.framed_map_card(m, map, lamp);
            }
            FrameContent::Item(held) => {
                let flat = !held.model.block;
                let front = half_turn(flat || held.model.builtin.half_turned(true));
                let size = if flat { 0.5 } else { 0.25 };
                let m = turned(rotation & 7) * front * even(size) * shift(-0.5, -0.5, -0.5);
                // The client puts the lamps next to the item instead of in the world.
                self.lit_by(lamp, |mesh| mesh.held_as_it_is(m, held));
            }
            FrameContent::Map(None) | FrameContent::Empty => {}
        }
    }

    pub fn item_entity(
        &mut self,
        base: Vec3,
        spin: f32,
        bob: f32,
        count: u8,
        held: &HeldItem<'_>,
        lamp: [f32; 3],
    ) {
        let flat = !held.model.block;
        let size = if flat { 0.5 } else { 0.25 };
        let copies = stack_copies(count);
        let front = half_turn(held.model.builtin.half_turned(false));
        let turned = Mat4::from_translation(base + Vec3::Y * (ITEM_LIFT + bob))
            * Mat4::from_rotation_y(spin);
        for offset in copy_offsets(copies, flat).iter().take(copies) {
            let m = turned
                * Mat4::from_translation(Vec3::from(*offset))
                * front
                * even(size)
                * shift(-0.5, -0.5, -0.5);
            self.held_lit(m, held, lamp, 0.0);
        }
    }

    /// A block out of its place, drawn like the terrain. `base`: the middle of its lower side.
    pub fn falling_block(&mut self, base: Vec3, held: &HeldItem<'_>, lamp: [f32; 3]) {
        let m = Mat4::from_translation(base) * shift(-0.5, 0.0, -0.5);
        self.lit_by(lamp, |mesh| {
            mesh.turned_block(m, held, Turned::Terrain(block_shade), 1.0, 0.0);
        });
    }
}
