//! Draws a 1.8.9 mob with everything it wears, holds and carries.

use mako_render::entities::EntityMesh;
use mako_render::mob_model::{Grip, MobInstance, MobKind, holds_items, wears_head_items};
use mako_render::{HeadItem, MobDraw};
use mako_world::{BlockState, EQUIPMENT_SLOTS, SLOT_HELD, Worn};

use crate::gear;
use crate::items::ItemIcons;

pub const PUMPKIN: u16 = 86;
const POPPY: u16 = 38;
const RED_MUSHROOM: u16 = 40;
const CHEST: u16 = 54;
const ENDER_CHEST: u16 = 130;
const TRAPPED_CHEST: u16 = 146;
const BOW: u16 = 261;
const FISHING_ROD: u16 = 346;
const CARROT_ON_A_STICK: u16 = 398;

fn grip(item: u16) -> Grip {
    match item {
        CHEST | TRAPPED_CHEST | ENDER_CHEST => Grip::Block,
        BOW => Grip::Bow,
        FISHING_ROD | CARROT_ON_A_STICK => Grip::Rod,
        // Tools and swords, stick, bone and blaze rod.
        256..=258 | 267..=280 | 283..=286 | 290..=294 | 352 | 369 => Grip::Tool,
        _ => Grip::Flat,
    }
}

pub fn draw(
    mesh: &mut EntityMesh,
    mob: &MobInstance,
    equipment: &[Option<Worn>; EQUIPMENT_SLOTS],
    icons: &ItemIcons,
) {
    collect(mob, equipment, icons).draw(mesh);
}

/// What `draw` draws, for a `MobCrowd`.
pub fn collect<'a>(
    mob: &MobInstance,
    equipment: &'a [Option<Worn>; EQUIPMENT_SLOTS],
    icons: &'a ItemIcons,
) -> MobDraw<'a> {
    let mob = MobInstance {
        holding: equipment[SLOT_HELD].is_some(),
        ..*mob
    };
    let mut draw = MobDraw::new(mob);
    let block = |id: u16, meta: u8| icons.block_model(BlockState(id << 4 | u16::from(meta)));
    draw.held = equipment[SLOT_HELD]
        .as_ref()
        .and_then(|worn| Some((icons.held(worn)?, grip(worn.item))));
    if mob.rose > 0.0 {
        draw.rose = block(POPPY, 0);
    }
    if mob.kind == MobKind::Mooshroom && !mob.look.invisible {
        draw.mushrooms = block(RED_MUSHROOM, 0);
    }
    let pumpkin = Worn::plain(PUMPKIN);
    draw.crown = if mob.kind == MobKind::Snowman {
        let held = icons.held(&pumpkin);
        held.filter(|_| !mob.look.invisible)
            .map(|held| HeadItem { held, skull: false })
    } else {
        gear::head_item(icons, equipment).filter(|_| wears_head_items(mob.kind))
    };
    if holds_items(mob.kind) {
        draw.after_item = mob.holding || draw.crown.as_ref().is_some_and(|crown| !crown.skull);
        let armour = gear::armour_from(equipment);
        draw.armour = armour.iter().any(Option::is_some).then_some(armour);
    }
    if mob.kind == MobKind::Enderman && mob.look.carried != 0 {
        draw.carried = block(mob.look.carried, mob.look.carried_meta);
    }
    draw
}
