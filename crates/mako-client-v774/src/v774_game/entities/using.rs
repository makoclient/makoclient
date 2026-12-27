//! What a player's hand does with its item, seen from outside: how the arms go and which model of
//! the item shows (a raised shield, the stages of a bow, a crossbow and a brush).

use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::slot::Slot;
use mako_render::first_person::HandUse;
use mako_render::v774::use_arms::ArmUse;
use mako_world_v774::{Entity, World};

use super::LIVING_FLAGS;
use super::dropped::{MAIN_HAND, OFF_HAND};
use crate::v774_hand::use_model;
use crate::v774_item_use::{crossbow_charge_ticks, loaded_crossbow_model};

/// How long the use of a brush lasts, in ticks.
const BRUSH_TICKS: f32 = 200.0;

/// The hand in use, if the entity data says one is.
pub fn active_hand(entity: &Entity) -> Option<u8> {
    match entity.metadata.get(&LIVING_FLAGS) {
        Some(EntityDataValue::Byte(flags)) if flags & 1 != 0 => {
            Some(if flags & 2 != 0 { OFF_HAND } else { MAIN_HAND })
        }
        _ => None,
    }
}

/// Whether a crossbow, which may be loaded, is in one of the hands.
pub fn holds_crossbow(world: &World, entity: &Entity) -> bool {
    [MAIN_HAND, OFF_HAND].iter().any(|hand| {
        let stack = entity.equipment.get(hand);
        stack.is_some_and(|stack| world.item_name(stack.item_id) == Some("minecraft:crossbow"))
    })
}

/// The arm of `hand` and the model its item shows instead of its own while it is used. `using` is
/// how long the active hand is in use.
pub fn hand_use<'a>(
    world: &'a World,
    entity: &Entity,
    hand: u8,
    using: Option<f32>,
) -> Option<(ArmUse, Option<&'a str>)> {
    let stack = entity
        .equipment
        .get(&hand)
        .filter(|stack| !stack.is_empty())?;
    let name = world.item_name(stack.item_id)?;
    if let Some(loaded) = loaded_crossbow_model(name, stack, |id| world.item_name(id)) {
        return Some((ArmUse::Loaded, Some(loaded)));
    }
    let ticks = using.filter(|_| active_hand(entity) == Some(hand));
    let (arm, using) = match ticks {
        Some(ticks) => of_item(world, stack, name, ticks),
        None => (ArmUse::None, HandUse::None),
    };
    Some((arm, use_model(name, using)))
}

fn of_item(world: &World, stack: &Slot, name: &str, ticks: f32) -> (ArmUse, HandUse) {
    match name {
        "minecraft:shield" => (ArmUse::Block, HandUse::Block),
        "minecraft:bow" => (ArmUse::Bow, HandUse::Bow { drawn: ticks }),
        "minecraft:trident" => (ArmUse::Trident, HandUse::Trident { drawn: ticks }),
        "minecraft:crossbow" => {
            let charge = crossbow_charge_ticks(stack, |id| {
                world.registries.name("minecraft:enchantment", id)
            })
            .max(1) as f32;
            let using = HandUse::Crossbow {
                drawn: ticks,
                charge,
            };
            (ArmUse::Load((ticks / charge).min(1.0)), using)
        }
        "minecraft:goat_horn" => (ArmUse::Horn, HandUse::Horn),
        "minecraft:brush" => {
            let remaining = BRUSH_TICKS - ticks;
            (ArmUse::Brush, HandUse::Brush { remaining })
        }
        _ => (ArmUse::None, HandUse::None),
    }
}
