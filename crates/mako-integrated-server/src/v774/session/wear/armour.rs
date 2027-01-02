//! Armour wears by what hits the player (`traces/1.21.11-server-wear/armour.json`, runs 53168766407
//! and 53174682349).

use mako_protocol::v774::slot::DataComponent;
use mako_world_v774::worn::Worn;
use serde_json::Value;

use super::{Output, Part, Session, SessionError, part};

const DAMAGE_RESISTANT_ID: i32 = 27;
/// Feet, legs, chest and head in the player's menu: the order in which they break.
const WORN: [usize; 4] = [8, 7, 6, 5];
const DAMAGE_TYPES: &str = "minecraft:damage_type";
const IS_FIRE: &str = "minecraft:is_fire";
/// The kinds of damage by fire that netherite did not wear by: campfire, fireball, hot floor, in
/// fire, lava and a fireball of nobody. For a server without the game's tags.
const FIRE_TYPES: [i32; 6] = [3, 14, 20, 21, 24, 46];

/// What a hit of this strength before armour costs every piece. A quarter was expected
/// beforehand, and the 35 strengths from 0 to 60 that were measured confirm it.
fn hit_cost(amount: f32) -> i32 {
    if amount > 0.0 {
        ((amount / 4.0).floor() as i32).max(1)
    } else {
        0
    }
}

impl Session {
    /// Wears everything the player wears by a hit of `amount` before armour. The player is told of
    /// the slots in the next tick, as by the real server: its client takes what breaks from them.
    pub(crate) fn wear_armour(
        &mut self,
        amount: f32,
        damage_type: i32,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let cost = hit_cost(amount);
        for menu in WORN {
            let wears = self.takes_wear(menu, damage_type) && self.wear(menu, cost, out)?;
            if wears && !self.worn_out.contains(&menu) {
                self.worn_out.push(menu);
            }
        }
        Ok(())
    }

    /// Tells the player what its armour has lost since the last tick.
    pub(crate) fn tell_wear(&mut self, out: &mut Output) -> Result<(), SessionError> {
        if self.worn_out.is_empty() {
            return Ok(());
        }
        let slots = std::mem::take(&mut self.worn_out);
        self.send_slot_updates(&slots, out)
    }

    /// Whether what is worn in this slot pays for a hit of this kind.
    fn takes_wear(&self, menu: usize, damage_type: i32) -> bool {
        let items = &self.config.items;
        let stack = &self.inventory.player_slots[menu];
        let pays = match Worn::by_id(items, stack) {
            Some(Worn::Own(own)) => own.damageable,
            Some(Worn::Usual(usual)) => {
                usual.get("damage_on_hurt").and_then(Value::as_bool) != Some(false)
            }
            None => false,
        };
        if !pays {
            return false;
        }
        let resistant = part(
            items,
            stack,
            DAMAGE_RESISTANT_ID,
            "minecraft:damage_resistant",
        );
        let tag = match &resistant {
            Some(Part::Own(DataComponent::DamageResistant(tag))) => Some(tag.as_str()),
            Some(Part::Usual(usual)) => usual.get("types").and_then(Value::as_str),
            _ => None,
        };
        !tag.is_some_and(|tag| self.is_damage(damage_type, tag.trim_start_matches('#')))
    }

    /// Whether the tag holds this kind of damage.
    fn is_damage(&self, damage_type: i32, tag: &str) -> bool {
        let tags = self.config.data.iter().flat_map(|data| &data.tags);
        let mut tags = tags.filter(|tags| tags.registry == DAMAGE_TYPES).peekable();
        if tags.peek().is_none() {
            return tag == IS_FIRE && FIRE_TYPES.contains(&damage_type);
        }
        let mut sets = tags.flat_map(|tags| &tags.tags);
        sets.any(|set| set.name == tag && set.entries.contains(&damage_type))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mako_protocol::packet::Packet;
    use mako_protocol::v774::configuration::{RegistryTags, TagSet};
    use mako_protocol::v774::slot::clientbound::ContainerSetSlot;

    use super::super::tests::{session, stack};
    use super::*;
    use crate::v774::game_data::{EntityIds, GameData};

    /// The client shows the crumbs of what is in its slot when it hears that it broke.
    #[test]
    fn armour_is_gone_a_tick_after_it_broke() {
        let mut session = session();
        let last = vec![DataComponent::Damage(194)];
        session.inventory.player_slots[8] = stack(&session, "iron_boots", last);
        let mut out = Output::default();
        session.wear_armour(4.0, 28, &mut out).unwrap();
        assert_eq!((out.broadcast.len(), out.own.len()), (1, 0));
        session.tell_wear(&mut out).unwrap();
        session.tell_wear(&mut out).unwrap();
        assert_eq!(out.own.len(), 1);
        let set = ContainerSetSlot::decode(&out.own[0]).unwrap();
        assert!(set.slot == 8 && set.item.is_empty());
    }

    /// A world with the game's data asks its tags what a piece resists.
    #[test]
    fn what_armour_resists_is_in_the_tags_of_the_game() {
        const IN_FIRE: i32 = 21;
        const MOB_ATTACK: i32 = 28;
        let tag = |name: &str, entries: Vec<i32>| TagSet {
            name: format!("minecraft:{name}"),
            entries,
        };
        let set = |registry: &str, tags| RegistryTags {
            registry: format!("minecraft:{registry}"),
            tags,
        };
        let mut session = session();
        session.config.data = Some(Arc::new(GameData {
            registries: Vec::new(),
            tags: vec![
                set("item", vec![tag("blows", vec![IN_FIRE])]),
                set(
                    "damage_type",
                    vec![
                        tag("is_fire", vec![IN_FIRE]),
                        tag("blows", vec![MOB_ATTACK]),
                    ],
                ),
            ],
            entity_ids: EntityIds::default(),
        }));
        for (resists, by_fire, by_blow) in [
            (None, true, true),
            (Some("minecraft:is_fire"), false, true),
            (Some("minecraft:blows"), true, false),
            (Some("minecraft:nothing"), true, true),
        ] {
            let resists = resists.map(|tag| DataComponent::DamageResistant(tag.into()));
            let boots = stack(&session, "iron_boots", resists.into_iter().collect());
            session.inventory.player_slots[8] = boots;
            let wears = [IN_FIRE, MOB_ATTACK].map(|kind| session.takes_wear(8, kind));
            assert_eq!(wears, [by_fire, by_blow]);
        }
    }
}
