//! Minecarts of 1.8.9 with the block they carry.

use mako_render::entities::EntityMesh;
use mako_render::object_draw::{CartBlock, cart_block_matrix};
use mako_render::tile_mesh::spawner_cage;
use mako_render::{CartTilt, MobInstance, MobKind};
use mako_world::spawner::SpawnerSpin;
use mako_world::{BlockState, Entity, Worn};

use crate::items::ItemIcons;
use crate::object_layers::{BLOCK_TNT, ObjectInstance, fuse_look, packed_block};

const BLOCK_CHEST: u16 = 54;
const BLOCK_FURNACE: u16 = 61;
const LIT_FURNACE: u16 = 62;
const BLOCK_SPAWNER: u16 = 52;
const BLOCK_COMMAND: u16 = 137;
const BLOCK_HOPPER: u16 = 154;
const FACING_NORTH: u16 = 2;
const META_FURNACE_LIT: usize = 16;
const META_CART_BLOCK: usize = 20;
const META_CART_OFFSET: usize = 21;
const META_CART_CUSTOM: usize = 22;

/// The block that a cart shows and how many sixteenths it is raised.
fn cart_block(entity: &Entity, kind: i32) -> (BlockState, i32) {
    let of = |id: u16, meta: u16| BlockState(id << 4 | meta);
    if entity.meta_int(META_CART_CUSTOM) & 1 != 0 {
        let state = packed_block(entity.meta_int(META_CART_BLOCK));
        return (state, entity.meta_int(META_CART_OFFSET));
    }
    match kind {
        1 => (of(BLOCK_CHEST, FACING_NORTH), 8),
        2 if entity.meta_int(META_FURNACE_LIT) & 1 != 0 => (of(LIT_FURNACE, FACING_NORTH), 6),
        2 => (of(BLOCK_FURNACE, FACING_NORTH), 6),
        3 => (of(BLOCK_TNT, 0), 6),
        4 => (of(BLOCK_SPAWNER, 0), 6),
        5 => (of(BLOCK_HOPPER, 0), 1),
        6 => (of(BLOCK_COMMAND, 0), 6),
        _ => (BlockState::AIR, 6),
    }
}

fn is_chest(id: u16) -> bool {
    matches!(id, BLOCK_CHEST | 130 | 146)
}

pub(crate) fn draw_cart(
    mesh: &mut EntityMesh,
    object: &ObjectInstance<'_>,
    kind: i32,
    icons: &ItemIcons,
) {
    let (state, offset) = cart_block(object.entity, kind);
    let chest = is_chest(state.id());
    let held = if chest {
        icons.held(&Worn::plain(state.id()))
    } else {
        icons.block_model(state)
    };
    let (grow, flash) = match object.fuse {
        Some(timer) if state.id() == BLOCK_TNT => fuse_look(timer, object.partial),
        _ => (1.0, 0.0),
    };
    let content = held.as_ref().map(|held| CartBlock {
        held,
        offset,
        chest,
        grow,
        flash,
    });
    let tilt = CartTilt {
        yaw: object.yaw,
        pitch: object.pitch,
        wobble: object.wobble(),
    };
    let mob = (state.id() == BLOCK_SPAWNER).then(|| {
        let ticks = (object.age - object.partial).round() as u32;
        SpawnerSpin::after(ticks).degrees(object.partial)
    });
    mesh.minecart(
        object.id,
        object.at,
        tilt,
        content,
        (object.lamp, object.brightness),
    );
    if let Some(degrees) = mob {
        let pig = MobInstance::caged(MobKind::Pig, object.lamp, object.partial);
        let block = cart_block_matrix(object.id, object.at, &tilt, offset);
        mesh.spawner_mob(&pig, block * spawner_cage(degrees));
    }
}
