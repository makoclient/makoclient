//! The container menus of the integrated server: the 2x2 grid of the player
//! menu (menu slots 0 to 4, kept in the player inventory), the 3x3 grid of a
//! crafting table, the 27 slots of a chest and the three slots of a furnace.
//! Crafting menus put the result in slot 0 and the grid after it; every menu
//! ends with the player's 36 storage slots.

use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::slot::Slot;
use mako_world_v774::inventory::{
    CLICK_LEFT, CLICK_RIGHT, CRAFTING_TABLE_CRAFT_SLOTS, PLAYER_MENU_SLOTS, click_left,
    click_right, max_stack_size, same_kind,
};
use mako_world_v774::{InventoryState, ItemRegistry};

use super::containers::{
    CHEST_SLOTS, FURNACE_FUEL, FURNACE_INPUT, FURNACE_OUTPUT, FURNACE_PROPERTIES, FURNACE_SLOTS,
    is_fuel,
};
use super::recipes::RecipeBook;

pub const MODE_PICKUP: i32 = 0;
pub const MODE_QUICK_MOVE: i32 = 1;

const RESULT: usize = 0;
const PLAYER_GRID_WIDTH: usize = 2;
const TABLE_GRID_WIDTH: usize = 3;
const PLAYER_STORAGE_START: usize = 9;
const STORAGE_SLOTS: usize = 36;
const MAIN_SLOTS: usize = 27;
const MAX_CONTAINER_ID: i32 = 100;
// Items that stay behind in the grid when a recipe uses them up.
const REMAINDERS: [(&str, &str); 2] = [
    ("minecraft:milk_bucket", "minecraft:bucket"),
    ("minecraft:honey_bottle", "minecraft:glass_bottle"),
];

/// The menus that sit next to the player's own storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Table,
    Chest,
    Furnace,
}

impl Kind {
    /// Menu slots before the player's storage.
    pub fn own_slots(self) -> usize {
        match self {
            Kind::Table => CRAFTING_TABLE_CRAFT_SLOTS,
            Kind::Chest => CHEST_SLOTS,
            Kind::Furnace => FURNACE_SLOTS,
        }
    }

    fn total_slots(self) -> usize {
        self.own_slots() + STORAGE_SLOTS
    }
}

#[derive(Debug)]
struct Open {
    id: i32,
    state_id: i32,
    kind: Kind,
    pos: Option<BlockPos>,
    slots: Vec<Slot>,
    shown: Vec<Slot>,
    properties: [i16; FURNACE_PROPERTIES],
}

/// What changed in an open block menu since it was last sent.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MenuChanges {
    pub slots: Vec<usize>,
    pub properties: Vec<(i16, i16)>,
}

/// The open menu, the player's own or a container.
#[derive(Debug, Default)]
pub struct Crafting {
    table: Option<Open>,
    last_id: i32,
}

struct Menu<'a> {
    inventory: &'a mut InventoryState,
    table: Option<&'a mut Vec<Slot>>,
    kind: Option<Kind>,
}

fn note(changes: &mut Vec<usize>, slot: usize) {
    if !changes.contains(&slot) {
        changes.push(slot);
    }
}

impl Menu<'_> {
    fn crafting(&self) -> bool {
        matches!(self.kind, None | Some(Kind::Table))
    }

    fn own_slots(&self) -> usize {
        self.kind.map_or(0, Kind::own_slots)
    }

    fn grid_width(&self) -> usize {
        if self.kind == Some(Kind::Table) {
            TABLE_GRID_WIDTH
        } else {
            PLAYER_GRID_WIDTH
        }
    }

    fn storage_start(&self) -> usize {
        self.kind.map_or(PLAYER_STORAGE_START, Kind::own_slots)
    }

    fn grid(&self) -> std::ops::Range<usize> {
        if self.crafting() {
            1..1 + self.grid_width() * self.grid_width()
        } else {
            0..0
        }
    }

    fn main_slots(&self) -> std::ops::Range<usize> {
        self.storage_start()..self.storage_start() + MAIN_SLOTS
    }

    fn hotbar_slots(&self) -> std::ops::Range<usize> {
        self.storage_start() + MAIN_SLOTS..self.storage_start() + STORAGE_SLOTS
    }

    fn player_index(&self, slot: usize) -> usize {
        slot + PLAYER_STORAGE_START - self.storage_start()
    }

    fn get(&self, slot: usize) -> &Slot {
        match &self.table {
            Some(table) if slot < self.own_slots() => &table[slot],
            Some(_) => &self.inventory.player_slots[self.player_index(slot)],
            None => &self.inventory.player_slots[slot],
        }
    }

    fn get_mut(&mut self, slot: usize) -> &mut Slot {
        let own = self.own_slots();
        if slot >= own && self.table.is_some() {
            let index = self.player_index(slot);
            return &mut self.inventory.player_slots[index];
        }
        match &mut self.table {
            Some(table) => &mut table[slot],
            None => &mut self.inventory.player_slots[slot],
        }
    }

    /// Whether the player may put `stack` into `slot`: furnace outputs take
    /// nothing and the fuel slot only fuel.
    fn may_place(&self, slot: usize, stack: &Slot, items: &ItemRegistry) -> bool {
        match self.kind {
            Some(Kind::Furnace) => match slot {
                FURNACE_OUTPUT => false,
                FURNACE_FUEL => is_fuel(items, stack.item_id),
                _ => true,
            },
            _ => true,
        }
    }

    /// Hotbar first, then the main grid: where vanilla puts returned items.
    fn inventory_order(&self) -> Vec<usize> {
        self.hotbar_slots().chain(self.main_slots()).collect()
    }

    fn refresh_result(&mut self, recipes: &RecipeBook, changes: &mut Vec<usize>) {
        let cells: Vec<Option<i32>> = self
            .grid()
            .map(|slot| {
                let stack = self.get(slot);
                (!stack.is_empty()).then_some(stack.item_id)
            })
            .collect();
        let result = match recipes.find(&cells, self.grid_width()) {
            Some(crafted) => Slot {
                count: crafted.count,
                item_id: crafted.item_id,
                ..Slot::empty()
            },
            None => Slot::empty(),
        };
        if *self.get(RESULT) != result {
            *self.get_mut(RESULT) = result;
            note(changes, RESULT);
        }
    }

    fn room_for(&self, order: &[usize], stack: &Slot, items: &ItemRegistry) -> bool {
        let max = max_stack_size(items, stack.item_id);
        let free: i32 = order
            .iter()
            .map(|&slot| {
                let held = self.get(slot);
                if held.is_empty() {
                    max
                } else if same_kind(held, stack) {
                    (max - held.count).max(0)
                } else {
                    0
                }
            })
            .sum();
        free >= stack.count
    }

    /// Merges into matching stacks first, then fills empty slots, both in
    /// `order`. Returns what did not fit.
    fn insert(
        &mut self,
        order: &[usize],
        mut stack: Slot,
        items: &ItemRegistry,
        changes: &mut Vec<usize>,
    ) -> Slot {
        let max = max_stack_size(items, stack.item_id);
        for &slot in order {
            if stack.is_empty() {
                break;
            }
            let held = self.get_mut(slot);
            if held.is_empty() || !same_kind(held, &stack) || held.count >= max {
                continue;
            }
            let moved = (max - held.count).min(stack.count);
            held.count += moved;
            stack.count -= moved;
            note(changes, slot);
        }
        for &slot in order {
            if stack.is_empty() {
                break;
            }
            if !self.get(slot).is_empty() {
                continue;
            }
            let moved = stack.count.min(max);
            *self.get_mut(slot) = Slot {
                count: moved,
                ..stack.clone()
            };
            stack.count -= moved;
            note(changes, slot);
        }
        if stack.is_empty() {
            Slot::empty()
        } else {
            stack
        }
    }

    /// One craft was taken: every grid slot gives up one item.
    fn consume_grid(&mut self, items: &ItemRegistry, changes: &mut Vec<usize>) {
        for slot in self.grid() {
            let held = self.get(slot);
            if held.is_empty() {
                continue;
            }
            let remainder = remainder_of(items, held.item_id);
            let held = self.get_mut(slot);
            held.count -= 1;
            let emptied = held.is_empty();
            if emptied {
                *held = Slot::empty();
            }
            note(changes, slot);
            let Some(item_id) = remainder else {
                continue;
            };
            let leftover = Slot {
                count: 1,
                item_id,
                ..Slot::empty()
            };
            if emptied {
                *self.get_mut(slot) = leftover;
            } else {
                let order = self.inventory_order();
                self.insert(&order, leftover, items, changes);
            }
        }
    }

    fn click_result(&mut self, recipes: &RecipeBook, items: &ItemRegistry) -> Vec<usize> {
        let mut changes = Vec::new();
        let result = self.get(RESULT).clone();
        if result.is_empty() {
            return changes;
        }
        let cursor = &mut self.inventory.cursor;
        if cursor.is_empty() {
            *cursor = result;
        } else if same_kind(cursor, &result)
            && cursor.count + result.count <= max_stack_size(items, result.item_id)
        {
            cursor.count += result.count;
        } else {
            return changes;
        }
        note(&mut changes, RESULT);
        self.consume_grid(items, &mut changes);
        self.refresh_result(recipes, &mut changes);
        changes
    }

    fn shift_result(&mut self, recipes: &RecipeBook, items: &ItemRegistry) -> Vec<usize> {
        let mut changes = Vec::new();
        let order: Vec<usize> = self.main_slots().chain(self.hotbar_slots()).rev().collect();
        loop {
            let result = self.get(RESULT).clone();
            if result.is_empty() || !self.room_for(&order, &result, items) {
                break;
            }
            self.insert(&order, result, items, &mut changes);
            self.consume_grid(items, &mut changes);
            self.refresh_result(recipes, &mut changes);
        }
        changes
    }

    /// Takes a furnace's output stack: whole into an empty cursor, or onto
    /// a cursor holding the same item as far as it fits.
    fn take_output(&mut self, slot: usize, items: &ItemRegistry) -> Vec<usize> {
        let output = self.get(slot).clone();
        if output.is_empty() {
            return Vec::new();
        }
        let cursor = &mut self.inventory.cursor;
        if cursor.is_empty() {
            *cursor = output;
        } else if same_kind(cursor, &output)
            && cursor.count + output.count <= max_stack_size(items, output.item_id)
        {
            cursor.count += output.count;
        } else {
            return Vec::new();
        }
        *self.get_mut(slot) = Slot::empty();
        vec![slot]
    }

    fn pickup(
        &mut self,
        slot: usize,
        button: i8,
        recipes: &RecipeBook,
        items: &ItemRegistry,
    ) -> Vec<usize> {
        if self.crafting() && slot == RESULT {
            return self.click_result(recipes, items);
        }
        if self.kind == Some(Kind::Furnace) && slot == FURNACE_OUTPUT {
            return self.take_output(slot, items);
        }
        let mut changes = Vec::new();
        let held = self.get(slot).clone();
        let cursor = self.inventory.cursor.clone();
        if !cursor.is_empty() && !self.may_place(slot, &cursor, items) {
            return changes;
        }
        let (held_after, cursor_after) = if button == CLICK_LEFT {
            click_left(held.clone(), cursor.clone(), items)
        } else {
            click_right(held.clone(), cursor.clone(), items)
        };
        if held_after == held && cursor_after == cursor {
            return changes;
        }
        *self.get_mut(slot) = held_after;
        self.inventory.cursor = cursor_after;
        note(&mut changes, slot);
        if self.grid().contains(&slot) {
            self.refresh_result(recipes, &mut changes);
        }
        changes
    }

    /// Where a shift click sends the stack in `slot`.
    fn quick_move_order(
        &self,
        slot: usize,
        stack: &Slot,
        recipes: &RecipeBook,
        items: &ItemRegistry,
    ) -> Vec<usize> {
        let storage: Vec<usize> = self.main_slots().chain(self.hotbar_slots()).rev().collect();
        match self.kind {
            Some(Kind::Chest) if slot < CHEST_SLOTS => storage,
            Some(Kind::Chest) => (0..CHEST_SLOTS).collect(),
            Some(Kind::Furnace) if slot < FURNACE_SLOTS => storage,
            Some(Kind::Furnace) if recipes.smelt(stack.item_id).is_some() => vec![FURNACE_INPUT],
            Some(Kind::Furnace) if is_fuel(items, stack.item_id) => vec![FURNACE_FUEL],
            _ if self.main_slots().contains(&slot) => self.hotbar_slots().collect(),
            _ if self.hotbar_slots().contains(&slot) => self.main_slots().collect(),
            _ => self.inventory_order(),
        }
    }

    fn quick_move(
        &mut self,
        slot: usize,
        recipes: &RecipeBook,
        items: &ItemRegistry,
    ) -> Vec<usize> {
        if self.crafting() && slot == RESULT {
            return self.shift_result(recipes, items);
        }
        let mut changes = Vec::new();
        let stack = self.get(slot).clone();
        if stack.is_empty() {
            return changes;
        }
        let order = self.quick_move_order(slot, &stack, recipes, items);
        let rest = self.insert(&order, stack.clone(), items, &mut changes);
        if rest.count == stack.count {
            return changes;
        }
        *self.get_mut(slot) = rest;
        note(&mut changes, slot);
        if self.grid().contains(&slot) {
            self.refresh_result(recipes, &mut changes);
        }
        changes
    }

    /// Hands the grid and the cursor stack back to the inventory and returns
    /// what did not fit.
    fn give_back(&mut self, items: &ItemRegistry) -> Vec<Slot> {
        let order = self.inventory_order();
        let mut ignored = Vec::new();
        let mut stacks: Vec<Slot> = self.grid().map(|slot| self.get(slot).clone()).collect();
        stacks.push(std::mem::replace(&mut self.inventory.cursor, Slot::empty()));
        let cleared: Vec<usize> = if self.crafting() {
            self.grid().chain([RESULT]).collect()
        } else {
            Vec::new()
        };
        for slot in cleared {
            *self.get_mut(slot) = Slot::empty();
        }
        stacks
            .into_iter()
            .filter(|stack| !stack.is_empty())
            .map(|stack| self.insert(&order, stack, items, &mut ignored))
            .filter(|rest| !rest.is_empty())
            .collect()
    }
}

fn remainder_of(items: &ItemRegistry, item_id: i32) -> Option<i32> {
    let name = u16::try_from(item_id).ok().and_then(|id| items.name(id))?;
    let (_, remainder) = REMAINDERS.iter().find(|(used, _)| *used == name)?;
    items.index(remainder).map(i32::from)
}

impl Crafting {
    fn menu<'a>(&'a mut self, inventory: &'a mut InventoryState) -> Menu<'a> {
        Menu {
            inventory,
            kind: self.table.as_ref().map(|open| open.kind),
            table: self.table.as_mut().map(|open| &mut open.slots),
        }
    }

    /// The container id clients use: 0 for the player menu.
    pub fn container_id(&self) -> i32 {
        self.table.as_ref().map_or(0, |open| open.id)
    }

    pub fn state_id(&self, inventory: &InventoryState) -> i32 {
        self.table
            .as_ref()
            .map_or(inventory.player_state_id, |open| open.state_id)
    }

    pub fn bump_state_id(&mut self, inventory: &mut InventoryState) -> i32 {
        match &mut self.table {
            Some(open) => {
                open.state_id = open.state_id.wrapping_add(1);
                open.state_id
            }
            None => {
                inventory.bump_state_id();
                inventory.player_state_id
            }
        }
    }

    pub fn slot(&self, inventory: &InventoryState, slot: usize) -> Slot {
        match &self.table {
            Some(open) if slot < open.kind.own_slots() => open.slots[slot].clone(),
            Some(open) => {
                inventory.player_slots[slot + PLAYER_STORAGE_START - open.kind.own_slots()].clone()
            }
            None => inventory.player_slots[slot].clone(),
        }
    }

    /// Every slot of the open menu, as a content packet carries them.
    pub fn contents(&self, inventory: &InventoryState) -> Vec<Slot> {
        match &self.table {
            Some(open) => open
                .slots
                .iter()
                .chain(&inventory.player_slots[PLAYER_STORAGE_START..PLAYER_MENU_SLOTS - 1])
                .cloned()
                .collect(),
            None => inventory.player_slots.clone(),
        }
    }

    /// Opens a menu of `kind`. A chest or furnace menu belongs to the block
    /// at `pos`, whose slots `slots` start from.
    pub fn open(&mut self, kind: Kind, pos: Option<BlockPos>, slots: Vec<Slot>) -> i32 {
        self.last_id = self.last_id % MAX_CONTAINER_ID + 1;
        let slots = if slots.len() == kind.own_slots() {
            slots
        } else {
            vec![Slot::empty(); kind.own_slots()]
        };
        self.table = Some(Open {
            id: self.last_id,
            state_id: 0,
            kind,
            pos,
            shown: slots.clone(),
            slots,
            properties: [0; FURNACE_PROPERTIES],
        });
        self.last_id
    }

    pub fn open_table(&mut self) -> i32 {
        self.open(Kind::Table, None, Vec::new())
    }

    /// The kind and block of the open chest or furnace menu.
    pub fn open_block(&self) -> Option<(Kind, BlockPos)> {
        let open = self.table.as_ref()?;
        Some((open.kind, open.pos?))
    }

    /// The slots of the open menu that belong to the menu itself.
    pub fn open_slots(&self) -> Option<&Vec<Slot>> {
        self.table.as_ref().map(|open| &open.slots)
    }

    pub fn open_slots_mut(&mut self) -> Option<&mut Vec<Slot>> {
        self.table.as_mut().map(|open| &mut open.slots)
    }

    /// Notes that the client has the open menu's slots as they are now.
    pub fn mark_shown(&mut self) {
        if let Some(open) = &mut self.table {
            open.shown = open.slots.clone();
        }
    }

    /// Records what the block holds now and returns what differs from what
    /// the client was last told.
    pub fn sync_block(
        &mut self,
        slots: &[Slot],
        properties: Option<[i16; FURNACE_PROPERTIES]>,
    ) -> MenuChanges {
        let mut changes = MenuChanges::default();
        let Some(open) = &mut self.table else {
            return changes;
        };
        for (index, slot) in slots.iter().enumerate().take(open.shown.len()) {
            if open.shown[index] != *slot {
                open.shown[index] = slot.clone();
                changes.slots.push(index);
            }
        }
        open.slots = open.shown.clone();
        if let Some(properties) = properties {
            for (index, value) in properties.iter().enumerate() {
                if open.properties[index] != *value {
                    open.properties[index] = *value;
                    changes.properties.push((index as i16, *value));
                }
            }
        }
        changes
    }

    /// Applies a click and returns the menu slots that changed. Only pick-up
    /// and shift clicks are handled.
    pub fn click(
        &mut self,
        inventory: &mut InventoryState,
        recipes: &RecipeBook,
        items: &ItemRegistry,
        slot: i16,
        button: i8,
        mode: i32,
    ) -> Vec<usize> {
        let total = self
            .table
            .as_ref()
            .map_or(PLAYER_MENU_SLOTS, |open| open.kind.total_slots());
        let Some(slot) = usize::try_from(slot).ok().filter(|&slot| slot < total) else {
            return Vec::new();
        };
        if button != CLICK_LEFT && button != CLICK_RIGHT {
            return Vec::new();
        }
        let mut menu = self.menu(inventory);
        match mode {
            MODE_PICKUP => menu.pickup(slot, button, recipes, items),
            MODE_QUICK_MOVE => menu.quick_move(slot, recipes, items),
            _ => Vec::new(),
        }
    }

    /// Closes the open menu: the crafting grid and the cursor stack go back
    /// to the inventory. Returns the stacks that did not fit.
    pub fn close(&mut self, inventory: &mut InventoryState, items: &ItemRegistry) -> Vec<Slot> {
        let rest = self.menu(inventory).give_back(items);
        self.table = None;
        rest
    }
}
