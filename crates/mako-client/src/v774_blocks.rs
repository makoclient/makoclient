//! The chest and furnace screens of the 1.21.11 client. The server owns the
//! block's slots and the furnace's burn and cook progress: clicks are not
//! predicted, the server answers with the changed slots and data values.

use mako_world_v774::inventory::{
    CHEST_MENU_SLOTS, FURNACE_MENU_SLOTS, MENU_FURNACE, MENU_GENERIC_9X3,
};
use mako_world_v774::{InventoryState, ItemRegistry, RegistryLookups};

use crate::v774_hud::{
    IconResolver, SlotIcon, cell_contains, draw_arrow, draw_carried, draw_cell, draw_panel,
    inventory_origin, inventory_slot_rect, slot_icon, storage_slot_at,
};
use mako_render::{Ui, Weight, rgb, rgba};

const CELL: f32 = 18.0;
const TITLE_SIZE: f32 = 8.0;
const TITLE_X: f32 = 8.0;
const TITLE_MIDDLE: f32 = 10.0;
const CHEST_X: f32 = 7.0;
const CHEST_Y: f32 = 17.0;
const CHEST_COLUMNS: usize = 9;
const FURNACE_INPUT: (f32, f32) = (55.0, 16.0);
const FURNACE_FUEL: (f32, f32) = (55.0, 52.0);
const FURNACE_OUTPUT: (f32, f32) = (115.0, 34.0);
const FLAME: (f32, f32) = (56.0, 36.0);
const FLAME_SIZE: f32 = 14.0;
const ARROW: (f32, f32) = (79.0, 34.0);
const ARROW_WIDTH: f32 = 16.0;
const STORAGE_SLOTS: usize = 36;
const FIRST_STORAGE_MENU_SLOT: usize = 9;
const DEFAULT_BURN_TOTAL: i16 = 200;
const DEFAULT_COOK_TOTAL: i16 = 200;
const PROPERTY_BURN_LEFT: i16 = 0;
const PROPERTY_BURN_TOTAL: i16 = 1;
const PROPERTY_COOK: i16 = 2;
const PROPERTY_COOK_TOTAL: i16 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockScreen {
    Chest,
    Furnace,
}

impl BlockScreen {
    /// Menu slots before the player's storage.
    pub fn own_slots(self) -> usize {
        match self {
            Self::Chest => CHEST_MENU_SLOTS,
            Self::Furnace => FURNACE_MENU_SLOTS,
        }
    }

    pub fn total_slots(self) -> usize {
        self.own_slots() + STORAGE_SLOTS
    }
}

/// The chest or furnace screen the server has opened, if any.
pub fn block_screen(inventory: &InventoryState) -> Option<BlockScreen> {
    match inventory.open_container.as_ref()?.kind {
        MENU_GENERIC_9X3 => Some(BlockScreen::Chest),
        MENU_FURNACE => Some(BlockScreen::Furnace),
        _ => None,
    }
}

/// The top left corner of one menu slot's cell.
pub fn slot_rect(screen: BlockScreen, origin: (f32, f32), slot: usize) -> Option<(f32, f32)> {
    let own = screen.own_slots();
    if slot >= own {
        let storage = slot - own + FIRST_STORAGE_MENU_SLOT;
        return inventory_slot_rect(origin, storage).filter(|_| slot < screen.total_slots());
    }
    let (x, y) = match screen {
        BlockScreen::Chest => (
            CHEST_X + (slot % CHEST_COLUMNS) as f32 * CELL,
            CHEST_Y + (slot / CHEST_COLUMNS) as f32 * CELL,
        ),
        BlockScreen::Furnace => match slot {
            0 => FURNACE_INPUT,
            1 => FURNACE_FUEL,
            _ => FURNACE_OUTPUT,
        },
    };
    Some((origin.0 + x, origin.1 + y))
}

pub fn slot_at(screen: BlockScreen, point: (f32, f32), width: f32, height: f32) -> Option<i16> {
    let origin = inventory_origin(width, height);
    (0..screen.own_slots())
        .find(|&slot| {
            slot_rect(screen, origin, slot).is_some_and(|(x, y)| cell_contains(x, y, point))
        })
        .map(|slot| slot as i16)
        .or_else(|| {
            storage_slot_at(point, width, height)
                .map(|menu| menu - FIRST_STORAGE_MENU_SLOT as i16 + screen.own_slots() as i16)
        })
}

pub fn icons(
    screen: BlockScreen,
    inventory: &InventoryState,
    lookups: &RegistryLookups,
    items: &ItemRegistry,
    resolve: IconResolver,
) -> Vec<SlotIcon> {
    let own = screen.own_slots();
    let mut icons = vec![SlotIcon::EMPTY; screen.total_slots()];
    if let Some(open) = &inventory.open_container {
        for (icon, slot) in icons.iter_mut().zip(&open.slots).take(own) {
            *icon = slot_icon(slot, lookups, items, &mut *resolve);
        }
    }
    for (index, icon) in icons.iter_mut().enumerate().skip(own) {
        let storage = index - own + FIRST_STORAGE_MENU_SLOT;
        *icon = slot_icon(
            &inventory.player_slots[storage],
            lookups,
            items,
            &mut *resolve,
        );
    }
    icons
}

/// How much of the flame is left and how far the arrow has filled, both 0 to 1.
pub fn furnace_progress(inventory: &InventoryState) -> (f32, f32) {
    let Some(open) = &inventory.open_container else {
        return (0.0, 0.0);
    };
    let value = |property: i16, default: i16| {
        open.properties
            .get(&property)
            .copied()
            .unwrap_or(default)
            .max(0)
    };
    let burn_total = value(PROPERTY_BURN_TOTAL, DEFAULT_BURN_TOTAL).max(1);
    let cook_total = value(PROPERTY_COOK_TOTAL, DEFAULT_COOK_TOTAL).max(1);
    (
        (f32::from(value(PROPERTY_BURN_LEFT, 0)) / f32::from(burn_total)).clamp(0.0, 1.0),
        (f32::from(value(PROPERTY_COOK, 0)) / f32::from(cook_total)).clamp(0.0, 1.0),
    )
}

/// The flame: a dim outline with the lit part rising from the bottom.
fn draw_flame(ui: &mut Ui, x: f32, y: f32, fraction: f32) {
    ui.rect(
        x + 2.0,
        y + 1.0,
        FLAME_SIZE - 4.0,
        FLAME_SIZE - 1.0,
        rgba(0x3a3a3a, 0.9),
        0.0,
    );
    if fraction <= 0.0 {
        return;
    }
    let lit = (FLAME_SIZE * fraction).ceil().clamp(1.0, FLAME_SIZE);
    let top = y + FLAME_SIZE - lit;
    ui.rect(
        x + 2.0,
        top,
        FLAME_SIZE - 4.0,
        lit,
        rgba(0xff8a1e, 0.95),
        0.0,
    );
    if lit > 4.0 {
        ui.rect(
            x + 4.0,
            top + 3.0,
            FLAME_SIZE - 8.0,
            lit - 3.0,
            rgba(0xffd23f, 0.95),
            0.0,
        );
    }
}

/// The part of the crafting arrow's shape left of `limit` pixels.
fn draw_arrow_fill(ui: &mut Ui, x: f32, y: f32, fraction: f32) {
    let limit = (ARROW_WIDTH * fraction).clamp(0.0, ARROW_WIDTH);
    for (left, top, width, height) in [
        (0.0, 5.0, 10.0, 5.0),
        (10.0, 1.0, 2.0, 13.0),
        (12.0, 3.0, 2.0, 9.0),
        (14.0, 5.0, 2.0, 5.0),
    ] {
        let visible = (limit - left).clamp(0.0, width);
        if visible > 0.0 {
            ui.rect(
                x + left,
                y + top,
                visible,
                height,
                rgba(0xffffff, 0.95),
                0.0,
            );
        }
    }
}

pub fn draw(
    ui: &mut Ui,
    screen: BlockScreen,
    icons: &[SlotIcon],
    cursor: SlotIcon,
    mouse: (f32, f32),
    furnace: (f32, f32),
) {
    let (width, height) = ui.size();
    let origin = inventory_origin(width, height);
    draw_panel(ui, origin);
    let title = match screen {
        BlockScreen::Chest => "Chest",
        BlockScreen::Furnace => "Furnace",
    };
    let middle = ui.cap_middle(0.0, TITLE_SIZE, Weight::Regular);
    ui.text(
        origin.0 + TITLE_X,
        origin.1 + TITLE_MIDDLE - middle,
        title,
        TITLE_SIZE,
        Weight::Regular,
        rgb(0x404040),
    );
    if screen == BlockScreen::Furnace {
        draw_flame(ui, origin.0 + FLAME.0, origin.1 + FLAME.1, furnace.0);
        draw_arrow(ui, origin.0 + ARROW.0, origin.1 + ARROW.1);
        draw_arrow_fill(ui, origin.0 + ARROW.0, origin.1 + ARROW.1, furnace.1);
    }
    let hovered = slot_at(screen, mouse, width, height);
    for (slot, icon) in icons.iter().enumerate() {
        let Some((x, y)) = slot_rect(screen, origin, slot) else {
            continue;
        };
        draw_cell(ui, x, y, *icon, hovered == Some(slot as i16));
    }
    draw_carried(ui, mouse, cursor);
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::entities::clientbound::OpenScreen;
    use mako_protocol::v774::nbt::Nbt;
    use mako_protocol::v774::slot::Slot;

    use super::*;

    const WIDTH: f32 = 427.0;
    const HEIGHT: f32 = 240.0;

    fn stack(item_id: i32, count: i32) -> Slot {
        Slot {
            count,
            item_id,
            ..Slot::empty()
        }
    }

    fn opened(kind: i32) -> InventoryState {
        let mut inventory = InventoryState::default();
        inventory.open_screen(&OpenScreen {
            container_id: 3,
            kind,
            title: Nbt::String("Block".into()),
        });
        inventory
    }

    #[test]
    fn only_chests_and_furnaces_have_block_screens() {
        assert_eq!(block_screen(&InventoryState::default()), None);
        assert_eq!(block_screen(&opened(12)), None, "crafting table");
        assert_eq!(
            block_screen(&opened(MENU_GENERIC_9X3)),
            Some(BlockScreen::Chest)
        );
        assert_eq!(
            block_screen(&opened(MENU_FURNACE)),
            Some(BlockScreen::Furnace)
        );
    }

    #[test]
    fn hit_testing_inverts_the_layout_of_both_screens() {
        let origin = inventory_origin(WIDTH, HEIGHT);
        for screen in [BlockScreen::Chest, BlockScreen::Furnace] {
            for slot in 0..screen.total_slots() {
                let Some((x, y)) = slot_rect(screen, origin, slot) else {
                    panic!("slot {slot} of {screen:?} has no rectangle");
                };
                for corner in [(1.0, 1.0), (CELL - 1.0, CELL - 1.0)] {
                    assert_eq!(
                        slot_at(screen, (x + corner.0, y + corner.1), WIDTH, HEIGHT),
                        Some(slot as i16),
                        "{screen:?} slot {slot}"
                    );
                }
            }
            assert_eq!(slot_rect(screen, origin, screen.total_slots()), None);
        }
    }

    #[test]
    fn the_chest_has_three_rows_and_the_furnace_three_slots() {
        let origin = inventory_origin(WIDTH, HEIGHT);
        assert_eq!(
            slot_rect(BlockScreen::Chest, origin, 0),
            Some((origin.0 + 7.0, origin.1 + 17.0))
        );
        assert_eq!(
            slot_rect(BlockScreen::Chest, origin, 26),
            Some((origin.0 + 7.0 + 8.0 * 18.0, origin.1 + 17.0 + 2.0 * 18.0))
        );
        assert_eq!(
            slot_rect(BlockScreen::Chest, origin, 27),
            inventory_slot_rect(origin, 9)
        );
        assert_eq!(
            slot_rect(BlockScreen::Chest, origin, 62),
            inventory_slot_rect(origin, 44)
        );
        assert_eq!(
            slot_rect(BlockScreen::Furnace, origin, 3),
            inventory_slot_rect(origin, 9)
        );
        let input = slot_rect(BlockScreen::Furnace, origin, 0).unwrap();
        let fuel = slot_rect(BlockScreen::Furnace, origin, 1).unwrap();
        let output = slot_rect(BlockScreen::Furnace, origin, 2).unwrap();
        assert!(input.1 < fuel.1 && input.0 == fuel.0);
        assert!(output.0 > input.0);
    }

    #[test]
    fn icons_use_the_menu_for_its_slots_and_the_inventory_for_storage() {
        let mut inventory = opened(MENU_GENERIC_9X3);
        if let Some(open) = &mut inventory.open_container {
            open.slots = vec![Slot::empty(); 63];
            open.slots[0] = stack(5, 4);
            open.slots[26] = stack(6, 2);
        }
        inventory.player_slots[9] = stack(7, 3);
        inventory.player_slots[44] = stack(8, 64);
        let icons = icons(
            BlockScreen::Chest,
            &inventory,
            &RegistryLookups::empty(),
            &ItemRegistry::empty(),
            &mut |_| None,
        );
        assert_eq!(icons.len(), 63);
        assert_eq!(icons[0].count, 4);
        assert_eq!(icons[26].count, 2);
        assert_eq!(icons[27].count, 3, "main row 0 follows the chest");
        assert_eq!(icons[62].count, 64, "the last hotbar slot is last");
    }

    #[test]
    fn the_furnace_progress_comes_from_the_data_values() {
        let mut inventory = opened(MENU_FURNACE);
        assert_eq!(furnace_progress(&inventory), (0.0, 0.0));
        if let Some(open) = &mut inventory.open_container {
            open.properties.insert(PROPERTY_BURN_LEFT, 50);
            open.properties.insert(PROPERTY_BURN_TOTAL, 200);
            open.properties.insert(PROPERTY_COOK, 100);
            open.properties.insert(PROPERTY_COOK_TOTAL, 200);
        }
        assert_eq!(furnace_progress(&inventory), (0.25, 0.5));
        if let Some(open) = &mut inventory.open_container {
            open.properties.insert(PROPERTY_BURN_LEFT, 900);
        }
        assert_eq!(furnace_progress(&inventory).0, 1.0, "clamped");
    }

    #[test]
    fn drawing_a_furnace_adds_the_flame_and_arrow_pieces() {
        let icons = vec![SlotIcon::EMPTY; BlockScreen::Furnace.total_slots()];
        let mut chest_ui = Ui::new();
        chest_ui.begin(1280, 720, 3.0);
        draw(
            &mut chest_ui,
            BlockScreen::Chest,
            &vec![SlotIcon::EMPTY; BlockScreen::Chest.total_slots()],
            SlotIcon::EMPTY,
            (0.0, 0.0),
            (0.0, 0.0),
        );
        let mut idle = Ui::new();
        idle.begin(1280, 720, 3.0);
        draw(
            &mut idle,
            BlockScreen::Furnace,
            &icons,
            SlotIcon::EMPTY,
            (0.0, 0.0),
            (0.0, 0.0),
        );
        let mut burning = Ui::new();
        burning.begin(1280, 720, 3.0);
        draw(
            &mut burning,
            BlockScreen::Furnace,
            &icons,
            SlotIcon::EMPTY,
            (0.0, 0.0),
            (1.0, 1.0),
        );
        assert!(burning.vertex_count() > idle.vertex_count());
        let chest_quads = chest_ui.vertex_count() / 4;
        assert_eq!(
            chest_quads,
            2 + BlockScreen::Chest.total_slots() * 2 + "Chest".len(),
            "panel, cells and one quad per letter of the title"
        );
    }
}
