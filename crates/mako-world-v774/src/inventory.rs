use mako_protocol::v774::entities::clientbound::{CloseContainer, OpenScreen};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::slot::clientbound::{
    ContainerSetContent, ContainerSetData, ContainerSetSlot, Cooldown, SetCursorItem,
    SetPlayerInventory,
};
use mako_protocol::v774::slot::{MAX_CONTAINER_SLOTS, Slot};
use rustc_hash::FxHashMap;

use crate::registry::{ItemRegistry, RegistryLookups};

pub const PLAYER_MENU_SLOTS: usize = 46;
/// The menu type of a crafting table in the `minecraft:menu` registry.
pub const MENU_CRAFTING: i32 = 12;
/// The menu type of a chest: three rows of nine slots.
pub const MENU_GENERIC_9X3: i32 = 2;
/// The menu type of a furnace.
pub const MENU_FURNACE: i32 = 14;
/// Menu slots a chest has before the player's storage.
pub const CHEST_MENU_SLOTS: usize = 27;
/// Menu slots a furnace has before the player's storage: input, fuel, output.
pub const FURNACE_MENU_SLOTS: usize = 3;
/// Slots of a crafting table menu: result, 3x3 grid, then the player's 36 storage slots.
pub const CRAFTING_TABLE_SLOTS: usize = 46;
/// Menu slots before the player's storage in a crafting table menu.
pub const CRAFTING_TABLE_CRAFT_SLOTS: usize = 10;

/// Menu slots before the player's storage in the menu of type `kind`, for the
/// menus that share the player's storage slots.
pub const fn menu_own_slots(kind: i32) -> Option<usize> {
    match kind {
        MENU_CRAFTING => Some(CRAFTING_TABLE_CRAFT_SLOTS),
        MENU_GENERIC_9X3 => Some(CHEST_MENU_SLOTS),
        MENU_FURNACE => Some(FURNACE_MENU_SLOTS),
        _ => None,
    }
}

const STORAGE_SLOTS: usize = 36;
const PLAYER_STORAGE_FIRST: usize = 9;
const HOTBAR_START: usize = 36;
const OFFHAND_SLOT: usize = 45;
const MENU_FIRST_STORAGE: i16 = 5;

pub const CLICK_LEFT: i8 = 0;
pub const CLICK_RIGHT: i8 = 1;
pub const DEFAULT_MAX_STACK: i32 = 64;

pub const fn player_inventory_slot_to_menu_index(slot: i32) -> Option<usize> {
    match slot {
        0..=8 => Some(HOTBAR_START + slot as usize),
        9..=35 => Some(slot as usize),
        36..=39 => Some(8 - (slot - 36) as usize),
        40 => Some(OFFHAND_SLOT),
        _ => None,
    }
}

pub fn menu_index_to_player_inventory_slot(menu: usize) -> Option<i32> {
    match menu {
        36..=44 => Some((menu - HOTBAR_START) as i32),
        9..=35 => Some(menu as i32),
        5..=8 => Some(36 + (8 - menu) as i32),
        OFFHAND_SLOT => Some(40),
        _ => None,
    }
}

pub fn max_stack_size(items: &ItemRegistry, item_id: i32) -> i32 {
    match u16::try_from(item_id).ok().and_then(|i| items.item(i)) {
        Some(entry) => entry.max_stack_size,
        None => DEFAULT_MAX_STACK,
    }
}

fn player_fill_order() -> impl Iterator<Item = usize> {
    (HOTBAR_START..PLAYER_MENU_SLOTS - 1).chain(9..HOTBAR_START)
}

pub fn same_kind(a: &Slot, b: &Slot) -> bool {
    a.item_id == b.item_id && a.added == b.added && a.removed == b.removed
}

fn empty_when_zero(slot: &mut Slot) {
    if slot.count <= 0 {
        *slot = Slot::empty();
    }
}

pub fn click_left(mut slot: Slot, mut cursor: Slot, items: &ItemRegistry) -> (Slot, Slot) {
    if cursor.is_empty() {
        return (Slot::empty(), slot);
    }
    if slot.is_empty() {
        return (cursor, Slot::empty());
    }
    if same_kind(&slot, &cursor) {
        let max = max_stack_size(items, slot.item_id);
        if slot.count < max {
            let moved = cursor.count.min(max - slot.count);
            slot.count += moved;
            cursor.count -= moved;
            empty_when_zero(&mut cursor);
        }
        return (slot, cursor);
    }
    (cursor, slot)
}

pub fn click_right(mut slot: Slot, mut cursor: Slot, items: &ItemRegistry) -> (Slot, Slot) {
    if cursor.is_empty() {
        if slot.is_empty() {
            return (slot, cursor);
        }
        let taken = (slot.count + 1) / 2;
        cursor = slot.clone();
        cursor.count = taken;
        slot.count -= taken;
        empty_when_zero(&mut slot);
        return (slot, cursor);
    }
    if slot.is_empty() {
        slot = cursor.clone();
        slot.count = 1;
        cursor.count -= 1;
        empty_when_zero(&mut cursor);
        return (slot, cursor);
    }
    if same_kind(&slot, &cursor) && slot.count < max_stack_size(items, slot.item_id) {
        slot.count += 1;
        cursor.count -= 1;
        empty_when_zero(&mut cursor);
    }
    (slot, cursor)
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenContainer {
    pub id: i32,
    pub kind: i32,
    pub title: Nbt,
    pub state_id: i32,
    pub slots: Vec<Slot>,
    pub properties: FxHashMap<i16, i16>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InventoryState {
    pub player_slots: Vec<Slot>,
    pub player_state_id: i32,
    pub cursor: Slot,
    pub held_slot: u8,
    pub open_container: Option<OpenContainer>,
    pub cooldowns: FxHashMap<String, i32>,
}

impl Default for InventoryState {
    fn default() -> Self {
        Self {
            player_slots: vec![Slot::empty(); PLAYER_MENU_SLOTS],
            player_state_id: 0,
            cursor: Slot::empty(),
            held_slot: 0,
            open_container: None,
            cooldowns: FxHashMap::default(),
        }
    }
}

impl InventoryState {
    pub fn open_screen(&mut self, p: &OpenScreen) {
        self.open_container = Some(OpenContainer {
            id: p.container_id,
            kind: p.kind,
            title: p.title.clone(),
            state_id: 0,
            slots: Vec::new(),
            properties: FxHashMap::default(),
        });
    }

    pub fn close_container(&mut self, p: &CloseContainer) -> bool {
        if let Some(open) = &self.open_container
            && (p.container_id == 0 || open.id == p.container_id)
        {
            self.open_container = None;
            return true;
        }
        false
    }

    pub fn apply_content(&mut self, p: &ContainerSetContent) -> bool {
        if p.container_id == 0 {
            self.player_state_id = p.state_id;
            for (dst, src) in self.player_slots.iter_mut().zip(p.items.iter()) {
                *dst = src.clone();
            }
            for dst in self.player_slots.iter_mut().skip(p.items.len()) {
                *dst = Slot::empty();
            }
            self.cursor = p.carried_item.clone();
            return true;
        }
        if let Some(open) = &mut self.open_container
            && open.id == p.container_id
        {
            open.state_id = p.state_id;
            open.slots = p.items.clone();
            self.cursor = p.carried_item.clone();
            for index in 0..MAX_CONTAINER_SLOTS {
                self.mirror_storage_slot(index);
            }
            return true;
        }
        false
    }

    pub fn apply_slot(&mut self, p: &ContainerSetSlot) -> bool {
        if p.container_id == -1 {
            self.cursor = p.item.clone();
            return true;
        }
        if p.container_id == -2 {
            let Some(idx) = player_inventory_slot_to_menu_index(i32::from(p.slot)) else {
                return false;
            };
            self.player_slots[idx] = p.item.clone();
            return true;
        }
        if p.container_id == 0 {
            let Some(idx) = usize::try_from(p.slot)
                .ok()
                .filter(|&i| i < self.player_slots.len())
            else {
                return false;
            };
            self.player_state_id = p.state_id;
            self.player_slots[idx] = p.item.clone();
            return true;
        }
        if let Some(open) = &mut self.open_container
            && open.id == p.container_id
        {
            let Some(idx) = usize::try_from(p.slot)
                .ok()
                .filter(|&i| i < MAX_CONTAINER_SLOTS)
            else {
                return false;
            };
            if idx >= open.slots.len() {
                open.slots.resize(idx + 1, Slot::empty());
            }
            open.state_id = p.state_id;
            open.slots[idx] = p.item.clone();
            self.mirror_storage_slot(idx);
            return true;
        }
        false
    }

    /// A block menu shares the player's storage slots: they follow the
    /// menu's own slots, so menu slot `own + n` is player menu slot `9 + n`.
    fn mirror_storage_slot(&mut self, index: usize) {
        let Some(open) = &self.open_container else {
            return;
        };
        let Some(own) = menu_own_slots(open.kind) else {
            return;
        };
        if !(own..own + STORAGE_SLOTS).contains(&index) {
            return;
        }
        if let Some(slot) = open.slots.get(index) {
            self.player_slots[index - own + PLAYER_STORAGE_FIRST] = slot.clone();
        }
    }

    pub fn apply_data(&mut self, p: &ContainerSetData) -> bool {
        if let Some(open) = &mut self.open_container
            && open.id == p.container_id
        {
            open.properties.insert(p.property, p.value);
            return true;
        }
        false
    }

    pub fn apply_cursor(&mut self, p: &SetCursorItem) {
        self.cursor = p.item.clone();
    }

    pub fn apply_player_inventory(&mut self, p: &SetPlayerInventory) -> bool {
        let Some(idx) = player_inventory_slot_to_menu_index(p.slot) else {
            return false;
        };
        self.player_slots[idx] = p.item.clone();
        true
    }

    pub fn set_held_slot(&mut self, slot: i32) -> bool {
        if (0..=8).contains(&slot) {
            self.held_slot = slot as u8;
            return true;
        }
        false
    }

    pub fn held_item(&self) -> &Slot {
        &self.player_slots[HOTBAR_START + usize::from(self.held_slot.min(8))]
    }

    pub fn held_item_name<'a>(&self, lookups: &'a RegistryLookups) -> Option<&'a str> {
        let held = self.held_item();
        if held.is_empty() {
            return None;
        }
        lookups.item_name(held.item_id)
    }

    pub fn item_name<'a>(
        &self,
        lookups: &'a RegistryLookups,
        menu_index: usize,
    ) -> Option<&'a str> {
        let slot = self.player_slots.get(menu_index)?;
        if slot.is_empty() {
            return None;
        }
        lookups.item_name(slot.item_id)
    }

    pub fn offhand_item(&self) -> &Slot {
        &self.player_slots[OFFHAND_SLOT]
    }

    pub fn bump_state_id(&mut self) {
        self.player_state_id = self.player_state_id.wrapping_add(1);
    }

    pub fn click(&mut self, menu_slot: i16, button: i8, items: &ItemRegistry) -> bool {
        if !(MENU_FIRST_STORAGE..PLAYER_MENU_SLOTS as i16).contains(&menu_slot) {
            return false;
        }
        let index = usize::from(menu_slot as u16);
        if self.player_slots[index].is_empty() && self.cursor.is_empty() {
            return false;
        }
        let (slot, cursor) = match button {
            CLICK_LEFT => click_left(self.player_slots[index].clone(), self.cursor.clone(), items),
            CLICK_RIGHT => {
                click_right(self.player_slots[index].clone(), self.cursor.clone(), items)
            }
            _ => return false,
        };
        let changed = slot != self.player_slots[index] || cursor != self.cursor;
        self.player_slots[index] = slot;
        self.cursor = cursor;
        changed
    }

    pub fn fill(&mut self, item_id: i32, mut count: i32, items: &ItemRegistry) -> Vec<usize> {
        let mut changed = Vec::new();
        if count <= 0 {
            return changed;
        }
        let max = max_stack_size(items, item_id);
        for idx in player_fill_order() {
            if count == 0 {
                break;
            }
            let slot = &mut self.player_slots[idx];
            if slot.is_empty()
                || slot.item_id != item_id
                || !slot.added.is_empty()
                || !slot.removed.is_empty()
                || slot.count >= max
            {
                continue;
            }
            let taken = (max - slot.count).min(count);
            slot.count += taken;
            count -= taken;
            changed.push(idx);
        }
        for idx in player_fill_order() {
            if count == 0 {
                break;
            }
            let slot = &mut self.player_slots[idx];
            if !slot.is_empty() {
                continue;
            }
            let taken = max.min(count);
            *slot = Slot {
                count: taken,
                item_id,
                added: Vec::new(),
                removed: Vec::new(),
            };
            count -= taken;
            changed.push(idx);
        }
        changed
    }

    /// Puts `stack` into the player's inventory like a pickup: onto matching
    /// stacks first, then into empty slots, hotbar before main inventory.
    /// Returns the changed menu slots and what did not fit.
    pub fn insert_stack(&mut self, mut stack: Slot, items: &ItemRegistry) -> (Vec<usize>, Slot) {
        let mut changed = Vec::new();
        if stack.is_empty() {
            return (changed, Slot::empty());
        }
        let max = max_stack_size(items, stack.item_id);
        for idx in player_fill_order() {
            if stack.is_empty() {
                break;
            }
            let slot = &mut self.player_slots[idx];
            if slot.is_empty() || !same_kind(slot, &stack) || slot.count >= max {
                continue;
            }
            let taken = (max - slot.count).min(stack.count);
            slot.count += taken;
            stack.count -= taken;
            changed.push(idx);
        }
        for idx in player_fill_order() {
            if stack.is_empty() {
                break;
            }
            let slot = &mut self.player_slots[idx];
            if !slot.is_empty() {
                continue;
            }
            let taken = max.min(stack.count);
            *slot = Slot {
                count: taken,
                ..stack.clone()
            };
            stack.count -= taken;
            changed.push(idx);
        }
        if stack.is_empty() {
            stack = Slot::empty();
        }
        (changed, stack)
    }

    pub fn apply_cooldown(&mut self, p: &Cooldown) {
        if p.cooldown_ticks <= 0 {
            self.cooldowns.remove(&p.cooldown_group);
        } else {
            self.cooldowns
                .insert(p.cooldown_group.clone(), p.cooldown_ticks);
        }
    }

    pub fn tick_cooldowns(&mut self) {
        self.cooldowns.retain(|_, ticks| {
            *ticks -= 1;
            *ticks > 0
        });
    }

    pub fn cooldown(&self, group: &str) -> i32 {
        self.cooldowns.get(group).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Dimension, World};

    fn item(id: i32, count: i32) -> Slot {
        Slot {
            count,
            item_id: id,
            added: Vec::new(),
            removed: Vec::new(),
        }
    }

    const MENU_MAIN_FIRST: i16 = 9;
    const MENU_HOTBAR_FIRST: i16 = 36;

    fn items() -> ItemRegistry {
        ItemRegistry::from_items_report(
            br#"{
                "minecraft:end_crystal": {"components": {"minecraft:max_stack_size": 1}},
                "minecraft:stone": {},
                "minecraft:snowball": {"components": {"minecraft:max_stack_size": 16}}
            }"#,
        )
        .unwrap()
    }

    #[test]
    fn menu_index_mapping_is_the_inverse() {
        for player_slot in 0..=40 {
            let menu = player_inventory_slot_to_menu_index(player_slot).unwrap();
            assert_eq!(menu_index_to_player_inventory_slot(menu), Some(player_slot));
        }
        assert_eq!(menu_index_to_player_inventory_slot(0), None);
        assert_eq!(menu_index_to_player_inventory_slot(4), None);
        assert_eq!(menu_index_to_player_inventory_slot(46), None);
    }

    #[test]
    fn left_click_picks_up_places_and_swaps_whole_stacks() {
        let registry = items();
        let stone = registry.index("minecraft:stone").unwrap() as i32;
        let dirt = stone + 1;
        let mut inv = InventoryState::default();

        inv.player_slots[MENU_HOTBAR_FIRST as usize] = item(stone, 32);
        assert!(
            !inv.click(4, CLICK_LEFT, &registry),
            "crafting grid is off limits"
        );
        assert!(!inv.click(46, CLICK_LEFT, &registry));
        assert!(!inv.click(-1, CLICK_LEFT, &registry));
        assert!(
            !inv.click(MENU_HOTBAR_FIRST, 2, &registry),
            "mode buttons only"
        );
        assert!(!inv.click(20, CLICK_LEFT, &registry), "both stacks empty");

        assert!(inv.click(MENU_HOTBAR_FIRST, CLICK_LEFT, &registry));
        assert!(inv.player_slots[MENU_HOTBAR_FIRST as usize].is_empty());
        assert_eq!(inv.cursor, item(stone, 32));

        assert!(inv.click(MENU_HOTBAR_FIRST, CLICK_LEFT, &registry));
        assert_eq!(
            inv.player_slots[MENU_HOTBAR_FIRST as usize],
            item(stone, 32)
        );
        assert!(inv.cursor.is_empty());

        inv.player_slots[MENU_MAIN_FIRST as usize] = item(dirt, 7);
        assert!(inv.click(MENU_HOTBAR_FIRST, CLICK_LEFT, &registry));
        assert!(inv.click(MENU_MAIN_FIRST, CLICK_LEFT, &registry));
        assert_eq!(
            inv.player_slots[MENU_MAIN_FIRST as usize],
            item(stone, 32),
            "different kinds swap"
        );
        assert_eq!(inv.cursor, item(dirt, 7));
    }

    #[test]
    fn left_click_merges_same_kind_up_to_the_stack_cap() {
        let registry = items();
        let snowball = registry.index("minecraft:snowball").unwrap() as i32;
        let mut inv = InventoryState::default();
        inv.player_slots[MENU_MAIN_FIRST as usize] = item(snowball, 14);
        inv.cursor = item(snowball, 8);

        assert!(inv.click(MENU_MAIN_FIRST, CLICK_LEFT, &registry));
        assert_eq!(
            inv.player_slots[MENU_MAIN_FIRST as usize],
            item(snowball, 16)
        );
        assert_eq!(inv.cursor, item(snowball, 6), "only the missing two moved");

        inv.player_slots[MENU_MAIN_FIRST as usize] = item(snowball, 16);
        assert!(
            !inv.click(MENU_MAIN_FIRST, CLICK_LEFT, &registry),
            "a full slot of the same kind is an identity swap"
        );
    }

    #[test]
    fn right_click_splits_and_places_single_items() {
        let registry = items();
        let stone = registry.index("minecraft:stone").unwrap() as i32;
        let mut inv = InventoryState::default();
        inv.player_slots[MENU_HOTBAR_FIRST as usize] = item(stone, 5);

        assert!(inv.click(MENU_HOTBAR_FIRST, CLICK_RIGHT, &registry));
        assert_eq!(
            inv.player_slots[MENU_HOTBAR_FIRST as usize],
            item(stone, 2),
            "the floor half stays"
        );
        assert_eq!(inv.cursor, item(stone, 3), "the ceil half is carried");

        assert!(inv.click(20, CLICK_RIGHT, &registry), "place exactly one");
        assert_eq!(inv.player_slots[20], item(stone, 1));
        assert_eq!(inv.cursor, item(stone, 2));

        assert!(inv.click(20, CLICK_RIGHT, &registry), "same kind adds one");
        assert_eq!(inv.player_slots[20], item(stone, 2));
        assert_eq!(inv.cursor, item(stone, 1));

        inv.player_slots[21] = item(stone + 1, 9);
        assert!(
            !inv.click(21, CLICK_RIGHT, &registry),
            "different kinds do not interact"
        );
        assert_eq!(inv.player_slots[21], item(stone + 1, 9));

        inv.player_slots[MENU_HOTBAR_FIRST as usize] = item(stone, 1);
        assert!(inv.click(MENU_HOTBAR_FIRST, CLICK_RIGHT, &registry));
        assert_eq!(
            inv.player_slots[MENU_HOTBAR_FIRST as usize],
            item(stone, 2),
            "the carried single adds to the same kind"
        );
        assert!(inv.cursor.is_empty());

        inv.player_slots[MENU_HOTBAR_FIRST as usize] = item(stone, 1);
        assert!(inv.click(MENU_HOTBAR_FIRST, CLICK_RIGHT, &registry));
        assert!(
            inv.player_slots[MENU_HOTBAR_FIRST as usize].is_empty(),
            "a single item is picked up whole"
        );
        assert_eq!(inv.cursor, item(stone, 1));
    }

    #[test]
    fn unstackable_items_never_merge() {
        let registry = items();
        let crystal = registry.index("minecraft:end_crystal").unwrap() as i32;
        let mut inv = InventoryState::default();
        inv.player_slots[MENU_MAIN_FIRST as usize] = item(crystal, 1);
        inv.cursor = item(crystal, 1);
        assert!(
            !inv.click(MENU_MAIN_FIRST, CLICK_LEFT, &registry),
            "full singles of one kind never move"
        );
        assert!(!inv.click(MENU_MAIN_FIRST, CLICK_RIGHT, &registry));
        assert_eq!(inv.player_slots[MENU_MAIN_FIRST as usize], item(crystal, 1));
        assert_eq!(inv.cursor, item(crystal, 1));
    }

    #[test]
    fn fill_tops_up_hotbar_first_then_uses_empty_slots() {
        let registry = items();
        let stone = registry.index("minecraft:stone").unwrap() as i32;
        let mut inv = InventoryState::default();
        inv.player_slots[MENU_MAIN_FIRST as usize] = item(stone, 60);
        inv.player_slots[MENU_HOTBAR_FIRST as usize] = item(stone, 62);

        let changed = inv.fill(stone, 3, &registry);
        assert_eq!(
            changed,
            vec![MENU_HOTBAR_FIRST as usize, MENU_MAIN_FIRST as usize],
            "hotbar partial stacks fill before main rows"
        );
        assert_eq!(inv.player_slots[MENU_HOTBAR_FIRST as usize].count, 64);
        assert_eq!(inv.player_slots[MENU_MAIN_FIRST as usize].count, 61);

        let changed = inv.fill(stone, 65, &registry);
        assert_eq!(changed.len(), 2);
        assert_eq!(
            inv.player_slots[MENU_MAIN_FIRST as usize].count, 64,
            "existing stacks top up first"
        );
        let placed = changed[1];
        assert_eq!(
            inv.player_slots[placed],
            item(stone, 62),
            "the overflow opens the first empty slot in fill order"
        );
        assert_eq!(placed, MENU_HOTBAR_FIRST as usize + 1);

        assert!(inv.fill(stone, 0, &registry).is_empty());
        assert!(inv.fill(stone, -2, &registry).is_empty());
    }

    #[test]
    fn insert_stack_merges_then_fills_and_returns_what_does_not_fit() {
        let registry = items();
        let stone = registry.index("minecraft:stone").unwrap() as i32;
        let mut inv = InventoryState::default();
        inv.player_slots[MENU_HOTBAR_FIRST as usize] = item(stone, 62);
        let (changed, rest) = inv.insert_stack(item(stone, 5), &registry);
        assert!(rest.is_empty());
        assert_eq!(
            changed,
            vec![MENU_HOTBAR_FIRST as usize, MENU_HOTBAR_FIRST as usize + 1]
        );
        assert_eq!(inv.player_slots[MENU_HOTBAR_FIRST as usize].count, 64);
        assert_eq!(inv.player_slots[MENU_HOTBAR_FIRST as usize + 1].count, 3);

        let mut patched = item(stone, 1);
        patched.removed = vec![3];
        let (changed, _) = inv.insert_stack(patched.clone(), &registry);
        assert_eq!(changed, vec![MENU_HOTBAR_FIRST as usize + 2]);
        assert_eq!(inv.player_slots[MENU_HOTBAR_FIRST as usize + 2], patched);

        let mut full = InventoryState::default();
        for slot in full.player_slots.iter_mut().take(PLAYER_MENU_SLOTS - 1) {
            *slot = item(stone, 64);
        }
        let (changed, rest) = full.insert_stack(item(stone, 7), &registry);
        assert!(changed.is_empty());
        assert_eq!(rest, item(stone, 7));
        assert_eq!(full.insert_stack(Slot::empty(), &registry).1, Slot::empty());
    }

    #[test]
    fn player_inventory_mapping_and_slot_updates_match_vanilla() {
        assert_eq!(player_inventory_slot_to_menu_index(0), Some(36));
        assert_eq!(player_inventory_slot_to_menu_index(8), Some(44));
        assert_eq!(player_inventory_slot_to_menu_index(9), Some(9));
        assert_eq!(player_inventory_slot_to_menu_index(35), Some(35));
        assert_eq!(player_inventory_slot_to_menu_index(36), Some(8));
        assert_eq!(player_inventory_slot_to_menu_index(37), Some(7));
        assert_eq!(player_inventory_slot_to_menu_index(38), Some(6));
        assert_eq!(player_inventory_slot_to_menu_index(39), Some(5));
        assert_eq!(player_inventory_slot_to_menu_index(40), Some(45));
        assert_eq!(player_inventory_slot_to_menu_index(41), None);
        assert_eq!(player_inventory_slot_to_menu_index(-1), None);

        let mut inv = InventoryState::default();
        assert!(inv.set_held_slot(2));
        assert!(!inv.set_held_slot(9));

        assert!(inv.apply_player_inventory(&SetPlayerInventory {
            slot: 2,
            item: item(100, 1),
        }));
        assert!(inv.apply_player_inventory(&SetPlayerInventory {
            slot: 40,
            item: item(200, 1),
        }));
        assert!(inv.apply_player_inventory(&SetPlayerInventory {
            slot: 39,
            item: item(300, 1),
        }));
        assert!(!inv.apply_player_inventory(&SetPlayerInventory {
            slot: 99,
            item: item(1, 1),
        }));
        assert_eq!(inv.held_item().item_id, 100);
        assert_eq!(inv.offhand_item().item_id, 200);
        assert_eq!(inv.player_slots[5].item_id, 300);

        assert!(inv.apply_slot(&ContainerSetSlot {
            container_id: -1,
            state_id: 99,
            slot: -1,
            item: item(400, 16),
        }));
        assert_eq!(inv.cursor.item_id, 400);
        assert_eq!(inv.player_state_id, 0);

        assert!(inv.apply_slot(&ContainerSetSlot {
            container_id: -2,
            state_id: 77,
            slot: 36,
            item: item(500, 1),
        }));
        assert_eq!(inv.player_slots[8].item_id, 500);
        assert_eq!(inv.player_state_id, 0);

        assert!(inv.apply_slot(&ContainerSetSlot {
            container_id: 0,
            state_id: 4,
            slot: 10,
            item: item(600, 32),
        }));
        assert_eq!(inv.player_slots[10].item_id, 600);
        assert_eq!(inv.player_state_id, 4);

        inv.apply_cursor(&SetCursorItem {
            item: Slot::empty(),
        });
        assert!(inv.cursor.is_empty());

        let mut items = vec![Slot::empty(); PLAYER_MENU_SLOTS];
        items[38] = item(700, 5);
        assert!(inv.apply_content(&ContainerSetContent {
            container_id: 0,
            state_id: 8,
            items,
            carried_item: item(800, 2),
        }));
        assert_eq!(inv.player_state_id, 8);
        assert_eq!(inv.held_item().item_id, 700);
        assert_eq!(inv.cursor.item_id, 800);
    }

    #[test]
    fn open_container_cooldowns_and_world_reset_work() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.inventory.open_screen(&OpenScreen {
            container_id: 3,
            kind: 2,
            title: Nbt::String("Chest".into()),
        });
        assert!(world.inventory.apply_content(&ContainerSetContent {
            container_id: 3,
            state_id: 1,
            items: vec![item(10, 64), item(11, 12)],
            carried_item: Slot::empty(),
        }));
        assert!(world.inventory.apply_slot(&ContainerSetSlot {
            container_id: 3,
            state_id: 2,
            slot: 5,
            item: item(12, 1),
        }));
        assert!(world.inventory.apply_data(&ContainerSetData {
            container_id: 3,
            property: 0,
            value: 150,
        }));
        let open = world.inventory.open_container.as_ref().unwrap();
        assert_eq!(open.slots.len(), 6);
        assert_eq!(open.slots[5].item_id, 12);
        assert_eq!(open.properties.get(&0), Some(&150));

        assert!(
            !world
                .inventory
                .close_container(&CloseContainer { container_id: 9 })
        );
        world.reset(Dimension::NETHER);
        assert!(world.inventory.open_container.is_none());

        world.inventory.open_screen(&OpenScreen {
            container_id: 4,
            kind: 0,
            title: Nbt::String("Hopper".into()),
        });
        assert!(
            world
                .inventory
                .close_container(&CloseContainer { container_id: 4 })
        );

        world.inventory.apply_cooldown(&Cooldown {
            cooldown_group: "minecraft:ender_pearl".into(),
            cooldown_ticks: 2,
        });
        assert_eq!(world.inventory.cooldown("minecraft:ender_pearl"), 2);
        world.inventory.tick_cooldowns();
        assert_eq!(world.inventory.cooldown("minecraft:ender_pearl"), 1);
        world.inventory.tick_cooldowns();
        assert_eq!(world.inventory.cooldown("minecraft:ender_pearl"), 0);
    }

    #[test]
    fn a_crafting_table_menu_shares_the_players_storage_slots() {
        let mut inventory = InventoryState::default();
        inventory.open_screen(&OpenScreen {
            container_id: 5,
            kind: MENU_CRAFTING,
            title: Nbt::String("Crafting".into()),
        });
        let mut items = vec![Slot::empty(); CRAFTING_TABLE_SLOTS];
        items[0] = item(4, 2);
        items[10] = item(7, 3);
        items[45] = item(8, 64);
        assert!(inventory.apply_content(&ContainerSetContent {
            container_id: 5,
            state_id: 6,
            items,
            carried_item: item(9, 1),
        }));
        assert_eq!(inventory.player_slots[9], item(7, 3));
        assert_eq!(inventory.player_slots[44], item(8, 64));
        assert_eq!(
            inventory.player_slots[0],
            Slot::empty(),
            "the result is not the player's"
        );
        assert_eq!(inventory.cursor, item(9, 1));

        assert!(inventory.apply_slot(&ContainerSetSlot {
            container_id: 5,
            state_id: 7,
            slot: 37,
            item: item(2, 5),
        }));
        assert_eq!(inventory.player_slots[36], item(2, 5));
        assert!(inventory.apply_slot(&ContainerSetSlot {
            container_id: 5,
            state_id: 8,
            slot: 3,
            item: item(1, 1),
        }));
        assert_eq!(
            inventory.player_slots[2],
            Slot::empty(),
            "grid slots stay in the menu"
        );
        assert_eq!(
            inventory.open_container.as_ref().unwrap().slots[3],
            item(1, 1)
        );
    }
}
