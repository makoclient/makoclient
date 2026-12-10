//! Eating: holding the use button on food for its eating time, then taking
//! hunger and saturation from the food and one item from the stack.

use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};

use super::super::food::{Food, food_of};
use super::super::vitals::MAX_FOOD;
use super::*;

const ENTITY_HAND_STATE: u8 = 8;
const HAND_ACTIVE: i8 = 1;

/// A meal in progress.
#[derive(Debug, Clone, Copy)]
pub(super) struct Eating {
    menu: usize,
    item_id: i32,
    left: i32,
    food: Food,
}

impl Session {
    fn held_menu(&self) -> usize {
        HOTBAR_MENU_FIRST + usize::from(self.inventory.held_slot.min(8))
    }

    fn send_hand_state(&mut self, active: bool, out: &mut Output) -> Result<(), SessionError> {
        out.send_all(&SetEntityData {
            entity_id: self.entity_id,
            entries: vec![EntityDataEntry {
                index: ENTITY_HAND_STATE,
                value: EntityDataValue::Byte(if active { HAND_ACTIVE } else { 0 }),
            }],
        })
    }

    /// Starts eating the held item when it is food and the player is hungry
    /// enough. Returns whether the use was taken (a meal is under way).
    pub(super) fn use_held_item(
        &mut self,
        hand: i32,
        out: &mut Output,
    ) -> Result<bool, SessionError> {
        if hand != MAIN_HAND || self.config.game_mode != GameMode::Survival || self.vitals.dead {
            return Ok(false);
        }
        if self.eating.is_some() {
            return Ok(true);
        }
        let held = self.inventory.held_item();
        let Some(food) = food_of(&self.config.items, held.item_id).filter(|_| !held.is_empty())
        else {
            return Ok(false);
        };
        if self.vitals.food >= MAX_FOOD && !food.can_always_eat {
            return Ok(false);
        }
        self.eating = Some(Eating {
            menu: self.held_menu(),
            item_id: held.item_id,
            left: food.ticks,
            food,
        });
        self.send_hand_state(true, out)?;
        Ok(true)
    }

    /// Stops a meal: the use button was released, the held slot changed or
    /// a menu opened.
    pub(super) fn cancel_eating(&mut self, out: &mut Output) -> Result<(), SessionError> {
        if self.eating.take().is_some() {
            self.send_hand_state(false, out)?;
        }
        Ok(())
    }

    pub(super) fn tick_eating(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let Some(mut eating) = self.eating else {
            return Ok(());
        };
        let held = &self.inventory.player_slots[eating.menu];
        if self.vitals.dead
            || self.held_menu() != eating.menu
            || held.is_empty()
            || held.item_id != eating.item_id
        {
            return self.cancel_eating(out);
        }
        eating.left -= 1;
        if eating.left > 0 {
            self.eating = Some(eating);
            return Ok(());
        }
        self.eating = None;
        self.finish_eating(eating, out)
    }

    fn finish_eating(&mut self, eating: Eating, out: &mut Output) -> Result<(), SessionError> {
        let food = eating.food;
        self.vitals.food = (self.vitals.food + food.nutrition).min(MAX_FOOD);
        self.vitals.saturation =
            (self.vitals.saturation + food.saturation).min(self.vitals.food as f32);
        let slot = &mut self.inventory.player_slots[eating.menu];
        slot.count -= 1;
        let mut changed = vec![eating.menu];
        let mut spare = None;
        if slot.count <= 0 {
            *slot = match food.remainder {
                Some(item_id) => Slot {
                    count: 1,
                    item_id,
                    ..Slot::empty()
                },
                None => Slot::empty(),
            };
        } else if let Some(item_id) = food.remainder {
            spare = Some(Slot {
                count: 1,
                item_id,
                ..Slot::empty()
            });
        }
        if let Some(stack) = spare {
            let (touched, rest) = self.inventory.insert_stack(stack, &self.config.items);
            changed.extend(touched);
            if !rest.is_empty() {
                self.throw(rest, out);
            }
        }
        self.send_hand_state(false, out)?;
        self.send_health(out)?;
        self.send_slot_updates(&changed, out)
    }
}
