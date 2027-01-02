//! What a use click on an animal does to the item in either hand.

use mako_protocol::v774::entities::serverbound::UseItem;
use mako_protocol::v774::slot::Slot;
use mako_world_v774::inventory::{PLAYER_MENU_SLOTS, stack_limit, stow};
use mako_world_v774::worn::PutOn;
use mako_world_v774::{RegistryLookups, WornOn};

use super::{HOTBAR_MENU_FIRST, MAIN_HAND, Output, PlayerMode, Session, SessionError};

pub(super) const OFFHAND_MENU_SLOT: usize = 45;
const STORAGE_MENU_FIRST: usize = 9;
/// The number of the Curse of Binding in this server's registries.
pub(super) const BINDING_CURSE: i32 = 2;

impl Session {
    pub(super) fn hand_menu_slot(&self, hand: i32) -> usize {
        if hand == MAIN_HAND {
            HOTBAR_MENU_FIRST + usize::from(self.inventory.held_slot.min(8))
        } else {
            OFFHAND_MENU_SLOT
        }
    }

    fn hand_slot(&self, hand: i32) -> &Slot {
        &self.inventory.player_slots[self.hand_menu_slot(hand)]
    }

    /// Item ids in the main and off hand, 0 for an empty one.
    pub(crate) fn held_ids(&self) -> [i32; 2] {
        [0, 1].map(|hand| {
            let slot = self.hand_slot(hand);
            if slot.is_empty() { 0 } else { slot.item_id }
        })
    }

    /// The name of the item in `hand`.
    pub(crate) fn hand_item_name(&self, hand: i32) -> Option<String> {
        let slot = self.hand_slot(hand);
        if slot.is_empty() {
            return None;
        }
        let index = u16::try_from(slot.item_id).ok()?;
        self.config.items.name(index).map(str::to_owned)
    }

    /// Puts the stack in the hand on, as the client does in the tick of its click.
    pub(crate) fn put_on_held(
        &mut self,
        used: &UseItem,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let items = &self.config.items;
        let selected = self.hand_menu_slot(MAIN_HAND);
        let menu = self.hand_menu_slot(used.hand);
        let stack = self.hand_slot(used.hand);
        let item = u16::try_from(stack.item_id).ok();
        let item = item.and_then(|id| items.item(id));
        // No tag of the game that names who wears an item has players in it.
        let Some(on) = WornOn::by_use(item, stack, &RegistryLookups::default()) else {
            return Ok(());
        };
        let there = on.own_slot(selected);
        let slots = &mut self.inventory.player_slots;
        let Some(now) = slots.get(there) else {
            return Ok(());
        };
        let creative = self.mode == PlayerMode::Creative;
        let Some(mut put) = PutOn::of(&slots[menu], now, creative, Some(BINDING_CURSE)) else {
            return Ok(());
        };
        let before = slots.clone();
        slots[menu] = put.hand;
        slots[there] = put.worn;
        if !put.aside.is_empty() {
            let max = stack_limit(items, &put.aside);
            let (rows, offhand) = slots.split_at_mut(OFFHAND_MENU_SLOT);
            let rows = &mut rows[STORAGE_MENU_FIRST..];
            let held = selected - HOTBAR_MENU_FIRST;
            stow(rows, &mut offhand[0], held, max, &mut put.aside);
        }
        let changed: Vec<usize> = (0..PLAYER_MENU_SLOTS)
            .filter(|&slot| slots[slot] != before[slot])
            .collect();
        if !put.aside.is_empty() && !creative {
            self.throw(put.aside, out);
        }
        self.send_slot_updates(&changed, out)
    }

    /// Uses up one item from `hand` in survival.
    pub(crate) fn spend_held(&mut self, hand: i32, out: &mut Output) -> Result<(), SessionError> {
        if !self.mode.mortal() {
            return Ok(());
        }
        let menu = self.hand_menu_slot(hand);
        let slot = &mut self.inventory.player_slots[menu];
        if slot.is_empty() {
            return Ok(());
        }
        slot.count -= 1;
        if slot.count <= 0 {
            *slot = Slot::empty();
        }
        self.send_slot_updates(&[menu], out)
    }

    /// Uses up one of the container in `hand` and hands over the filled one. What does not fit
    /// in the inventory is returned to be dropped.
    pub(crate) fn fill_held(
        &mut self,
        hand: i32,
        filled: &str,
        out: &mut Output,
    ) -> Result<Option<Slot>, SessionError> {
        let Some(item_id) = self.config.items.index(filled).map(i32::from) else {
            return Ok(None);
        };
        let stack = Slot {
            count: 1,
            item_id,
            added: Vec::new(),
            removed: Vec::new(),
        };
        let menu = self.hand_menu_slot(hand);
        let creative = self.mode == PlayerMode::Creative;
        if creative
            && self
                .inventory
                .player_slots
                .iter()
                .any(|slot| !slot.is_empty() && slot.item_id == item_id)
        {
            return Ok(None);
        }
        if !creative {
            if self.inventory.player_slots[menu].count <= 1 {
                self.inventory.player_slots[menu] = stack;
                self.send_slot_updates(&[menu], out)?;
                return Ok(None);
            }
            self.spend_held(hand, out)?;
        }
        let (changed, rest) = self.inventory.insert_stack(stack, &self.config.items);
        self.send_slot_updates(&changed, out)?;
        Ok((!rest.is_empty() && !creative).then_some(rest))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mako_protocol::v774::slot::DataComponent;
    use mako_world_v774::ItemRegistry;

    use super::*;
    use crate::save::GameMode;
    use crate::v774::session::ServerConfig;

    const ITEMS: &[u8] = br##"{"minecraft:air": {}, "minecraft:bucket": {},
        "minecraft:milk_bucket": {},
        "minecraft:shears": {"components": {"minecraft:max_damage": 2}},
        "minecraft:iron_helmet": {"components": {"minecraft:equippable": {"slot": "head"}}},
        "minecraft:shield": {"components": {"minecraft:equippable":
            {"slot": "offhand", "swappable": false}}},
        "minecraft:iron_horse_armor": {"components": {"minecraft:equippable":
            {"slot": "body", "allowed_entities": "#minecraft:can_wear_horse_armor"}}}}"##;

    fn session(item: &str, count: i32) -> Session {
        let items = ItemRegistry::from_items_report(ITEMS).unwrap();
        let item_id = i32::from(items.index(item).unwrap());
        let mut session = Session::new(ServerConfig {
            game_mode: GameMode::Survival,
            items: Arc::new(items),
            ..Default::default()
        });
        session.inventory.player_slots[HOTBAR_MENU_FIRST] = Slot {
            count,
            item_id,
            added: Vec::new(),
            removed: Vec::new(),
        };
        session
    }

    #[test]
    fn a_milked_bucket_becomes_milk_and_a_stack_keeps_the_rest() {
        let mut out = Output::default();
        let mut one = session("minecraft:bucket", 1);
        assert_eq!(
            one.fill_held(0, "minecraft:milk_bucket", &mut out).unwrap(),
            None
        );
        assert_eq!(
            one.hand_item_name(0).as_deref(),
            Some("minecraft:milk_bucket")
        );
        let mut two = session("minecraft:bucket", 2);
        two.fill_held(0, "minecraft:milk_bucket", &mut out).unwrap();
        assert_eq!(two.hand_item_name(0).as_deref(), Some("minecraft:bucket"));
        assert_eq!(two.hand_slot(0).count, 1);
        let milk = two.config.items.index("minecraft:milk_bucket").unwrap();
        assert!(
            two.inventory
                .player_slots
                .iter()
                .any(|slot| slot.item_id == i32::from(milk) && !slot.is_empty())
        );
    }

    /// The server has to end where the client is after its own guess (`1.21.11-wear-use`).
    #[test]
    fn a_helmet_in_the_hand_is_put_on() {
        let used = UseItem {
            hand: 0,
            sequence: 1,
            yaw: 0.0,
            pitch: 0.0,
        };
        let mut out = Output::default();
        let mut one = session("minecraft:iron_helmet", 1);
        let helmet = one.hand_slot(0).clone();
        one.put_on_held(&used, &mut out).unwrap();
        assert!(one.hand_slot(0).is_empty());
        assert_eq!(one.inventory.player_slots[5], helmet);
        assert_eq!(out.own.len(), 2);
        // A second one, which is the same, stays in the hand.
        one.inventory.player_slots[HOTBAR_MENU_FIRST] = helmet.clone();
        one.put_on_held(&used, &mut out).unwrap();
        assert_eq!(*one.hand_slot(0), helmet);
        for kept in ["minecraft:shield", "minecraft:iron_horse_armor"] {
            let mut session = session(kept, 1);
            session.put_on_held(&used, &mut out).unwrap();
            assert!(!session.hand_slot(0).is_empty(), "{kept}");
        }
        assert_eq!(out.own.len(), 2);
    }

    #[test]
    fn shears_wear_out() {
        let mut out = Output::default();
        let mut session = session("minecraft:shears", 1);
        session.wear_held_by(0, 1, &mut out).unwrap();
        assert_eq!(session.hand_slot(0).added, vec![DataComponent::Damage(1)]);
        session.wear_held_by(0, 1, &mut out).unwrap();
        assert!(session.hand_slot(0).is_empty());
    }
}
