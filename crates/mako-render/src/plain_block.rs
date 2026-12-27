//! Blocks that the mesher draws without a baked model, as a model that an entity can carry.

use mako_assets::{HeldModel, HeldQuad, ItemDisplay, TINT_NONE};
use mako_world::BlockState;
use mako_world::blocks::{RenderKind, render_tables, tint};

/// Places in the tints of a carried block.
const GRASS: u8 = 0;
const FOLIAGE: u8 = 1;

type Icon = [f32; 3];
type Side = ([[f32; 3]; 4], [f32; 3]);

/// By face: the corners from the top left one down and around, and the normal.
const CUBE: [Side; 6] = [
    (
        [[0., 1., 0.], [0., 1., 1.], [1., 1., 1.], [1., 1., 0.]],
        [0., 1., 0.],
    ),
    (
        [[0., 0., 1.], [0., 0., 0.], [1., 0., 0.], [1., 0., 1.]],
        [0., -1., 0.],
    ),
    (
        [[1., 1., 0.], [1., 0., 0.], [0., 0., 0.], [0., 1., 0.]],
        [0., 0., -1.],
    ),
    (
        [[0., 1., 1.], [0., 0., 1.], [1., 0., 1.], [1., 1., 1.]],
        [0., 0., 1.],
    ),
    (
        [[1., 1., 1.], [1., 0., 1.], [1., 0., 0.], [1., 1., 0.]],
        [1., 0., 0.],
    ),
    (
        [[0., 1., 0.], [0., 0., 0.], [0., 0., 1.], [0., 1., 1.]],
        [-1., 0., 0.],
    ),
];

const L: f32 = 0.05;
const H: f32 = 0.95;
/// Both sides of the two sheets of a plant. The client rounds their slanted normals to one axis.
const PLANT: [Side; 4] = [
    (
        [[H, 1., L], [H, 0., L], [L, 0., H], [L, 1., H]],
        [0., 0., -1.],
    ),
    (
        [[L, 1., H], [L, 0., H], [H, 0., L], [H, 1., L]],
        [0., 0., 1.],
    ),
    (
        [[L, 1., L], [L, 0., L], [H, 0., H], [H, 1., H]],
        [0., 0., 1.],
    ),
    (
        [[H, 1., H], [H, 0., H], [L, 0., L], [L, 1., L]],
        [0., 0., -1.],
    ),
];

fn quad(&(corners, normal): &Side, [u, v, size]: Icon, tint: u8) -> HeldQuad {
    HeldQuad {
        atlas: None,
        corners,
        uv: [[u, v], [u, v + size], [u + size, v + size], [u + size, v]],
        normal,
        tint: match tint::blended(tint) {
            tint::GRASS => GRASS,
            tint::FOLIAGE => FOLIAGE,
            _ => TINT_NONE,
        },
    }
}

pub fn plain_model(state: BlockState, icon: &dyn Fn(&str) -> Option<Icon>) -> Option<HeldModel> {
    let tables = render_tables();
    let look = tables.state(state);
    let find = |id: u16| {
        let name = tables.texture_name(id);
        icon(&format!("blocks/{name}"))
    };
    let mut quads = Vec::new();
    match look.kind {
        RenderKind::Air | RenderKind::Unsupported => return None,
        RenderKind::Cross => {
            let icon = find(look.tex[0])?;
            quads.extend(PLANT.iter().map(|side| quad(side, icon, look.tint[0])));
        }
        _ => {
            for (face, side) in CUBE.iter().enumerate() {
                let overlay = look.overlay[face];
                let base = if overlay == 0 {
                    look.tint[face]
                } else {
                    tint::NONE
                };
                quads.push(quad(side, find(look.tex[face])?, base).flipped());
                if overlay != 0 {
                    quads.push(quad(side, find(overlay)?, look.tint[face]).flipped());
                }
            }
        }
    }
    Some(HeldModel {
        quads,
        block: true,
        builtin: mako_assets::Builtin::None,
        third_person: ItemDisplay::default(),
        first_person: ItemDisplay::default(),
        head: ItemDisplay::default(),
    })
}
