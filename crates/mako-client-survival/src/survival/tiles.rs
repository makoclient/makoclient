use std::collections::BTreeMap;

use mako_integrated_server::{
    SavedCommand, SavedContainer, SavedFurnace, SavedSign, SavedSlot, SavedTiles,
};
use mako_inventory::items::{container_item, max_stack};
use mako_world::{BlockState, ItemStack, SectionPos, StoredCommand, TileData, World};

use super::persist::{restored_stack, saved_stack};

pub const CHEST_SLOTS: usize = 27;
pub const COOK_TIME: i16 = 200;
pub const FURNACE: u16 = 61;
pub const LIT_FURNACE: u16 = 62;
const MAX_FUEL_TIME: i64 = 20_000;
const SIGN_LINES: usize = 4;
const MAX_SIGN_CHARS: usize = 384;
const MAX_COMMAND_CHARS: usize = 32_767;
/// Commands beyond this are left out of the tile file; quotes and backslashes take twice the room
/// there.
const MAX_COMMAND_BYTES: usize = 4 * 1024 * 1024;

pub fn fuel_time(stack: &ItemStack) -> i16 {
    match stack.item {
        327 => 20_000,
        173 => 16_000,
        369 => 2_400,
        263 => 1_600,
        5
        | 17
        | 25
        | 47
        | 53
        | 54
        | 58
        | 72
        | 84
        | 85
        | 96
        | 107
        | 134..=136
        | 146
        | 151
        | 162
        | 163
        | 164
        | 183..=192 => 300,
        126 => 150,
        268..=271 | 290 | 324 | 427..=431 => 200,
        6 | 280 => 100,
        _ => 0,
    }
}

pub fn smelting(stack: &ItemStack) -> Option<(ItemStack, f32)> {
    let (item, damage, experience) = match stack.item {
        15 => (265, 0, 0.7),
        14 => (266, 0, 1.0),
        56 => (264, 0, 1.0),
        21 => (351, 4, 0.2),
        73 => (331, 0, 0.7),
        129 => (388, 0, 1.0),
        153 => (406, 0, 0.2),
        16 => (263, 0, 0.1),
        12 => (20, 0, 0.1),
        4 => (1, 0, 0.1),
        82 => (172, 0, 0.35),
        337 => (336, 0, 0.3),
        87 => (405, 0, 0.1),
        81 => (351, 2, 0.2),
        17 | 162 => (263, 1, 0.15),
        319 => (320, 0, 0.35),
        363 => (364, 0, 0.35),
        365 => (366, 0, 0.35),
        349 if stack.damage <= 1 => (350, stack.damage, 0.35),
        392 => (393, 0, 0.35),
        423 => (424, 0, 0.35),
        411 => (412, 0, 0.35),
        98 if stack.damage == 0 => (98, 2, 0.1),
        _ => return None,
    };
    Some((ItemStack::new(item, 1, damage), experience))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Furnace {
    pub input: Option<ItemStack>,
    pub fuel: Option<ItemStack>,
    pub output: Option<ItemStack>,
    pub burn_left: i16,
    pub burn_total: i16,
    pub cook: i16,
    pub experience: f32,
}

impl Furnace {
    pub fn slots(&self) -> Vec<Option<ItemStack>> {
        vec![self.input.clone(), self.fuel.clone(), self.output.clone()]
    }

    pub fn set_slots(&mut self, slots: &[Option<ItemStack>]) {
        self.input = slots.first().cloned().flatten();
        self.fuel = slots.get(1).cloned().flatten();
        self.output = slots.get(2).cloned().flatten();
    }

    pub fn is_burning(&self) -> bool {
        self.burn_left > 0
    }

    pub fn is_empty(&self) -> bool {
        self.input.is_none()
            && self.fuel.is_none()
            && self.output.is_none()
            && self.burn_left == 0
            && self.cook == 0
            && self.experience == 0.0
    }

    fn can_smelt(&self) -> bool {
        let Some((result, _)) = self.input.as_ref().and_then(smelting) else {
            return false;
        };
        match &self.output {
            None => true,
            Some(out) => {
                out.item == result.item
                    && out.damage == result.damage
                    && u32::from(out.count) + u32::from(result.count)
                        <= u32::from(max_stack(out.item))
            }
        }
    }

    fn smelt(&mut self) {
        let Some((result, experience)) = self.input.as_ref().and_then(smelting) else {
            return;
        };
        match &mut self.output {
            Some(out) => out.count += result.count,
            None => self.output = Some(result),
        }
        self.experience += experience;
        if let Some(input) = &mut self.input {
            input.count = input.count.saturating_sub(1);
            if input.count == 0 {
                self.input = None;
            }
        }
    }

    fn burn_fuel(&mut self) {
        let Some(fuel) = &mut self.fuel else {
            return;
        };
        let time = fuel_time(fuel);
        if time == 0 {
            return;
        }
        self.burn_total = time;
        self.burn_left = time;
        fuel.count = fuel.count.saturating_sub(1);
        if fuel.count == 0 {
            let item = fuel.item;
            self.fuel = container_item(item).map(|left| ItemStack::new(left, 1, 0));
        }
    }

    pub fn tick(&mut self) -> bool {
        let was_burning = self.is_burning();
        if self.burn_left > 0 {
            self.burn_left -= 1;
        }
        if self.is_burning() || (self.fuel.is_some() && self.input.is_some()) {
            if !self.is_burning() && self.can_smelt() {
                self.burn_fuel();
            }
            if self.is_burning() && self.can_smelt() {
                self.cook += 1;
                if self.cook >= COOK_TIME {
                    self.cook = 0;
                    self.smelt();
                }
            } else {
                self.cook = 0;
            }
        } else if self.cook > 0 {
            self.cook = (self.cook - 2).clamp(0, COOK_TIME);
        }
        was_burning != self.is_burning()
    }

    pub fn take_experience(&mut self, taken: u8, before: u8) -> f32 {
        if before == 0 || taken == 0 {
            return 0.0;
        }
        let share = (self.experience * f32::from(taken) / f32::from(before)).min(self.experience);
        self.experience -= share;
        share
    }
}

#[derive(Debug, Default)]
pub struct LocalTiles {
    chests: BTreeMap<[i32; 3], Vec<Option<ItemStack>>>,
    ender: Vec<Option<ItemStack>>,
    furnaces: BTreeMap<[i32; 3], Furnace>,
    signs: BTreeMap<[i32; 3], [String; SIGN_LINES]>,
    commands: BTreeMap<[i32; 3], StoredCommand>,
}

fn padded(slots: &[Option<ItemStack>], size: usize) -> Vec<Option<ItemStack>> {
    let mut out: Vec<Option<ItemStack>> = slots.iter().take(size).cloned().collect();
    out.resize(size, None);
    out
}

fn all_empty(slots: &[Option<ItemStack>]) -> bool {
    slots.iter().all(Option::is_none)
}

impl LocalTiles {
    pub fn chest(&self, at: [i32; 3]) -> Vec<Option<ItemStack>> {
        padded(
            self.chests.get(&at).map_or(&[][..], Vec::as_slice),
            CHEST_SLOTS,
        )
    }

    pub fn set_chest(&mut self, at: [i32; 3], slots: &[Option<ItemStack>]) {
        let slots = padded(slots, CHEST_SLOTS);
        if all_empty(&slots) {
            self.chests.remove(&at);
        } else {
            self.chests.insert(at, slots);
        }
    }

    pub fn ender(&self) -> Vec<Option<ItemStack>> {
        padded(&self.ender, CHEST_SLOTS)
    }

    pub fn set_ender(&mut self, slots: &[Option<ItemStack>]) {
        let slots = padded(slots, CHEST_SLOTS);
        self.ender = if all_empty(&slots) { Vec::new() } else { slots };
    }

    pub fn furnace(&self, at: [i32; 3]) -> Furnace {
        self.furnaces.get(&at).cloned().unwrap_or_default()
    }

    pub fn furnace_mut(&mut self, at: [i32; 3]) -> &mut Furnace {
        self.furnaces.entry(at).or_default()
    }

    #[cfg(test)]
    pub fn sign(&self, at: [i32; 3]) -> Option<&[String; SIGN_LINES]> {
        self.signs.get(&at)
    }

    pub fn set_sign(&mut self, at: [i32; 3], lines: [String; SIGN_LINES]) {
        if lines.iter().all(String::is_empty) {
            self.signs.remove(&at);
        } else {
            self.signs.insert(at, lines);
        }
    }

    pub fn set_command(&mut self, at: [i32; 3], stored: StoredCommand) {
        if stored == StoredCommand::default() {
            self.commands.remove(&at);
        } else {
            self.commands.insert(at, stored);
        }
    }

    /// Puts the texts of the signs and the command blocks of a chunk back into the world.
    pub fn restore_texts(&self, world: &mut World, chunk: (i32, i32)) {
        let range = |at: &[i32; 3]| at[0] >> 4 == chunk.0 && at[2] >> 4 == chunk.1;
        for (at, lines) in self.signs.iter().filter(|(at, _)| range(at)) {
            world.tiles.set_data(
                *at,
                TileData::Sign {
                    lines: lines.clone(),
                },
            );
        }
        for (at, stored) in self.commands.iter().filter(|(at, _)| range(at)) {
            world.tiles.set_data(*at, TileData::Command(stored.clone()));
        }
    }

    pub fn forget(&mut self, at: [i32; 3]) -> Vec<ItemStack> {
        self.signs.remove(&at);
        self.commands.remove(&at);
        let mut spilled = Vec::new();
        if let Some(slots) = self.chests.remove(&at) {
            spilled.extend(slots.into_iter().flatten());
        }
        if let Some(furnace) = self.furnaces.remove(&at) {
            spilled.extend(furnace.input);
            spilled.extend(furnace.fuel);
            spilled.extend(furnace.output);
        }
        spilled
    }

    pub fn tick(&mut self, world: &mut World, dirty: &mut Vec<SectionPos>) {
        for (at, furnace) in &mut self.furnaces {
            let state = world.block(at[0], at[1], at[2]);
            if state.id() != FURNACE && state.id() != LIT_FURNACE {
                continue;
            }
            if !furnace.tick() {
                continue;
            }
            let id = if furnace.is_burning() {
                LIT_FURNACE
            } else {
                FURNACE
            };
            if state.id() != id {
                world.set_block_lit(
                    at[0],
                    at[1],
                    at[2],
                    BlockState::new(id, state.meta()),
                    dirty,
                );
            }
        }
        self.furnaces.retain(|_, furnace| !furnace.is_empty());
    }

    pub fn saved(&self) -> SavedTiles {
        SavedTiles {
            chests: self
                .chests
                .iter()
                .map(|(at, slots)| SavedContainer {
                    position: *at,
                    slots: saved_slots(slots),
                })
                .collect(),
            furnaces: self
                .furnaces
                .iter()
                .map(|(at, furnace)| SavedFurnace {
                    position: *at,
                    slots: saved_slots(&furnace.slots()),
                    burn_left: i64::from(furnace.burn_left),
                    burn_total: i64::from(furnace.burn_total),
                    cook: i64::from(furnace.cook),
                    experience: f64::from(furnace.experience),
                })
                .collect(),
            signs: self
                .signs
                .iter()
                .map(|(at, lines)| SavedSign {
                    position: *at,
                    lines: lines.to_vec(),
                })
                .collect(),
            commands: self.saved_commands(),
            ender: saved_slots(&self.ender),
        }
    }

    fn saved_commands(&self) -> Vec<SavedCommand> {
        let mut left = MAX_COMMAND_BYTES;
        self.commands
            .iter()
            .map_while(|(at, stored)| {
                left = left.checked_sub(stored.command.len() + stored.output.len())?;
                Some(SavedCommand {
                    position: *at,
                    command: stored.command.clone(),
                    output: stored.output.clone(),
                    track_output: stored.track_output,
                })
            })
            .collect()
    }

    pub fn restored(saved: &SavedTiles) -> Self {
        let mut tiles = Self::default();
        for chest in &saved.chests {
            let slots = restored_slots(&chest.slots, CHEST_SLOTS);
            if !all_empty(&slots) {
                tiles.chests.insert(chest.position, slots);
            }
        }
        for saved in &saved.furnaces {
            let slots = restored_slots(&saved.slots, 3);
            let mut furnace = Furnace {
                burn_left: saved.burn_left.clamp(0, MAX_FUEL_TIME) as i16,
                burn_total: saved.burn_total.clamp(0, MAX_FUEL_TIME) as i16,
                cook: saved.cook.clamp(0, i64::from(COOK_TIME)) as i16,
                experience: if saved.experience.is_finite() {
                    saved.experience.clamp(0.0, 1.0e6) as f32
                } else {
                    0.0
                },
                ..Furnace::default()
            };
            furnace.set_slots(&slots);
            if furnace.burn_left > furnace.burn_total {
                furnace.burn_total = furnace.burn_left;
            }
            tiles.furnaces.insert(saved.position, furnace);
        }
        for sign in &saved.signs {
            let mut lines: [String; SIGN_LINES] = Default::default();
            for (line, text) in lines.iter_mut().zip(&sign.lines) {
                *line = text
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(MAX_SIGN_CHARS)
                    .collect();
            }
            if !lines.iter().all(String::is_empty) {
                tiles.signs.insert(sign.position, lines);
            }
        }
        for saved in &saved.commands {
            let cut = |text: &str| text.chars().take(MAX_COMMAND_CHARS).collect();
            let stored = StoredCommand {
                command: cut(&saved.command),
                output: cut(&saved.output),
                track_output: saved.track_output,
            };
            tiles.set_command(saved.position, stored);
        }
        let ender = restored_slots(&saved.ender, CHEST_SLOTS);
        if !all_empty(&ender) {
            tiles.ender = ender;
        }
        tiles
    }
}

fn saved_slots(slots: &[Option<ItemStack>]) -> Vec<SavedSlot> {
    slots
        .iter()
        .enumerate()
        .filter_map(|(slot, stack)| {
            Some(SavedSlot {
                slot: slot as i64,
                stack: saved_stack(stack.as_ref()?),
            })
        })
        .collect()
}

fn restored_slots(saved: &[SavedSlot], size: usize) -> Vec<Option<ItemStack>> {
    let mut slots = vec![None; size];
    for entry in saved {
        let Ok(slot) = usize::try_from(entry.slot) else {
            continue;
        };
        if slot < size && slots[slot].is_none() {
            slots[slot] = restored_stack(&entry.stack);
        }
    }
    slots
}

#[cfg(test)]
mod tests {
    use mako_world::ColumnPos;

    use super::*;

    fn stack(item: u16, count: u8) -> Option<ItemStack> {
        Some(ItemStack::new(item, count, 0))
    }

    fn furnace(input: Option<ItemStack>, fuel: Option<ItemStack>) -> Furnace {
        Furnace {
            input,
            fuel,
            ..Furnace::default()
        }
    }

    #[test]
    fn coal_smelts_eight_items_and_a_stick_burns_for_half_an_item() {
        assert_eq!(fuel_time(&ItemStack::new(263, 1, 0)), 1600);
        assert_eq!(fuel_time(&ItemStack::new(280, 1, 0)), 100);
        assert_eq!(fuel_time(&ItemStack::new(327, 1, 0)), 20_000);
        assert_eq!(fuel_time(&ItemStack::new(1, 1, 0)), 0);
        assert_eq!(1600 / COOK_TIME, 8);
    }

    #[test]
    fn an_item_takes_two_hundred_ticks_and_uses_one_fuel() {
        let mut oven = furnace(stack(15, 2), stack(263, 1));
        assert!(oven.tick());
        assert!(oven.is_burning());
        assert_eq!(oven.fuel, None);
        for _ in 0..198 {
            oven.tick();
        }
        assert_eq!(oven.output, None);
        oven.tick();
        assert_eq!(oven.output, stack(265, 1));
        assert_eq!(oven.input, stack(15, 1));
        assert!((oven.experience - 0.7).abs() < 1e-6);
    }

    #[test]
    fn the_flame_dies_when_the_fuel_runs_out_and_the_arrow_slides_back() {
        let mut oven = furnace(stack(4, 64), stack(280, 1));
        oven.tick();
        let mut changes = 0;
        for _ in 0..100 {
            changes += usize::from(oven.tick());
        }
        assert_eq!(changes, 1);
        assert!(!oven.is_burning());
        assert!(oven.cook > 0);
        for _ in 0..60 {
            oven.tick();
        }
        assert_eq!(oven.cook, 0);
        let mut oven = furnace(stack(4, 64), stack(280, 1));
        oven.cook = 51;
        oven.input = None;
        oven.tick();
        assert_eq!(oven.cook, 49);
    }

    #[test]
    fn lava_buckets_leave_an_empty_bucket() {
        let mut oven = furnace(stack(12, 1), stack(327, 1));
        oven.tick();
        assert_eq!(oven.fuel, stack(325, 1));
        assert_eq!(oven.burn_total, 20_000);
    }

    #[test]
    fn a_full_or_different_output_blocks_smelting() {
        let mut oven = furnace(stack(15, 1), stack(263, 1));
        oven.output = stack(265, 64);
        oven.tick();
        assert!(!oven.is_burning());
        assert_eq!(oven.fuel, stack(263, 1));
        oven.output = stack(266, 1);
        oven.tick();
        assert!(!oven.is_burning());
        oven.output = stack(265, 10);
        oven.tick();
        assert!(oven.is_burning());
    }

    #[test]
    fn fish_keep_their_kind_and_wood_makes_charcoal() {
        let salmon = ItemStack::new(349, 1, 1);
        assert_eq!(
            smelting(&salmon).map(|(out, _)| (out.item, out.damage)),
            Some((350, 1))
        );
        let puffer = ItemStack::new(349, 3, 0);
        assert!(smelting(&ItemStack::new(349, 1, 2)).is_none());
        assert!(smelting(&puffer).is_some());
        let log = ItemStack::new(17, 1, 2);
        assert_eq!(
            smelting(&log).map(|(out, _)| (out.item, out.damage)),
            Some((263, 1))
        );
        assert!(smelting(&ItemStack::new(98, 1, 1)).is_none());
    }

    #[test]
    fn taking_the_whole_output_pays_all_stored_experience() {
        let mut oven = furnace(None, None);
        oven.experience = 3.5;
        assert!((oven.take_experience(2, 4) - 1.75).abs() < 1e-6);
        assert!((oven.take_experience(2, 2) - 1.75).abs() < 1e-6);
        assert_eq!(oven.experience, 0.0);
    }

    #[test]
    fn chests_keep_their_items_and_empty_chests_are_forgotten() {
        let mut tiles = LocalTiles::default();
        let at = [3, 64, 4];
        let mut slots = vec![None; CHEST_SLOTS];
        slots[5] = stack(264, 3);
        tiles.set_chest(at, &slots);
        assert_eq!(tiles.chest(at)[5], stack(264, 3));
        tiles.set_chest(at, &[]);
        assert_eq!(tiles.chest(at), vec![None; CHEST_SLOTS]);
        assert!(tiles.saved().chests.is_empty());
    }

    #[test]
    fn the_whole_store_round_trips_through_json() {
        let mut tiles = LocalTiles::default();
        let mut slots = vec![None; CHEST_SLOTS];
        slots[0] = stack(1, 64);
        slots[26] = stack(276, 1);
        tiles.set_chest([1, 2, 3], &slots);
        tiles.set_ender(&slots);
        let oven = tiles.furnace_mut([5, 5, 5]);
        oven.input = stack(15, 5);
        oven.fuel = stack(263, 2);
        oven.burn_left = 40;
        oven.burn_total = 100;
        oven.cook = 12;
        oven.experience = 0.5;
        tiles.set_sign(
            [9, 9, 9],
            ["a".into(), "b".into(), String::new(), "d".into()],
        );
        let json = serde_json::to_string(&tiles.saved()).expect("json");
        let loaded = LocalTiles::restored(&serde_json::from_str(&json).expect("parse"));
        assert_eq!(loaded.chest([1, 2, 3]), tiles.chest([1, 2, 3]));
        assert_eq!(loaded.ender(), tiles.ender());
        assert_eq!(loaded.furnace([5, 5, 5]), tiles.furnace([5, 5, 5]));
        assert_eq!(loaded.sign([9, 9, 9]), tiles.sign([9, 9, 9]));
    }

    #[test]
    fn damaged_tile_data_is_clamped_or_dropped() {
        let saved = SavedTiles {
            chests: vec![SavedContainer {
                position: [0, 0, 0],
                slots: vec![
                    SavedSlot {
                        slot: 30,
                        stack: saved_stack(&ItemStack::new(1, 1, 0)),
                    },
                    SavedSlot {
                        slot: -1,
                        stack: saved_stack(&ItemStack::new(1, 1, 0)),
                    },
                    SavedSlot {
                        slot: 2,
                        stack: mako_integrated_server::SavedStack {
                            item: 99_999,
                            count: 1,
                            ..Default::default()
                        },
                    },
                ],
            }],
            furnaces: vec![SavedFurnace {
                position: [1, 1, 1],
                burn_left: 99_999_999,
                burn_total: -4,
                cook: 7000,
                experience: f64::NAN,
                slots: Vec::new(),
            }],
            signs: vec![SavedSign {
                position: [2, 2, 2],
                lines: vec!["x\u{7}y".into(); 9],
            }],
            commands: vec![SavedCommand {
                position: [3, 3, 3],
                command: "a".repeat(40_000),
                output: "{".into(),
                track_output: true,
            }],
            ender: Vec::new(),
        };
        let tiles = LocalTiles::restored(&saved);
        assert_eq!(tiles.chest([0, 0, 0]), vec![None; CHEST_SLOTS]);
        let oven = tiles.furnace([1, 1, 1]);
        assert_eq!(oven.burn_left, 20_000);
        assert_eq!(oven.burn_total, 20_000);
        assert_eq!(oven.cook, COOK_TIME);
        assert_eq!(oven.experience, 0.0);
        assert_eq!(
            tiles.sign([2, 2, 2]).map(|l| l[0].clone()),
            Some("xy".to_string())
        );
        assert_eq!(tiles.saved().commands[0].command.len(), MAX_COMMAND_CHARS);
    }

    #[test]
    fn a_command_block_keeps_its_command_until_it_is_broken() {
        let at = [-3, 64, 20];
        let stored = StoredCommand {
            command: "time set day".into(),
            output: "\"done\"".into(),
            track_output: false,
        };
        let mut tiles = LocalTiles::default();
        tiles.set_command(at, stored.clone());
        let mut tiles = LocalTiles::restored(&tiles.saved());
        let mut world = World::new();
        world.insert_column(ColumnPos { x: -1, z: 1 }, mako_world::Column::empty());
        world.set_block(at[0], at[1], at[2], BlockState::new(137, 0));
        tiles.restore_texts(&mut world, (0, 1));
        assert_eq!(
            world.tiles.get(at).map(|tile| &tile.data),
            Some(&TileData::None)
        );
        tiles.restore_texts(&mut world, (-1, 1));
        assert_eq!(
            world.tiles.get(at).map(|tile| &tile.data),
            Some(&TileData::Command(stored))
        );
        assert!(tiles.forget(at).is_empty());
        assert!(tiles.saved().commands.is_empty());
    }

    #[test]
    fn huge_commands_never_make_the_tile_file_too_big_to_read() {
        let mut tiles = LocalTiles::default();
        for x in 0..400 {
            let command = "\"".repeat(MAX_COMMAND_CHARS);
            tiles.set_command(
                [x, 1, 1],
                StoredCommand {
                    command,
                    ..StoredCommand::default()
                },
            );
        }
        let saved = tiles.saved().commands;
        let bytes: usize = saved.iter().map(|saved| saved.command.len() * 2).sum();
        assert!(!saved.is_empty() && bytes <= 8 * 1024 * 1024, "{bytes}");
    }

    #[test]
    fn breaking_a_container_spills_everything_and_forgets_the_sign() {
        let mut tiles = LocalTiles::default();
        let at = [1, 1, 1];
        let mut slots = vec![None; CHEST_SLOTS];
        slots[3] = stack(4, 2);
        tiles.set_chest(at, &slots);
        let oven = tiles.furnace_mut(at);
        oven.output = stack(265, 3);
        tiles.set_sign(
            at,
            ["a".into(), String::new(), String::new(), String::new()],
        );
        let spilled = tiles.forget(at);
        assert_eq!(spilled.len(), 2);
        assert!(tiles.sign(at).is_none());
        assert!(tiles.saved().chests.is_empty());
    }

    #[test]
    fn the_world_furnace_lights_while_it_burns_and_goes_out_after() {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, mako_world::Column::empty());
        world.set_block(1, 64, 1, BlockState::new(FURNACE, 3));
        let mut tiles = LocalTiles::default();
        let oven = tiles.furnace_mut([1, 64, 1]);
        oven.input = stack(4, 1);
        oven.fuel = stack(280, 1);
        let mut dirty = Vec::new();
        tiles.tick(&mut world, &mut dirty);
        assert_eq!(world.block(1, 64, 1), BlockState::new(LIT_FURNACE, 3));
        for _ in 0..120 {
            tiles.tick(&mut world, &mut dirty);
        }
        assert_eq!(world.block(1, 64, 1), BlockState::new(FURNACE, 3));
    }

    #[test]
    fn a_world_keeps_every_chest_furnace_sign_and_command_it_saved() {
        let at = |x: i32| [x, 64, 0];
        let item = SavedSlot {
            slot: 0,
            stack: saved_stack(&ItemStack::new(264, 1, 0)),
        };
        let saved = SavedTiles {
            chests: (0..50_001)
                .map(|x| SavedContainer {
                    position: at(x),
                    slots: vec![item.clone()],
                })
                .collect(),
            furnaces: (0..50_001)
                .map(|x| SavedFurnace {
                    position: at(x),
                    slots: vec![item.clone()],
                    ..SavedFurnace::default()
                })
                .collect(),
            signs: (0..50_001)
                .map(|x| SavedSign {
                    position: at(x),
                    lines: vec!["a".into(); SIGN_LINES],
                })
                .collect(),
            commands: (0..50_001)
                .map(|x| SavedCommand {
                    position: at(x),
                    command: "a".into(),
                    output: String::new(),
                    track_output: true,
                })
                .collect(),
            ender: Vec::new(),
        };
        let again = LocalTiles::restored(&saved).saved();
        let counts = |tiles: &SavedTiles| {
            [
                tiles.chests.len(),
                tiles.furnaces.len(),
                tiles.signs.len(),
                tiles.commands.len(),
            ]
        };
        assert_eq!(counts(&again), counts(&saved));
        assert!(again == saved);
    }
}
