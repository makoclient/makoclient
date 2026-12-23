use std::sync::Arc;

use crate::SkullOwner;

pub const PLAYER_WINDOW_SLOTS: usize = 45;
pub const HOTBAR_START: usize = 36;
pub const MAIN_START: usize = 9;
pub const HOTBAR_SIZE: u8 = 9;
pub const ARMOR_START: usize = 5;
pub const ARMOR_SLOTS: usize = 4;
pub const POP_TICKS: u8 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Enchantment {
    pub id: i16,
    pub level: i16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemStack {
    pub item: u16,
    pub count: u8,
    pub damage: i16,
    pub enchantments: Vec<Enchantment>,
    pub tag_hash: u64,
    pub raw_tag: Option<Box<[u8]>>,
    pub dye: Option<u32>,
    pub skull_owner: Option<Arc<SkullOwner>>,
}

const ITEM_POTION: u16 = 373;

impl ItemStack {
    pub fn new(item: u16, count: u8, damage: i16) -> Self {
        Self {
            item,
            count,
            damage,
            enchantments: Vec::new(),
            tag_hash: 0,
            raw_tag: None,
            dye: None,
            skull_owner: None,
        }
    }

    pub fn glints(&self) -> bool {
        // Only its effects make a potion shine.
        self.item != ITEM_POTION && !self.enchantments.is_empty()
            || crate::item_data::always_glints(self.item, self.damage)
    }

    pub fn enchantment_level(&self, id: i16) -> i16 {
        self.enchantments
            .iter()
            .find(|e| e.id == id)
            .map_or(0, |e| e.level)
    }
}

#[derive(Debug, Clone)]
pub struct Inventory {
    slots: [Option<ItemStack>; PLAYER_WINDOW_SLOTS],
    stamps: [u64; PLAYER_WINDOW_SLOTS],
    next_stamp: u64,
    selected: u8,
    pop: [u8; HOTBAR_SIZE as usize],
}

impl Default for Inventory {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| None),
            stamps: [0; PLAYER_WINDOW_SLOTS],
            next_stamp: 0,
            pop: [0; HOTBAR_SIZE as usize],
            selected: 0,
        }
    }
}

impl Inventory {
    pub fn selected(&self) -> u8 {
        self.selected
    }

    pub fn select(&mut self, slot: u8) {
        self.selected = slot.min(HOTBAR_SIZE - 1);
    }

    pub fn slot(&self, index: usize) -> Option<&ItemStack> {
        self.slots.get(index)?.as_ref()
    }

    pub fn slot_mut(&mut self, index: usize) -> Option<&mut ItemStack> {
        self.slots.get_mut(index)?.as_mut()
    }

    pub fn set_slot(&mut self, index: usize, stack: Option<ItemStack>) -> bool {
        match self.slots.get_mut(index) {
            Some(slot) => {
                *slot = stack;
                self.next_stamp += 1;
                self.stamps[index] = self.next_stamp;
                true
            }
            None => false,
        }
    }

    pub fn start_pop(&mut self, index: usize) {
        if let Some(pop) = index
            .checked_sub(HOTBAR_START)
            .and_then(|slot| self.pop.get_mut(slot))
        {
            *pop = POP_TICKS;
        }
    }

    pub fn tick_pop(&mut self) {
        for pop in &mut self.pop {
            *pop = pop.saturating_sub(1);
        }
    }

    pub fn pop(&self, hotbar_slot: usize) -> u8 {
        self.pop.get(hotbar_slot).copied().unwrap_or(0)
    }

    pub fn held(&self) -> Option<&ItemStack> {
        self.slot(HOTBAR_START + usize::from(self.selected))
    }

    pub fn held_identity(&self) -> Option<(usize, u64)> {
        let index = HOTBAR_START + usize::from(self.selected);
        self.slots[index]
            .as_ref()
            .map(|_| (index, self.stamps[index]))
    }

    pub fn held_mut(&mut self) -> Option<&mut ItemStack> {
        self.slots[HOTBAR_START + usize::from(self.selected)].as_mut()
    }

    pub fn clear_held(&mut self) {
        self.slots[HOTBAR_START + usize::from(self.selected)] = None;
    }

    pub fn has_item(&self, item: u16) -> bool {
        self.carried_slots()
            .any(|i| self.slot(i).is_some_and(|s| s.item == item))
    }

    pub fn count_item(&self, item: u16) -> u16 {
        self.carried_slots()
            .filter_map(|i| self.slot(i))
            .filter(|stack| stack.item == item)
            .map(|stack| u16::from(stack.count))
            .sum()
    }

    pub fn consume_item(&mut self, item: u16) -> bool {
        let found = self
            .carried_slots()
            .find(|&i| self.slot(i).is_some_and(|s| s.item == item));
        let Some(index) = found else {
            return false;
        };
        if let Some(stack) = self.slots[index].as_mut() {
            stack.count = stack.count.saturating_sub(1);
            if stack.count == 0 {
                self.slots[index] = None;
            }
        }
        true
    }

    fn carried_slots(&self) -> impl Iterator<Item = usize> {
        (HOTBAR_START..HOTBAR_START + usize::from(HOTBAR_SIZE)).chain(MAIN_START..HOTBAR_START)
    }

    pub fn max_armor_enchantment_level(&self, id: i16) -> i16 {
        (ARMOR_START..ARMOR_START + ARMOR_SLOTS)
            .filter_map(|i| self.slot(i))
            .map(|stack| stack.enchantment_level(id))
            .max()
            .unwrap_or(0)
    }

    pub fn clear(&mut self) {
        self.slots.fill(None);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effect {
    pub id: u8,
    pub amplifier: i8,
    pub duration: i32,
}

#[derive(Debug, Clone, Default)]
pub struct Effects {
    list: Vec<Effect>,
}

impl Effects {
    pub fn apply(&mut self, effect: Effect) {
        match self.list.iter_mut().find(|e| e.id == effect.id) {
            Some(existing) if effect.amplifier > existing.amplifier => *existing = effect,
            Some(existing)
                if effect.amplifier == existing.amplifier
                    && effect.duration > existing.duration =>
            {
                existing.duration = effect.duration;
            }
            Some(_) => {}
            None => self.list.push(effect),
        }
    }

    pub fn remove(&mut self, id: u8) {
        self.list.retain(|e| e.id != id);
    }

    pub fn get(&self, id: u8) -> Option<Effect> {
        self.list.iter().find(|e| e.id == id).copied()
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    pub fn iter(&self) -> impl Iterator<Item = &Effect> {
        self.list.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn tick(&mut self) {
        for effect in &mut self.list {
            effect.duration = (effect.duration - 1).max(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_weaker_effect_packet_does_not_replace_a_stronger_one() {
        let effect = |amplifier, duration| Effect {
            id: 8,
            amplifier,
            duration,
        };
        let mut effects = Effects::default();
        effects.apply(effect(1, 100));
        effects.apply(effect(0, 500));
        assert_eq!(effects.get(8), Some(effect(1, 100)));
        effects.apply(effect(1, 400));
        assert_eq!(effects.get(8), Some(effect(1, 400)));
        effects.apply(effect(1, 200));
        assert_eq!(effects.get(8), Some(effect(1, 400)));
        effects.apply(effect(2, 50));
        assert_eq!(effects.get(8), Some(effect(2, 50)));
    }

    #[test]
    fn glints_follow_enchantments_and_special_items() {
        let mut sword = ItemStack::new(276, 1, 0);
        assert!(!sword.glints());
        sword.enchantments.push(Enchantment { id: 16, level: 1 });
        assert!(sword.glints());
        assert!(ItemStack::new(322, 1, 1).glints());
        assert!(ItemStack::new(403, 1, 0).glints());
    }

    #[test]
    fn the_pop_counts_down_per_hotbar_slot() {
        let mut inv = Inventory::default();
        inv.start_pop(HOTBAR_START + 2);
        inv.start_pop(3);
        assert_eq!(inv.pop(2), POP_TICKS);
        assert_eq!(inv.pop(0), 0);
        for _ in 0..10 {
            inv.tick_pop();
        }
        assert_eq!(inv.pop(2), 0);
    }

    fn stack(item: u16, ench: &[(i16, i16)]) -> ItemStack {
        ItemStack {
            item,
            count: 1,
            damage: 0,
            enchantments: ench
                .iter()
                .map(|&(id, level)| Enchantment { id, level })
                .collect(),
            tag_hash: 0,
            raw_tag: None,
            dye: None,
            skull_owner: None,
        }
    }

    #[test]
    fn held_follows_selected_hotbar_slot() {
        let mut inv = Inventory::default();
        assert!(inv.set_slot(HOTBAR_START + 2, Some(stack(257, &[]))));
        assert!(inv.held().is_none());
        inv.select(2);
        assert_eq!(inv.held().map(|s| s.item), Some(257));
        inv.select(200);
        assert_eq!(inv.selected(), 8);
        assert!(!inv.set_slot(PLAYER_WINDOW_SLOTS, None));
    }

    #[test]
    fn armor_enchantment_takes_the_highest_level() {
        let mut inv = Inventory::default();
        inv.set_slot(5, Some(stack(298, &[(6, 1)])));
        inv.set_slot(8, Some(stack(301, &[(6, 3)])));
        assert_eq!(inv.max_armor_enchantment_level(6), 3);
        assert_eq!(inv.max_armor_enchantment_level(7), 0);
    }

    #[test]
    fn consuming_searches_the_hotbar_before_the_main_slots() {
        let mut inv = Inventory::default();
        let mut arrows = stack(262, &[]);
        arrows.count = 2;
        inv.set_slot(10, Some(arrows.clone()));
        inv.set_slot(HOTBAR_START + 3, Some(arrows));
        assert!(inv.has_item(262));
        assert!(inv.consume_item(262));
        assert_eq!(inv.slot(HOTBAR_START + 3).map(|s| s.count), Some(1));
        assert!(inv.consume_item(262));
        assert!(inv.slot(HOTBAR_START + 3).is_none());
        assert_eq!(inv.slot(10).map(|s| s.count), Some(2));
        assert!(!inv.consume_item(1));
    }

    #[test]
    fn replacing_a_slot_changes_the_held_identity() {
        let mut inv = Inventory::default();
        inv.set_slot(HOTBAR_START, Some(stack(267, &[])));
        let before = inv.held_identity();
        assert!(before.is_some());
        inv.held_mut().unwrap().damage = 3;
        assert_eq!(inv.held_identity(), before);
        inv.set_slot(HOTBAR_START, Some(stack(267, &[])));
        assert_ne!(inv.held_identity(), before);
    }

    #[test]
    fn effects_replace_by_id() {
        let mut fx = Effects::default();
        fx.apply(Effect {
            id: 3,
            amplifier: 0,
            duration: 100,
        });
        fx.apply(Effect {
            id: 3,
            amplifier: 2,
            duration: 100,
        });
        assert_eq!(fx.get(3).map(|e| e.amplifier), Some(2));
        fx.remove(3);
        assert!(fx.get(3).is_none());
    }

    #[test]
    fn effects_count_down_but_stay_until_the_server_removes_them() {
        let mut fx = Effects::default();
        fx.apply(Effect {
            id: 1,
            amplifier: 0,
            duration: 2,
        });
        fx.apply(Effect {
            id: 10,
            amplifier: 1,
            duration: 1,
        });
        fx.tick();
        assert_eq!(fx.iter().map(|e| e.duration).collect::<Vec<_>>(), [1, 0]);
        fx.tick();
        assert_eq!(fx.iter().map(|e| e.duration).collect::<Vec<_>>(), [0, 0]);
        fx.remove(1);
        fx.remove(10);
        assert!(fx.is_empty());
    }
}
