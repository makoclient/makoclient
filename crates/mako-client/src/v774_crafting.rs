//! The crafting table screen of the 1.21.11 client and the click packets of
//! both crafting screens (the table and the player inventory). The server owns
//! the crafting grid: clicks on it are not predicted, the server answers with
//! the changed slots.

use mako_protocol::v774::entities::serverbound::ContainerClick;
use mako_world_v774::inventory::{CRAFTING_TABLE_CRAFT_SLOTS, CRAFTING_TABLE_SLOTS, MENU_CRAFTING};
use mako_world_v774::{InventoryState, ItemRegistry, RegistryLookups};

use crate::v774_game::hashed;
use crate::v774_hud::{
    IconResolver, SlotIcon, cell_contains, draw_arrow, draw_carried, draw_cell, draw_panel,
    inventory_origin, inventory_slot_rect, slot_icon, storage_slot_at,
};
use mako_render::Ui;

const TABLE_GRID_X: f32 = 29.0;
const TABLE_GRID_Y: f32 = 16.0;
const TABLE_GRID_WIDTH: usize = 3;
const TABLE_RESULT_X: f32 = 123.0;
const TABLE_RESULT_Y: f32 = 34.0;
const TABLE_ARROW_X: f32 = 95.0;
const TABLE_ARROW_Y: f32 = 36.0;
const CELL: f32 = 18.0;
const FIRST_CLICKABLE_PLAYER_SLOT: i16 = 5;
const MODE_PICKUP: i32 = 0;
const MODE_QUICK_MOVE: i32 = 1;

/// Whether the server has opened a crafting table menu.
pub fn table_open(inventory: &InventoryState) -> bool {
    inventory
        .open_container
        .as_ref()
        .is_some_and(|open| open.kind == MENU_CRAFTING)
}

/// Menu slot 0 is the result, 1 to 9 the grid, 10 to 45 the player's storage.
pub fn table_slot_rect(origin: (f32, f32), slot: usize) -> Option<(f32, f32)> {
    match slot {
        0 => Some((origin.0 + TABLE_RESULT_X, origin.1 + TABLE_RESULT_Y)),
        1..CRAFTING_TABLE_CRAFT_SLOTS => {
            let cell = slot - 1;
            Some((
                origin.0 + TABLE_GRID_X + (cell % TABLE_GRID_WIDTH) as f32 * CELL,
                origin.1 + TABLE_GRID_Y + (cell / TABLE_GRID_WIDTH) as f32 * CELL,
            ))
        }
        CRAFTING_TABLE_CRAFT_SLOTS..CRAFTING_TABLE_SLOTS => inventory_slot_rect(origin, slot - 1),
        _ => None,
    }
}

pub fn table_slot_at(point: (f32, f32), width: f32, height: f32) -> Option<i16> {
    let origin = inventory_origin(width, height);
    (0..CRAFTING_TABLE_CRAFT_SLOTS)
        .find(|&slot| {
            table_slot_rect(origin, slot).is_some_and(|(x, y)| cell_contains(x, y, point))
        })
        .map(|slot| slot as i16)
        .or_else(|| storage_slot_at(point, width, height).map(|menu| menu + 1))
}

pub fn table_icons(
    inventory: &InventoryState,
    lookups: &RegistryLookups,
    items: &ItemRegistry,
    resolve: IconResolver,
) -> [SlotIcon; CRAFTING_TABLE_SLOTS] {
    let mut icons = [SlotIcon::EMPTY; CRAFTING_TABLE_SLOTS];
    if let Some(open) = &inventory.open_container {
        for (icon, slot) in icons
            .iter_mut()
            .zip(&open.slots)
            .take(CRAFTING_TABLE_CRAFT_SLOTS)
        {
            *icon = slot_icon(slot, lookups, items, &mut *resolve);
        }
    }
    for (index, icon) in icons
        .iter_mut()
        .enumerate()
        .skip(CRAFTING_TABLE_CRAFT_SLOTS)
    {
        *icon = slot_icon(
            &inventory.player_slots[index - 1],
            lookups,
            items,
            &mut *resolve,
        );
    }
    icons
}

pub fn draw_table(
    ui: &mut Ui,
    icons: &[SlotIcon; CRAFTING_TABLE_SLOTS],
    cursor: SlotIcon,
    mouse: (f32, f32),
) {
    let (width, height) = ui.size();
    let origin = inventory_origin(width, height);
    draw_panel(ui, origin);
    draw_arrow(ui, origin.0 + TABLE_ARROW_X, origin.1 + TABLE_ARROW_Y);
    let hovered = table_slot_at(mouse, width, height);
    for (slot, icon) in icons.iter().enumerate() {
        let Some((x, y)) = table_slot_rect(origin, slot) else {
            continue;
        };
        draw_cell(ui, x, y, *icon, hovered == Some(slot as i16));
    }
    draw_carried(ui, mouse, cursor);
}

/// The click packet for `slot` of the open menu. Clicks on the player's
/// storage in the inventory screen are applied here at once; everything else
/// waits for the server.
pub fn menu_click(
    inventory: &mut InventoryState,
    items: &ItemRegistry,
    slot: i16,
    button: i8,
    shift: bool,
) -> ContainerClick {
    let (container_id, state_id, table) = match &inventory.open_container {
        Some(open) => (open.id, open.state_id, true),
        None => (0, inventory.player_state_id, false),
    };
    let mut changed_slots = Vec::new();
    if !shift && !table && slot >= FIRST_CLICKABLE_PLAYER_SLOT {
        inventory.click(slot, button, items);
        if let Some(item) = usize::try_from(slot)
            .ok()
            .and_then(|index| inventory.player_slots.get(index))
        {
            changed_slots.push((slot, hashed(item)));
        }
    }
    ContainerClick {
        container_id,
        state_id,
        slot,
        button,
        mode: if shift { MODE_QUICK_MOVE } else { MODE_PICKUP },
        changed_slots,
        cursor: hashed(&inventory.cursor),
    }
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

    fn with_table() -> InventoryState {
        let mut inventory = InventoryState::default();
        inventory.open_screen(&OpenScreen {
            container_id: 7,
            kind: MENU_CRAFTING,
            title: Nbt::String("Crafting".into()),
        });
        if let Some(open) = &mut inventory.open_container {
            open.state_id = 12;
        }
        inventory
    }

    #[test]
    fn the_table_layout_matches_the_vanilla_positions() {
        let origin = inventory_origin(WIDTH, HEIGHT);
        assert_eq!(table_slot_rect(origin, 0), Some((248.0, 71.0)));
        assert_eq!(table_slot_rect(origin, 1), Some((154.0, 53.0)));
        assert_eq!(table_slot_rect(origin, 3), Some((190.0, 53.0)));
        assert_eq!(table_slot_rect(origin, 5), Some((172.0, 71.0)));
        assert_eq!(table_slot_rect(origin, 9), Some((190.0, 89.0)));
        assert_eq!(table_slot_rect(origin, 10), Some((132.0, 121.0)));
        assert_eq!(table_slot_rect(origin, 37), Some((132.0, 179.0)));
        assert_eq!(table_slot_rect(origin, 45), Some((276.0, 179.0)));
        assert_eq!(table_slot_rect(origin, 46), None);
    }

    #[test]
    fn table_hit_testing_inverts_the_layout() {
        let origin = inventory_origin(WIDTH, HEIGHT);
        for slot in 0..CRAFTING_TABLE_SLOTS {
            let Some((x, y)) = table_slot_rect(origin, slot) else {
                panic!("slot {slot} has no rectangle");
            };
            for corner in [(1.0, 1.0), (CELL - 1.0, CELL - 1.0)] {
                assert_eq!(
                    table_slot_at((x + corner.0, y + corner.1), WIDTH, HEIGHT),
                    Some(slot as i16),
                    "slot {slot}"
                );
            }
        }
        assert_eq!(
            table_slot_at((origin.0 + 1.0, origin.1 + 1.0), WIDTH, HEIGHT),
            None
        );
        let (arrow_x, arrow_y) = (
            origin.0 + TABLE_ARROW_X + 4.0,
            origin.1 + TABLE_ARROW_Y + 7.0,
        );
        assert_eq!(table_slot_at((arrow_x, arrow_y), WIDTH, HEIGHT), None);
    }

    #[test]
    fn the_table_icons_use_the_menu_for_the_grid_and_the_inventory_for_storage() {
        let mut inventory = with_table();
        if let Some(open) = &mut inventory.open_container {
            open.slots = vec![Slot::empty(); CRAFTING_TABLE_SLOTS];
            open.slots[0] = stack(5, 4);
            open.slots[3] = stack(6, 1);
        }
        inventory.player_slots[9] = stack(7, 2);
        inventory.player_slots[44] = stack(8, 64);
        let icons = table_icons(
            &inventory,
            &RegistryLookups::empty(),
            &ItemRegistry::empty(),
            &mut |_| None,
        );
        assert_eq!(icons[0].count, 4);
        assert_eq!(icons[3].count, 1);
        assert_eq!(icons[10].count, 2, "main row 0 sits in menu slot 10");
        assert_eq!(icons[45].count, 64, "the last hotbar slot is menu slot 45");
        assert!(icons[1].is_empty() && icons[2].is_empty());
    }

    #[test]
    fn drawing_the_table_adds_cells_arrow_and_carried_stack() {
        let mut icons = [SlotIcon::EMPTY; CRAFTING_TABLE_SLOTS];
        icons[0] = SlotIcon {
            rgb: 0x808080,
            count: 4,
            slot: None,
        };
        let cursor = SlotIcon {
            rgb: 0x909090,
            count: 1,
            slot: None,
        };
        let mut ui = Ui::new();
        ui.begin(1280, 720, 3.0);
        draw_table(&mut ui, &icons, cursor, (0.0, 0.0));
        let quads = ui.vertex_count() / 4;
        let panel = 2;
        let cells = CRAFTING_TABLE_SLOTS * 2;
        let arrow = 4;
        let counted = 1 + 2;
        let carried = 1;
        assert_eq!(quads, panel + cells + arrow + counted + carried);
    }

    #[test]
    fn a_table_click_names_the_container_and_waits_for_the_server() {
        let mut inventory = with_table();
        inventory.player_slots[9] = stack(3, 10);
        let click = menu_click(&mut inventory, &ItemRegistry::empty(), 10, 0, false);
        assert_eq!(click.container_id, 7);
        assert_eq!(click.state_id, 12);
        assert_eq!(click.slot, 10);
        assert_eq!(click.mode, 0);
        assert!(click.changed_slots.is_empty());
        assert_eq!(
            inventory.player_slots[9],
            stack(3, 10),
            "nothing is predicted"
        );
        assert!(inventory.cursor.is_empty());
    }

    #[test]
    fn inventory_clicks_predict_storage_but_not_the_crafting_grid() {
        let mut inventory = InventoryState::default();
        inventory.player_slots[36] = stack(3, 10);
        inventory.player_slots[1] = stack(4, 2);
        inventory.player_state_id = 9;
        let items = ItemRegistry::empty();
        let click = menu_click(&mut inventory, &items, 36, 0, false);
        assert_eq!((click.container_id, click.state_id, click.mode), (0, 9, 0));
        assert_eq!(click.changed_slots.len(), 1);
        assert!(inventory.player_slots[36].is_empty());
        assert_eq!(inventory.cursor, stack(3, 10));

        let grid = menu_click(&mut inventory, &items, 1, 0, false);
        assert!(grid.changed_slots.is_empty());
        assert_eq!(inventory.player_slots[1], stack(4, 2));
        let result = menu_click(&mut inventory, &items, 0, 1, false);
        assert!(result.changed_slots.is_empty());
    }

    #[test]
    fn shift_clicks_are_quick_moves_left_to_the_server() {
        let mut inventory = InventoryState::default();
        inventory.player_slots[36] = stack(3, 10);
        let click = menu_click(&mut inventory, &ItemRegistry::empty(), 36, 0, true);
        assert_eq!(click.mode, 1);
        assert!(click.changed_slots.is_empty());
        assert_eq!(inventory.player_slots[36], stack(3, 10));
    }

    #[test]
    fn the_table_is_open_only_for_the_crafting_menu_type() {
        let mut inventory = InventoryState::default();
        assert!(!table_open(&inventory));
        inventory.open_screen(&OpenScreen {
            container_id: 2,
            kind: 2,
            title: Nbt::String("Chest".into()),
        });
        assert!(!table_open(&inventory));
        assert!(table_open(&with_table()));
    }
}
