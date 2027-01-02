//! Clicks in the window of a container, and what a furnace window shows while it works.

use mako_protocol::v774::containers::clientbound::DeclareRecipes;
use mako_protocol::v774::containers::{PropertySet, SlotDisplay, StonecutterRecipe};
use mako_protocol::v774::entities::clientbound::{CloseContainer, OpenScreen};
use mako_protocol::v774::entities::serverbound::ContainerClick;
use mako_protocol::v774::hud::clientbound::LevelEvent;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::serverbound::{ContainerButtonClick, PlaceRecipe};
use mako_protocol::v774::recipe_book::clientbound::PlaceGhostRecipe;
use mako_protocol::v774::slot::clientbound::ContainerSetData;
use mako_protocol::v774::slot::{HolderSet, Slot};
use mako_world_v774::inventory::{same_kind, stack_limit};
use mako_world_v774::menu_click::{
    Layout, MODE_CLONE, MODE_PICKUP, MODE_QUICK_CRAFT, MODE_QUICK_MOVE, MODE_SWAP, MODE_THROW,
    MenuCopy,
};
use mako_world_v774::{MenuKind, RegistryLookups};

use super::held::{BINDING_CURSE, OFFHAND_MENU_SLOT};
use super::{
    CHEST_STORAGE_END, CHEST_STORAGE_FIRST, EYE_HEIGHT, HOTBAR_MENU_FIRST, Output, PlayerMode,
    Session, SessionError,
};
use crate::v774::chests::{BlockKey, Storage};
use crate::v774::furnace::{Cooker, STOVE_SLOTS};
use crate::v774::mob_sounds::SOUND_CATEGORY_BLOCKS;
use crate::v774::mobs::named_sound_payload;
use crate::v774::recipes::Cut;
use crate::v774::stations::{Station, Taken};

const STOVE_INPUT: usize = 0;
/// How far a window's block may be from the eye: the real server closes it between 8.47 and 8.52
/// blocks (`1.21.11-own-windows/20_table_reach`, `21_chest_reach`).
const WINDOW_REACH: f64 = 8.5;

const DRAG_START: i8 = 0;
const DRAG_ADD: i8 = 1;
const DRAG_END: i8 = 2;
const DRAG_RIGHT: i8 = 1;
const DRAG_MIDDLE: i8 = 2;
const INPUT_SETS: [&str; 3] = [
    "minecraft:furnace_input",
    "minecraft:blast_furnace_input",
    "minecraft:smoker_input",
];
const SMITHING_SETS: [&str; 3] = [
    "minecraft:smithing_template",
    "minecraft:smithing_base",
    "minecraft:smithing_addition",
];

pub(super) fn still_dragging(click: &ContainerClick) -> bool {
    click.mode == MODE_QUICK_CRAFT && click.button & 3 != DRAG_END
}

impl Session {
    pub(super) fn rows_of(&self, storage: Storage) -> usize {
        MenuKind::from_id(self.window_kind)
            .map_or(0, |kind| kind.container_slots() / storage.keys().count())
    }

    fn stove_window(&self) -> bool {
        matches!(
            MenuKind::from_id(self.window_kind),
            Some(MenuKind::Furnace | MenuKind::BlastFurnace | MenuKind::Smoker)
        )
    }

    pub(super) fn send_cooking_inputs(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let cooked = Cooker::ALL.map(|cooker| self.config.recipes.cooking_inputs(cooker));
        let sets = INPUT_SETS.into_iter().zip(cooked);
        let smithed = self.config.recipes.smithing_inputs();
        let property_sets: Vec<PropertySet> = sets
            .chain(SMITHING_SETS.into_iter().zip(smithed))
            .map(|(name, items)| PropertySet {
                name: name.into(),
                items,
            })
            .collect();
        let cuts = self.config.recipes.cuts();
        // A shift click puts these into the input.
        let mut inputs: Vec<i32> = cuts.iter().flat_map(Cut::inputs).copied().collect();
        inputs.sort_unstable();
        inputs.dedup();
        self.inventory.stonecutter_inputs = inputs;
        if cuts.is_empty() && property_sets.iter().all(|set| set.items.is_empty()) {
            return Ok(());
        }
        let stonecutter = cuts.iter().map(|cut| StonecutterRecipe {
            input: HolderSet::Ids(cut.inputs().to_vec()),
            result: SlotDisplay::ItemStack(cut.result.clone()),
        });
        out.send(&DeclareRecipes {
            property_sets,
            stonecutter: stonecutter.collect(),
        })
    }

    pub(super) fn prepare_window(&mut self, storage: Storage) {
        self.drag = None;
        if !self.stove_window() {
            return;
        }
        for (inputs, cooker) in self.inventory.cooking_inputs.iter_mut().zip(Cooker::ALL) {
            *inputs = self.config.recipes.cooking_inputs(cooker);
        }
        self.chests().wake_stove(storage.first);
    }

    pub(super) fn place_in_stove(
        &mut self,
        place: &PlaceRecipe,
        storage: Storage,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let cooker = match MenuKind::from_id(self.window_kind) {
            Some(MenuKind::Furnace) => Cooker::Furnace,
            Some(MenuKind::BlastFurnace) => Cooker::BlastFurnace,
            Some(MenuKind::Smoker) => Cooker::Smoker,
            _ => return Ok(()),
        };
        let recipes = self.config.recipes.clone();
        let Some((accepted, display)) = recipes.cooking_placement(cooker, place.recipe) else {
            return Ok(());
        };
        let fits =
            |stack: &Slot| !stack.is_empty() && accepted.binary_search(&stack.item_id).is_ok();
        let mut rows = self.chests().slots(storage.first);
        let input = std::mem::replace(&mut rows[STOVE_INPUT], Slot::empty());
        let before = if fits(&input) { input.count } else { 0 };
        // The recipe takes from the rows only, so nothing of it may get into the off hand.
        let aside = std::mem::take(&mut self.inventory.player_slots[OFFHAND_MENU_SLOT]);
        let (_, rest) = self.inventory.insert_stack(input, &self.config.items);
        self.inventory.player_slots[OFFHAND_MENU_SLOT] = aside;
        let returned = rest.is_empty();
        rows[STOVE_INPUT] = rest;
        let mut placed = !returned;
        if returned {
            let order = (HOTBAR_MENU_FIRST..CHEST_STORAGE_END)
                .chain(CHEST_STORAGE_FIRST..HOTBAR_MENU_FIRST);
            let slots = &mut self.inventory.player_slots;
            if let Some(kind) = order
                .clone()
                .find(|&slot| fits(&slots[slot]))
                .map(|slot| slots[slot].clone())
            {
                let wanted = if place.make_all { i32::MAX } else { before + 1 };
                let mut owed = wanted.min(stack_limit(&self.config.items, &kind));
                let mut count = 0;
                for slot in order {
                    let held = &mut slots[slot];
                    if held.is_empty() || !same_kind(held, &kind) {
                        continue;
                    }
                    let taken = held.count.min(owed);
                    held.count -= taken;
                    owed -= taken;
                    count += taken;
                    if held.count <= 0 {
                        *held = Slot::empty();
                    }
                }
                rows[STOVE_INPUT] = Slot { count, ..kind };
                placed = true;
            }
        }
        {
            let mut chests = self.chests();
            chests.set(storage.first, &rows);
            chests.wake_stove(storage.first);
        }
        self.send_chest(storage, out)?;
        if !placed {
            out.send(&PlaceGhostRecipe {
                container_id: place.container_id,
                display: display.clone(),
            })?;
        }
        Ok(())
    }

    /// Plays a click out on the open menu by the rules the client predicts it with, and throws what
    /// leaves the window. Returns the slots before the click.
    pub(super) fn play_click(
        &mut self,
        click: &ContainerClick,
        out: &mut Output,
    ) -> Option<Vec<Slot>> {
        let layout = Layout::of(&self.inventory)?;
        self.inventory.binding_curse = Some(BINDING_CURSE);
        let items = self.config.items.clone();
        let lookups = RegistryLookups::default();
        let mut menu = MenuCopy::of(&self.inventory, layout, &items, &lookups);
        let before = menu.slots.clone();
        if click.mode == MODE_QUICK_CRAFT {
            let phase = click.button & 3;
            let button = (click.button >> 2) & 3;
            match phase {
                DRAG_START => self.drag = Some((button, Vec::new())),
                DRAG_ADD => {
                    if let Ok(slot) = usize::try_from(click.slot)
                        && let Some((started, slots)) = &mut self.drag
                        && *started == button
                        && slot < before.len()
                        && !slots.contains(&slot)
                        && layout.can_drag_to(&self.inventory, &items, &lookups, slot, slots.len())
                    {
                        slots.push(slot);
                    }
                }
                DRAG_END => {
                    if let Some((started, slots)) = self.drag.take()
                        && started == button
                    {
                        if button != DRAG_MIDDLE {
                            menu.finish_drag(&slots, button == DRAG_RIGHT);
                        } else if self.mode == PlayerMode::Creative {
                            menu.finish_creative_drag(&slots);
                        }
                    }
                }
                _ => self.drag = None,
            }
        } else {
            self.drag = None;
            if click.mode == MODE_CLONE && self.mode == PlayerMode::Creative {
                menu.clone_stack(click.slot);
            } else {
                menu.click(click.slot, click.button, click.mode);
            }
        }
        menu.commit(&mut self.inventory, &before);
        self.throw_all(menu.thrown, out);
        Some(before)
    }

    /// A click in the player's own menu or at a work station. Returns the menu slots that changed.
    pub(super) fn play_crafting_click(
        &mut self,
        click: &ContainerClick,
        out: &mut Output,
    ) -> Vec<usize> {
        let takes = matches!(
            click.mode,
            MODE_PICKUP | MODE_QUICK_MOVE | MODE_SWAP | MODE_THROW
        );
        if takes
            && let Ok(slot) = usize::try_from(click.slot)
            && self.crafting.result() == Some(slot)
        {
            self.drag = None;
            let changed = self.crafting.take_result(
                &mut self.inventory,
                &self.config,
                &mut self.rng,
                click.button,
                click.mode,
            );
            let thrown = self.crafting.take_thrown();
            self.throw_all(thrown, out);
            return changed;
        }
        let before = self.crafting.contents(&self.inventory);
        self.crafting.lend(&mut self.inventory);
        self.play_click(click, out);
        self.crafting
            .settle(&mut self.inventory, &self.config, &before)
    }

    pub(super) fn press_button(
        &mut self,
        click: &ContainerButtonClick,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if self.chest.is_some() || click.container_id != self.crafting.container_id() {
            return Ok(());
        }
        let numbers = self.crafting.numbers().to_vec();
        let changed = self.crafting.press(&self.config, i32::from(click.button));
        if !changed.is_empty() {
            self.send_menu_changes(changed, out)?;
        }
        self.send_numbers(&numbers, out)
    }

    /// Tells the numbers of a station's window that are not as in `told`.
    pub(super) fn send_numbers(&self, told: &[i16], out: &mut Output) -> Result<(), SessionError> {
        for (index, &value) in self.crafting.numbers().iter().enumerate() {
            if told.get(index) != Some(&value) {
                out.send(&ContainerSetData {
                    container_id: self.crafting.container_id(),
                    property: index as i16,
                    value,
                })?;
            }
        }
        Ok(())
    }

    /// Lets everybody near hear and see that the player took a station's result.
    pub(super) fn show_taken(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let Taken { sound, event, .. } = self.crafting.take_taken();
        let Some((x, y, z)) = self.crafting.table() else {
            return Ok(());
        };
        if let Some(sound) = sound {
            let middle = [x, y, z].map(|low| f64::from(low) + 0.5);
            out.broadcast.extend(named_sound_payload(
                sound,
                SOUND_CATEGORY_BLOCKS,
                middle,
                1.0,
                1.0,
                self.rng.seed(),
            ));
        }
        if let Some(event) = event {
            out.send_all(&LevelEvent {
                event,
                location: BlockPos { x, y, z },
                data: 0,
                global: false,
            })?;
        }
        Ok(())
    }

    pub(super) fn apply_window_click(
        &mut self,
        click: &ContainerClick,
        storage: Storage,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let Some(before) = self.play_click(click, out) else {
            return Ok(());
        };
        let stove = self.stove_window();
        let taken = stove
            && self
                .inventory
                .menu_slot(STOVE_SLOTS - 1)
                .map_or(0, |s| s.count)
                < before.get(STOVE_SLOTS - 1).map_or(0, |s| s.count);
        let rows = self.rows_of(storage);
        if let Some(open) = &self.inventory.open_container
            && rows > 0
        {
            let mut chests = self.chests();
            for (key, kept) in storage.keys().zip(open.slots.chunks(rows)) {
                chests.set(key, kept);
            }
            // A furnace with nothing to do is forgotten, so what is put in has to start it.
            if stove {
                chests.wake_stove(storage.first);
            }
        }
        if taken {
            let experience = self.chests().take_experience(storage.first);
            let extra = self.rng.unit() < f64::from(experience.fract());
            let points = experience.floor() as i32 + i32::from(extra);
            if points > 0 {
                self.add_experience(points, out)?;
            }
        }
        Ok(())
    }

    /// Opens the window of a station, or of a crafting table without one.
    pub(super) fn open_table(
        &mut self,
        pos: BlockPos,
        station: Option<Box<dyn Station>>,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        self.make_way(out)?;
        let (kind, title) = station
            .as_ref()
            .map_or((MenuKind::Crafting, "container.crafting"), |station| {
                (station.kind(), station.title())
            });
        let container_id = self.crafting.open_table((pos.x, pos.y, pos.z), station);
        out.send(&OpenScreen {
            container_id,
            kind: kind.id(),
            title: Nbt::Compound(vec![("translate".into(), Nbt::String(title.into()))]),
        })?;
        self.send_menu(out)
    }

    /// Closes whatever is open: the cursor stack and what lies at a station or in the crafting grid
    /// go back to the inventory, and what does not fit is thrown.
    pub fn put_away(&mut self, out: &mut Output) {
        self.close_chest(out);
        // The slots of a drag belong to the window it began in.
        self.drag = None;
        let rest = self.crafting.close(&mut self.inventory, &self.config.items);
        self.throw_all(rest, out);
    }

    /// [`Self::shut_window`] before another window opens, which does not show the off hand.
    pub(super) fn make_way(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let before = self.inventory.offhand_item().count;
        self.shut_window(out)?;
        if self.inventory.offhand_item().count == before {
            return Ok(());
        }
        self.send_slot_updates(&[OFFHAND_MENU_SLOT], out)
    }

    /// Closes the window of a block the player went away from.
    pub(super) fn close_far_window(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let reached = match (self.chest, self.crafting.table()) {
            (Some((_, storage)), _) => storage.keys().any(|key| self.reaches_window(key)),
            (None, Some(key)) => self.reaches_window(key),
            (None, None) => true,
        };
        if reached {
            return Ok(());
        }
        self.shut_window(out)?;
        self.send_inventory(out)
    }

    /// Shuts the window of a block for the player, who did not close it. The own menu is not told.
    pub(super) fn shut_window(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let table = self.crafting.table().map(|_| self.crafting.container_id());
        if let Some(container_id) = self.chest.map(|(id, _)| id).or(table) {
            out.send(&CloseContainer { container_id })?;
        }
        self.put_away(out);
        Ok(())
    }

    pub(super) fn reaches_window(&self, (x, y, z): BlockKey) -> bool {
        let [px, py, pz] = self.position;
        let off = |low: i32, eye: f64| {
            let low = f64::from(low);
            (low - eye).max(eye - low - 1.0).max(0.0)
        };
        let (dx, dy, dz) = (off(x, px), off(y, py + EYE_HEIGHT), off(z, pz));
        dx * dx + dy * dy + dz * dz < WINDOW_REACH * WINDOW_REACH
    }

    pub(crate) fn sync_stove(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let Some((id, storage)) = self.chest else {
            return Ok(());
        };
        if !self.stove_window() {
            return Ok(());
        }
        let stored = self.stored(storage);
        let changed = self
            .inventory
            .open_container
            .as_ref()
            .is_some_and(|open| open.slots.get(..STOVE_SLOTS) != Some(stored.as_slice()));
        if changed {
            self.send_chest(storage, out)?;
        }
        let progress = self.chests().stove(storage.first).progress();
        for (property, value) in (0i16..).zip(progress) {
            let value = value.clamp(0, i32::from(i16::MAX)) as i16;
            let Some(open) = &mut self.inventory.open_container else {
                break;
            };
            if open.properties.insert(property, value) != Some(value) {
                out.send(&ContainerSetData {
                    container_id: id,
                    property,
                    value,
                })?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mako_protocol::packet::Packet;

    use mako_world_v774::inventory::{CLICK_LEFT, OpenContainer, PLAYER_MENU_SLOTS};
    use mako_world_v774::{BlockRegistry, Dimension, ItemRegistry};

    use super::super::ServerConfig;
    use super::*;
    use crate::v774::recipes::RecipeBook;
    use crate::v774::world::{FlatBlocks, ServerWorld};

    #[test]
    fn a_shift_click_puts_ore_and_coal_into_their_furnace_slots() {
        let items = ItemRegistry::from_items_report(
            br#"{"minecraft:air": {}, "minecraft:coal": {}, "minecraft:iron_ingot": {},
                "minecraft:raw_iron": {}}"#,
        )
        .unwrap();
        let recipe = r#"{"type":"minecraft:smelting","ingredient":"minecraft:raw_iron","result":{"id":"minecraft:iron_ingot"}}"#;
        let recipes = RecipeBook::load(&items, &[recipe.as_bytes().to_vec()], &mut |_| None);
        let stack = |name: &str| Slot {
            count: 3,
            item_id: i32::from(items.index(name).unwrap()),
            added: Vec::new(),
            removed: Vec::new(),
        };
        const BLOCKS: &[u8] = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:furnace": {"states": [{"id": 5, "default": true}]}
        }"#;
        let mut session = Session::new(ServerConfig {
            blocks: Arc::new(BlockRegistry::from_blocks_report(BLOCKS).unwrap()),
            items: Arc::new(items.clone()),
            recipes: Arc::new(recipes),
            ..Default::default()
        });
        let mut world = ServerWorld::flat(Dimension::OVERWORLD, FlatBlocks::default());
        world.set_block(1, -60, 1, 5);
        session.inventory.player_slots = vec![Slot::empty(); PLAYER_MENU_SLOTS];
        session.inventory.player_slots[9] = stack("minecraft:raw_iron");
        session.inventory.player_slots[10] = stack("minecraft:coal");
        let pos = mako_protocol::v774::play::BlockPos { x: 1, y: -60, z: 1 };
        let mut out = Output::default();
        session.use_storage(pos, 5, &mut world, &mut out).unwrap();
        assert!(matches!(
            session.inventory.open_container,
            Some(OpenContainer { kind: 14, .. })
        ));
        let key = (1, -60, 1);
        let lit = session.chests().tick_stove(
            key,
            Cooker::Furnace,
            &session.config.recipes,
            &session.config.items,
        );
        assert!(!lit);
        assert!(session.chests().stove_keys().is_empty());
        for slot in [3, 4] {
            let open = session.inventory.open_container.as_ref().unwrap();
            let click = ContainerClick {
                container_id: open.id,
                state_id: open.state_id,
                slot,
                button: CLICK_LEFT,
                mode: 1,
                changed_slots: Vec::new(),
                cursor: None,
            };
            session.click_container(&click, &mut out).unwrap();
        }
        let kept = session.chests().slots(key);
        assert_eq!(kept[0], stack("minecraft:raw_iron"));
        assert_eq!(kept[1], stack("minecraft:coal"));
        assert_eq!(session.chests().stove_keys(), [key]);
        let lit = session.chests().tick_stove(
            key,
            Cooker::Furnace,
            &session.config.recipes,
            &session.config.items,
        );
        assert!(lit);
    }

    #[test]
    fn a_recipe_book_click_fills_the_furnace_input() {
        let items = ItemRegistry::from_items_report(
            br#"{"minecraft:air": {}, "minecraft:iron_ingot": {}, "minecraft:raw_iron": {},
                "minecraft:stone": {}}"#,
        )
        .unwrap();
        let recipe = r#"{"type":"minecraft:smelting","ingredient":"minecraft:raw_iron","result":{"id":"minecraft:iron_ingot"}}"#;
        let recipes = RecipeBook::load(&items, &[recipe.as_bytes().to_vec()], &mut |_| None);
        let stack = |name: &str, count: i32| Slot {
            count,
            item_id: i32::from(items.index(name).unwrap()),
            added: Vec::new(),
            removed: Vec::new(),
        };
        const BLOCKS: &[u8] = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:furnace": {"states": [{"id": 5, "default": true}]}
        }"#;
        let mut session = Session::new(ServerConfig {
            blocks: Arc::new(BlockRegistry::from_blocks_report(BLOCKS).unwrap()),
            items: Arc::new(items.clone()),
            recipes: Arc::new(recipes),
            ..Default::default()
        });
        let mut world = ServerWorld::flat(Dimension::OVERWORLD, FlatBlocks::default());
        world.set_block(1, -60, 1, 5);
        session.inventory.player_slots = vec![Slot::empty(); PLAYER_MENU_SLOTS];
        session.inventory.player_slots[9] = stack("minecraft:raw_iron", 5);
        let key = (1, -60, 1);
        session.chests().set(key, &[stack("minecraft:stone", 2)]);
        let pos = mako_protocol::v774::play::BlockPos { x: 1, y: -60, z: 1 };
        let mut out = Output::default();
        session.use_storage(pos, 5, &mut world, &mut out).unwrap();
        let storage = session.chest.unwrap().1;
        let click = |session: &mut Session, make_all: bool| {
            let mut out = Output::default();
            let place = PlaceRecipe {
                container_id: session.chest.unwrap().0,
                recipe: 0,
                make_all,
            };
            session.place_in_stove(&place, storage, &mut out).unwrap();
            let ghost = out
                .own
                .iter()
                .any(|p| mako_protocol::packet::packet_id(p).unwrap() == PlaceGhostRecipe::ID);
            (session.chests().slots(key)[0].clone(), ghost)
        };
        assert_eq!(
            click(&mut session, false),
            (stack("minecraft:raw_iron", 1), false)
        );
        assert_eq!(
            session.inventory.player_slots[9],
            stack("minecraft:raw_iron", 4)
        );
        assert_eq!(
            session.inventory.player_slots[HOTBAR_MENU_FIRST],
            stack("minecraft:stone", 2)
        );
        assert_eq!(
            click(&mut session, false),
            (stack("minecraft:raw_iron", 2), false)
        );
        assert_eq!(
            click(&mut session, true),
            (stack("minecraft:raw_iron", 5), false)
        );
        session.inventory.player_slots[OFFHAND_MENU_SLOT] = stack("minecraft:raw_iron", 7);
        assert_eq!(
            click(&mut session, true),
            (stack("minecraft:raw_iron", 5), false)
        );
        session.chests().set(key, &[stack("minecraft:stone", 1)]);
        session.inventory.player_slots = vec![Slot::empty(); PLAYER_MENU_SLOTS];
        assert_eq!(click(&mut session, false), (Slot::empty(), true));
    }
}
