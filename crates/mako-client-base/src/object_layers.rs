//! Draws a 1.8.9 object the way a server describes it: vehicles, items, projectiles and what hangs on walls.

use glam::Vec3;
use mako_render::entities::EntityMesh;
use mako_render::object_draw::Gaze;
use mako_render::objects::{tnt_flash, tnt_swell, wobble_degrees};
use mako_render::{FrameContent, StandInstance};
use mako_world::{
    BlockState, Entity, EntityKind, OBJECT_ARMOR_STAND, OBJECT_ITEM, OBJECT_ITEM_FRAME, SLOT_HELD,
    Worn, object_size,
};

use crate::cart_layers::draw_cart;
use crate::gear;
use crate::items::{ItemIcons, ParticleIcon};

const BOAT: u8 = 1;
const MINECART: u8 = 10;
const TNT: u8 = 50;
const CRYSTAL: u8 = 51;
const ARROW: u8 = 60;
const FIREBALL: u8 = 63;
const SMALL_FIREBALL: u8 = 64;
const WITHER_SKULL: u8 = 66;
const FALLING_BLOCK: u8 = 70;
const POTION: u8 = 73;
const LEASH_KNOT: u8 = 77;
const BOBBER: u8 = 90;

const ITEM_POTION: u16 = 373;
const ITEM_FIRE_CHARGE: u16 = 385;
const ITEM_MAP: u16 = 358;

pub(crate) const BLOCK_TNT: u16 = 46;

const META_STAND: usize = 10;
const META_SKULL_BLUE: usize = 10;
const META_FRAME_TURN: usize = 9;
const META_HIT_SIDE: usize = 18;
const META_HIT_DAMAGE: usize = 19;

const TNT_FUSE: f32 = 80.0;
const BIG_FIREBALL: f32 = 2.0;
const SMALL_FIREBALL_SIZE: f32 = 0.5;

/// An object at this moment. Positions are relative to the origin of the mesh.
pub struct ObjectInstance<'a> {
    pub entity: &'a Entity,
    pub id: i32,
    pub at: Vec3,
    /// The corner of the block that something hangs in.
    pub block: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    /// Ticks since it appeared, with the part of the current one.
    pub age: f32,
    /// The part of the current tick.
    pub partial: f32,
    /// Ticks that a vehicle still rocks after a hit.
    pub hit: f32,
    /// Ticks that an arrow still trembles.
    pub shake: f32,
    /// Whole ticks left on the fuse of a cart with TNT.
    pub fuse: Option<f32>,
    /// Where a dropped item starts to float and turn.
    pub hover: f32,
    pub lamp: [f32; 3],
    /// Light level of its place as a brightness, which blocks on entities are darkened by as well.
    pub brightness: f32,
}

impl ObjectInstance<'_> {
    pub(crate) fn wobble(&self) -> f32 {
        let damage = self.entity.meta_float(META_HIT_DAMAGE) - self.partial;
        wobble_degrees(self.hit, damage, self.entity.meta_int(META_HIT_SIDE))
    }
}

/// How a block with `timer` whole ticks on its fuse swells and flashes, `partial` into a tick.
pub fn fuse_look(timer: f32, partial: f32) -> (f32, f32) {
    (tnt_swell(timer - partial + 1.0), tnt_flash(timer))
}

/// A block as the server sends it with an entity.
pub fn packed_block(packed: i32) -> BlockState {
    BlockState(((packed & 0xfff) << 4 | packed >> 12 & 15) as u16)
}

/// An armour stand with everything on it.
pub fn stand(mesh: &mut EntityMesh, object: &ObjectInstance<'_>, hurt: bool, icons: &ItemIcons) {
    const SMALL: i32 = 1;
    const ARMS: i32 = 4;
    const BARE: i32 = 8;
    let entity = object.entity;
    let flags = entity.meta_int(META_STAND);
    let stand = StandInstance {
        position: object.at,
        yaw: object.yaw,
        pose: entity.pose,
        small: flags & SMALL != 0,
        arms: flags & ARMS != 0,
        base: flags & BARE == 0,
        visible: !entity.is_invisible(),
        armour: gear::armour_from(&entity.equipment),
        hurt,
        age: object.age,
    };
    let held = entity.equipment[SLOT_HELD].as_ref();
    let held = held.and_then(|worn| icons.held(worn));
    let crown = gear::head_item(icons, &entity.equipment);
    mesh.armor_stand(&stand, held.as_ref(), crown.as_ref(), object.lamp);
}

/// How far above its feet an object takes its light.
pub fn light_height(entity: &Entity) -> f32 {
    const EYES: f32 = 0.85;
    let height = match entity.kind {
        EntityKind::XpOrb { .. } => 0.5,
        EntityKind::Object {
            kind: ARROW | TNT, ..
        } => 0.0,
        EntityKind::Object { kind, .. } => object_size(kind).map_or(0.25, |size| size.height),
        _ => 0.0,
    };
    height * EYES
}

/// Armour stands count, although the caller has to draw them.
pub fn is_drawn(kind: EntityKind) -> bool {
    match kind {
        EntityKind::XpOrb { .. } | EntityKind::Painting { .. } => true,
        EntityKind::Object { kind, .. } => {
            thrown(kind, 0).is_some()
                || matches!(
                    kind,
                    BOAT | OBJECT_ITEM
                        | MINECART
                        | TNT
                        | CRYSTAL
                        | ARROW
                        | FIREBALL
                        | SMALL_FIREBALL
                        | WITHER_SKULL
                        | FALLING_BLOCK
                        | OBJECT_ITEM_FRAME
                        | LEASH_KNOT
                        | OBJECT_ARMOR_STAND
                        | BOBBER
                )
        }
        _ => false,
    }
}

/// The item that a thrown thing shows.
fn thrown(kind: u8, data: i32) -> Option<Worn> {
    let item = match kind {
        61 => 332,
        62 => 344,
        65 => 368,
        72 => 381,
        POTION => ITEM_POTION,
        75 => 384,
        76 => 401,
        _ => return None,
    };
    let mut worn = Worn::plain(item);
    if kind == POTION {
        worn.damage = data as i16;
    }
    worn.enchanted = mako_world::item_data::always_glints(item, worn.damage);
    Some(worn)
}

/// `content` in an item frame on the `direction` side of a block.
pub fn item_frame(
    mesh: &mut EntityMesh,
    icons: &ItemIcons,
    (block, direction): (Vec3, u8),
    content: FrameContent<'_>,
    rotation: u8,
    lamp: [f32; 3],
) {
    let frame = icons.frame(matches!(content, FrameContent::Map(_)));
    mesh.item_frame(block, direction, frame.as_ref(), content, rotation, lamp);
}

/// `map`: the contents of a framed map, once the server has sent them.
pub fn draw(
    mesh: &mut EntityMesh,
    object: &ObjectInstance<'_>,
    gaze: Gaze,
    icons: &ItemIcons,
    map: Option<&mako_render::MapCard<'_>>,
) {
    let &ObjectInstance {
        entity, at, lamp, ..
    } = object;
    let worn = entity.equipment[SLOT_HELD].as_ref();
    let (kind, data) = match entity.kind {
        EntityKind::XpOrb { count } => {
            return mesh.xp_orb(at, count, object.age, gaze, lamp);
        }
        EntityKind::Object { kind, data } => (kind, data),
        _ => return,
    };
    match kind {
        OBJECT_ITEM => {
            if let Some(held) = worn.and_then(|worn| icons.held(worn)) {
                let bob = mako_physics::item_bob(object.age, object.hover);
                let spin = mako_physics::item_spin_degrees(object.age, object.hover);
                mesh.item_entity(at, spin.to_radians(), bob, entity.count, &held, lamp);
            }
        }
        OBJECT_ITEM_FRAME => {
            let held = worn.and_then(|worn| icons.held(worn));
            let content = if worn.is_some_and(|worn| worn.item == ITEM_MAP) {
                FrameContent::Map(map)
            } else {
                held.as_ref()
                    .map_or(FrameContent::Empty, FrameContent::Item)
            };
            let turn = (entity.meta_int(META_FRAME_TURN) & 7) as u8;
            let place = (object.block, (data & 3) as u8);
            item_frame(mesh, icons, place, content, turn, lamp);
        }
        BOAT => mesh.boat(at, object.yaw, object.wobble(), lamp),
        MINECART => draw_cart(mesh, object, data, icons),
        TNT => {
            if let Some(held) = icons.block_model(BlockState(BLOCK_TNT << 4)) {
                let look = fuse_look(TNT_FUSE - object.age.floor(), object.age.fract());
                mesh.primed_tnt(at, &held, look, (lamp, object.brightness));
            }
        }
        CRYSTAL => mesh.end_crystal(at, object.age, lamp),
        ARROW => mesh.arrow(at, object.yaw, object.pitch, object.shake, lamp),
        FIREBALL | SMALL_FIREBALL => {
            if let Some(ParticleIcon::Icon(icon)) = icons.particle_icon(ITEM_FIRE_CHARGE, 0) {
                let size = if kind == FIREBALL {
                    BIG_FIREBALL
                } else {
                    SMALL_FIREBALL_SIZE
                };
                mesh.fireball(at, icon, size, gaze, lamp);
            }
        }
        WITHER_SKULL => {
            let blue = entity.meta_int(META_SKULL_BLUE) & 0xff != 0;
            mesh.wither_skull(at, object.yaw, object.pitch, blue, lamp);
        }
        FALLING_BLOCK => {
            if let Some(held) = icons.block_model(packed_block(data)) {
                mesh.falling_block(at, &held, lamp);
            }
        }
        LEASH_KNOT => mesh.leash_knot(object.block + Vec3::splat(0.5), lamp),
        BOBBER => mesh.bobber(at, gaze, lamp),
        _ => {
            if let Some(held) = thrown(kind, data).and_then(|worn| icons.held(&worn)) {
                mesh.thrown_item(at, &held, gaze, lamp);
            }
        }
    }
}
