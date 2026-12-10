//! Block entities of the integrated server: the contents of chests and
//! furnaces and the furnace's burning and cooking, plus the block state
//! helpers they need. Fuel burn times come from the Minecraft Wiki.

use std::collections::HashMap;

use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::slot::Slot;
use mako_world_v774::inventory::max_stack_size;
use mako_world_v774::{BlockRegistry, BlockState, ItemRegistry};

use super::recipes::{RecipeBook, Smelted};
use super::save::{ItemPatch, SavedBlockEntityV774, SavedItemV774, SavedSlotV774};

pub const CHEST: &str = "chest";
pub const FURNACE: &str = "furnace";
pub use mako_world_v774::inventory::{
    CHEST_MENU_SLOTS as CHEST_SLOTS, FURNACE_MENU_SLOTS as FURNACE_SLOTS,
};
pub const FURNACE_INPUT: usize = 0;
pub const FURNACE_FUEL: usize = 1;
pub const FURNACE_OUTPUT: usize = 2;
/// Container data values of the furnace menu: burn time left, burn time of
/// the current fuel, cook progress and cook time.
pub const FURNACE_PROPERTIES: usize = 4;
const DEFAULT_COOK_TICKS: i32 = 200;
const COOL_DOWN_PER_TICK: i32 = 2;
const WOODS: [&str; 10] = [
    "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak",
    "bamboo",
];

/// Ticks one item burns in a furnace, `None` when it is no fuel.
pub fn burn_ticks(short_name: &str) -> Option<i32> {
    let exact = match short_name {
        "lava_bucket" => Some(20_000),
        "coal_block" => Some(16_000),
        "dried_kelp_block" => Some(4_001),
        "blaze_rod" => Some(2_400),
        "coal" | "charcoal" => Some(1_600),
        "bamboo" | "scaffolding" => Some(50),
        "stick" | "bowl" | "dead_bush" | "azalea" | "flowering_azalea" | "mangrove_roots" => {
            Some(100)
        }
        "crafting_table" | "chest" | "trapped_chest" | "barrel" | "bookshelf"
        | "chiseled_bookshelf" | "loom" | "lectern" | "composter" | "jukebox" | "note_block"
        | "daylight_detector" | "ladder" | "bow" | "crossbow" | "fishing_rod" | "bamboo_mosaic" => {
            Some(300)
        }
        "wooden_sword" | "wooden_pickaxe" | "wooden_axe" | "wooden_shovel" | "wooden_hoe" => {
            Some(200)
        }
        "bamboo_mosaic_slab" => Some(150),
        "bamboo_mosaic_stairs" => Some(300),
        _ => None,
    };
    if exact.is_some() {
        return exact;
    }
    if short_name.ends_with("_banner") {
        return Some(300);
    }
    if short_name.ends_with("_wool") {
        return Some(100);
    }
    if short_name.ends_with("_carpet") {
        return Some(67);
    }
    if short_name.ends_with("_boat") || short_name.ends_with("_raft") {
        return Some(1_200);
    }
    if short_name.ends_with("_chest_boat") || short_name.ends_with("_chest_raft") {
        return Some(1_200);
    }
    let plain = short_name.strip_prefix("stripped_").unwrap_or(short_name);
    let wood = WOODS
        .iter()
        .filter_map(|wood| plain.strip_prefix(wood)?.strip_prefix('_'))
        .min_by_key(|rest| rest.len())?;
    match wood {
        "planks" | "log" | "wood" | "block" | "stairs" | "fence" | "fence_gate" | "trapdoor"
        | "pressure_plate" => Some(300),
        "slab" => Some(150),
        "door" | "sign" => Some(200),
        "button" | "sapling" => Some(100),
        "hanging_sign" => Some(800),
        _ => None,
    }
}

/// The item a used-up fuel leaves behind.
fn fuel_remainder(short_name: &str) -> Option<&'static str> {
    (short_name == "lava_bucket").then_some("minecraft:bucket")
}

fn item_short_name(items: &ItemRegistry, item_id: i32) -> Option<&str> {
    let entry = u16::try_from(item_id).ok().and_then(|id| items.item(id))?;
    Some(entry.short_name.as_str())
}

/// Whether the item burns, for the fuel slot of a furnace menu.
pub fn is_fuel(items: &ItemRegistry, item_id: i32) -> bool {
    item_short_name(items, item_id)
        .and_then(burn_ticks)
        .is_some()
}

/// The value of the block state property `key`, if the state has it.
pub fn property<'a>(blocks: &'a BlockRegistry, state: BlockState, key: &str) -> Option<&'a str> {
    blocks
        .state(state)?
        .properties
        .iter()
        .find(|(name, _)| &**name == key)
        .map(|(_, value)| &**value)
}

/// The state of the same block with one property changed.
pub fn with_property(
    blocks: &BlockRegistry,
    state: BlockState,
    key: &str,
    value: &str,
) -> Option<BlockState> {
    let info = blocks.state(state)?;
    let name = blocks.block_name(state)?;
    if !info.properties.iter().any(|(name, _)| &**name == key) {
        return None;
    }
    let mut properties: Vec<(&str, &str)> = info
        .properties
        .iter()
        .map(|(name, current)| {
            if &**name == key {
                (&**name, value)
            } else {
                (&**name, &**current)
            }
        })
        .collect();
    properties.sort_unstable_by_key(|(name, _)| *name);
    let joined: Vec<String> = properties
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    blocks.state_by_name(&format!("{name}[{}]", joined.join(",")))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Furnace {
    pub slots: Vec<Slot>,
    pub burn_left: i32,
    pub burn_total: i32,
    pub cook: i32,
    pub cook_total: i32,
}

impl Furnace {
    pub fn new() -> Self {
        Self {
            slots: vec![Slot::empty(); FURNACE_SLOTS],
            burn_left: 0,
            burn_total: 0,
            cook: 0,
            cook_total: DEFAULT_COOK_TICKS,
        }
    }

    pub fn lit(&self) -> bool {
        self.burn_left > 0
    }

    /// The four container data values the furnace screen shows.
    pub fn properties(&self) -> [i16; FURNACE_PROPERTIES] {
        let clamp = |value: i32| value.clamp(0, i32::from(i16::MAX)) as i16;
        [
            clamp(self.burn_left),
            clamp(self.burn_total),
            clamp(self.cook),
            clamp(self.cook_total),
        ]
    }

    fn recipe(&self, recipes: &RecipeBook, items: &ItemRegistry) -> Option<Smelted> {
        let input = &self.slots[FURNACE_INPUT];
        if input.is_empty() {
            return None;
        }
        let smelted = recipes.smelt(input.item_id)?;
        let output = &self.slots[FURNACE_OUTPUT];
        let fits = output.is_empty()
            || (output.item_id == smelted.item_id
                && output.added.is_empty()
                && output.removed.is_empty()
                && output.count + smelted.count <= max_stack_size(items, output.item_id));
        fits.then_some(smelted)
    }

    fn burn_fuel(&mut self, items: &ItemRegistry) -> bool {
        let fuel = &self.slots[FURNACE_FUEL];
        if fuel.is_empty() {
            return false;
        }
        let Some(name) = item_short_name(items, fuel.item_id) else {
            return false;
        };
        let Some(ticks) = burn_ticks(name) else {
            return false;
        };
        let remainder = fuel_remainder(name)
            .and_then(|name| items.index(name))
            .map(i32::from);
        let fuel = &mut self.slots[FURNACE_FUEL];
        fuel.count -= 1;
        if fuel.count <= 0 {
            *fuel = match remainder {
                Some(item_id) => Slot {
                    count: 1,
                    item_id,
                    ..Slot::empty()
                },
                None => Slot::empty(),
            };
        }
        self.burn_left = ticks;
        self.burn_total = ticks;
        true
    }

    fn finish(&mut self, smelted: Smelted) {
        let output = &mut self.slots[FURNACE_OUTPUT];
        if output.is_empty() {
            *output = Slot {
                count: smelted.count,
                item_id: smelted.item_id,
                ..Slot::empty()
            };
        } else {
            output.count += smelted.count;
        }
        let input = &mut self.slots[FURNACE_INPUT];
        input.count -= 1;
        if input.count <= 0 {
            *input = Slot::empty();
        }
    }

    /// One game tick. Returns whether the furnace lit up or went out.
    pub fn tick(&mut self, recipes: &RecipeBook, items: &ItemRegistry) -> bool {
        let was_lit = self.lit();
        if was_lit {
            self.burn_left -= 1;
        }
        let smelted = self.recipe(recipes, items);
        if let Some(smelted) = smelted {
            self.cook_total = smelted.cook_ticks;
            if !self.lit() {
                self.burn_fuel(items);
            }
            if self.lit() {
                self.cook += 1;
                if self.cook >= self.cook_total {
                    self.cook = 0;
                    self.finish(smelted);
                }
            } else {
                self.cool_down();
            }
        } else {
            self.cool_down();
        }
        was_lit != self.lit()
    }

    fn cool_down(&mut self) {
        self.cook = (self.cook - COOL_DOWN_PER_TICK).max(0);
    }
}

impl Default for Furnace {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum BlockEntity {
    Chest(Vec<Slot>),
    Furnace(Furnace),
}

impl BlockEntity {
    /// A fresh block entity for the block named `short_name`, if it has one.
    pub fn for_block(short_name: &str) -> Option<Self> {
        match short_name {
            CHEST => Some(Self::Chest(vec![Slot::empty(); CHEST_SLOTS])),
            FURNACE => Some(Self::Furnace(Furnace::new())),
            _ => None,
        }
    }

    pub fn short_name(&self) -> &'static str {
        match self {
            Self::Chest(_) => CHEST,
            Self::Furnace(_) => FURNACE,
        }
    }

    pub fn slots(&self) -> &[Slot] {
        match self {
            Self::Chest(slots) => slots,
            Self::Furnace(furnace) => &furnace.slots,
        }
    }

    pub fn slots_mut(&mut self) -> &mut Vec<Slot> {
        match self {
            Self::Chest(slots) => slots,
            Self::Furnace(furnace) => &mut furnace.slots,
        }
    }
}

/// Where the block entities of a world live.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct BlockEntities {
    map: HashMap<BlockPos, BlockEntity>,
}

impl BlockEntities {
    pub fn get(&self, pos: BlockPos) -> Option<&BlockEntity> {
        self.map.get(&pos)
    }

    pub fn get_mut(&mut self, pos: BlockPos) -> Option<&mut BlockEntity> {
        self.map.get_mut(&pos)
    }

    pub fn insert(&mut self, pos: BlockPos, entity: BlockEntity) {
        self.map.insert(pos, entity);
    }

    /// The block entity at `pos`, created empty when the block should have
    /// one and none exists yet.
    pub fn ensure(&mut self, pos: BlockPos, short_name: &str) -> Option<&mut BlockEntity> {
        if self.map.get(&pos).map(BlockEntity::short_name) != Some(short_name) {
            self.map.insert(pos, BlockEntity::for_block(short_name)?);
        }
        self.map.get_mut(&pos)
    }

    pub fn remove(&mut self, pos: BlockPos) -> Option<BlockEntity> {
        self.map.remove(&pos)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&BlockPos, &BlockEntity)> {
        self.map.iter()
    }

    /// The block entities as the save file keeps them. Empty ones are left
    /// out: they are made again when the block is opened.
    pub fn to_saved(&self, items: &ItemRegistry) -> Vec<SavedBlockEntityV774> {
        let mut saved: Vec<SavedBlockEntityV774> = self
            .map
            .iter()
            .filter_map(|(pos, entity)| {
                let slots: Vec<SavedSlotV774> = entity
                    .slots()
                    .iter()
                    .enumerate()
                    .filter(|(_, slot)| !slot.is_empty())
                    .filter_map(|(index, slot)| {
                        let name = items.name(u16::try_from(slot.item_id).ok()?)?;
                        Some(SavedSlotV774 {
                            slot: index as i64,
                            stack: SavedItemV774 {
                                item: name.to_string(),
                                count: i64::from(slot.count),
                                patch: ItemPatch::default(),
                            },
                        })
                    })
                    .collect();
                let mut record = SavedBlockEntityV774 {
                    position: [pos.x, pos.y, pos.z],
                    kind: entity.short_name().to_string(),
                    slots,
                    ..SavedBlockEntityV774::default()
                };
                if let BlockEntity::Furnace(furnace) = entity {
                    record.burn_left = i64::from(furnace.burn_left);
                    record.burn_total = i64::from(furnace.burn_total);
                    record.cook = i64::from(furnace.cook);
                    record.cook_total = i64::from(furnace.cook_total);
                }
                let idle = record.slots.is_empty() && record.burn_left == 0 && record.cook == 0;
                (!idle).then_some(record)
            })
            .collect();
        saved.sort_by_key(|record| record.position);
        saved
    }

    /// The block entities a save file describes. Items the game data no
    /// longer knows are dropped.
    pub fn restore(saved: &[SavedBlockEntityV774], items: &ItemRegistry) -> Self {
        let mut entities = Self::default();
        for record in saved {
            let Some(mut entity) = BlockEntity::for_block(&record.kind) else {
                continue;
            };
            let slots = entity.slots_mut();
            for saved_slot in &record.slots {
                let Ok(index) = usize::try_from(saved_slot.slot) else {
                    continue;
                };
                let (Some(target), Some(item), Ok(count)) = (
                    slots.get_mut(index),
                    items.index(&saved_slot.stack.item),
                    i32::try_from(saved_slot.stack.count),
                ) else {
                    continue;
                };
                *target = Slot {
                    count,
                    item_id: i32::from(item),
                    ..Slot::empty()
                };
            }
            if let BlockEntity::Furnace(furnace) = &mut entity {
                let ticks = |value: i64| i32::try_from(value).unwrap_or(0);
                furnace.burn_left = ticks(record.burn_left);
                furnace.burn_total = ticks(record.burn_total);
                furnace.cook = ticks(record.cook);
                furnace.cook_total = ticks(record.cook_total).max(1);
            }
            let [x, y, z] = record.position;
            entities.insert(BlockPos { x, y, z }, entity);
        }
        entities
    }

    /// Ticks every furnace and returns the ones that lit up or went out.
    pub fn tick_furnaces(
        &mut self,
        recipes: &RecipeBook,
        items: &ItemRegistry,
    ) -> Vec<(BlockPos, bool)> {
        let mut changes = Vec::new();
        for (pos, entity) in &mut self.map {
            if let BlockEntity::Furnace(furnace) = entity
                && furnace.tick(recipes, items)
            {
                changes.push((*pos, furnace.lit()));
            }
        }
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEMS: &str = r#"{
        "minecraft:oak_log": {}, "minecraft:coal": {}, "minecraft:charcoal": {},
        "minecraft:lava_bucket": {"components": {"minecraft:max_stack_size": 1}},
        "minecraft:bucket": {"components": {"minecraft:max_stack_size": 16}},
        "minecraft:raw_iron": {}, "minecraft:iron_ingot": {}, "minecraft:stick": {},
        "minecraft:dirt": {}
    }"#;
    const RECIPES: [&str; 2] = [
        r#"{"type":"minecraft:smelting","cookingtime":200,"ingredient":"minecraft:raw_iron","result":{"id":"minecraft:iron_ingot"}}"#,
        r#"{"type":"minecraft:smelting","cookingtime":10,"ingredient":"minecraft:oak_log","result":{"id":"minecraft:charcoal"}}"#,
    ];

    fn items() -> ItemRegistry {
        ItemRegistry::from_items_report(ITEMS.as_bytes()).unwrap()
    }

    fn book(items: &ItemRegistry) -> RecipeBook {
        let files: Vec<Vec<u8>> = RECIPES.iter().map(|r| r.as_bytes().to_vec()).collect();
        RecipeBook::load(items, &files, &mut |_| None)
    }

    fn stack(items: &ItemRegistry, name: &str, count: i32) -> Slot {
        Slot {
            count,
            item_id: i32::from(items.index(name).unwrap()),
            ..Slot::empty()
        }
    }

    #[test]
    fn fuel_burn_times_follow_the_wiki() {
        assert_eq!(burn_ticks("coal"), Some(1600));
        assert_eq!(burn_ticks("charcoal"), Some(1600));
        assert_eq!(burn_ticks("lava_bucket"), Some(20000));
        assert_eq!(burn_ticks("coal_block"), Some(16000));
        assert_eq!(burn_ticks("blaze_rod"), Some(2400));
        assert_eq!(burn_ticks("stick"), Some(100));
        assert_eq!(burn_ticks("oak_planks"), Some(300));
        assert_eq!(burn_ticks("birch_log"), Some(300));
        assert_eq!(burn_ticks("stripped_dark_oak_log"), Some(300));
        assert_eq!(burn_ticks("oak_slab"), Some(150));
        assert_eq!(burn_ticks("spruce_door"), Some(200));
        assert_eq!(burn_ticks("jungle_boat"), Some(1200));
        assert_eq!(burn_ticks("oak_chest_boat"), Some(1200));
        assert_eq!(burn_ticks("wooden_pickaxe"), Some(200));
        assert_eq!(burn_ticks("white_wool"), Some(100));
        assert_eq!(burn_ticks("crafting_table"), Some(300));
        assert_eq!(burn_ticks("dirt"), None);
        assert_eq!(burn_ticks("stone_slab"), None);
        assert_eq!(burn_ticks("iron_ingot"), None);
        assert_eq!(burn_ticks("crimson_planks"), None);
    }

    #[test]
    fn a_furnace_smelts_one_item_per_cook_time_while_fuel_lasts() {
        let items = items();
        let recipes = book(&items);
        let mut furnace = Furnace::new();
        furnace.slots[FURNACE_INPUT] = stack(&items, "minecraft:raw_iron", 2);
        furnace.slots[FURNACE_FUEL] = stack(&items, "minecraft:stick", 1);
        assert!(furnace.tick(&recipes, &items), "it lights up");
        assert_eq!(furnace.burn_left, 100);
        assert_eq!(furnace.burn_total, 100);
        assert!(furnace.slots[FURNACE_FUEL].is_empty());
        for _ in 0..99 {
            assert!(!furnace.tick(&recipes, &items));
        }
        assert_eq!(furnace.cook, 100, "half of the cook time");
        assert!(furnace.lit());
        assert!(furnace.tick(&recipes, &items), "the stick burns out");
        assert!(!furnace.lit());
        assert!(furnace.slots[FURNACE_OUTPUT].is_empty());
        for _ in 0..49 {
            furnace.tick(&recipes, &items);
        }
        assert_eq!(furnace.cook, 0, "the progress drains without fuel");
        assert_eq!(furnace.slots[FURNACE_INPUT].count, 2);
    }

    #[test]
    fn a_full_cook_takes_two_hundred_ticks_and_one_coal_makes_eight() {
        let items = items();
        let recipes = book(&items);
        let mut furnace = Furnace::new();
        furnace.slots[FURNACE_INPUT] = stack(&items, "minecraft:raw_iron", 9);
        furnace.slots[FURNACE_FUEL] = stack(&items, "minecraft:coal", 1);
        for _ in 0..199 {
            furnace.tick(&recipes, &items);
        }
        assert!(furnace.slots[FURNACE_OUTPUT].is_empty());
        furnace.tick(&recipes, &items);
        let ingot = i32::from(items.index("minecraft:iron_ingot").unwrap());
        assert_eq!(furnace.slots[FURNACE_OUTPUT].item_id, ingot);
        assert_eq!(furnace.slots[FURNACE_OUTPUT].count, 1);
        assert_eq!(furnace.slots[FURNACE_INPUT].count, 8);
        for _ in 0..8 * 200 {
            furnace.tick(&recipes, &items);
        }
        assert_eq!(furnace.slots[FURNACE_OUTPUT].count, 8, "1600 burn ticks");
        assert_eq!(furnace.slots[FURNACE_INPUT].count, 1);
        assert!(!furnace.lit());
    }

    #[test]
    fn a_blocked_output_or_a_missing_recipe_keeps_the_furnace_cold() {
        let items = items();
        let recipes = book(&items);
        let mut furnace = Furnace::new();
        furnace.slots[FURNACE_INPUT] = stack(&items, "minecraft:raw_iron", 1);
        furnace.slots[FURNACE_FUEL] = stack(&items, "minecraft:coal", 1);
        furnace.slots[FURNACE_OUTPUT] = stack(&items, "minecraft:dirt", 1);
        assert!(!furnace.tick(&recipes, &items));
        assert_eq!(furnace.slots[FURNACE_FUEL].count, 1, "no fuel is wasted");
        furnace.slots[FURNACE_OUTPUT] = stack(&items, "minecraft:iron_ingot", 64);
        assert!(!furnace.tick(&recipes, &items));
        furnace.slots[FURNACE_OUTPUT] = Slot::empty();
        furnace.slots[FURNACE_INPUT] = stack(&items, "minecraft:dirt", 1);
        assert!(!furnace.tick(&recipes, &items));
        assert_eq!(furnace.slots[FURNACE_FUEL].count, 1);
    }

    #[test]
    fn a_lava_bucket_leaves_a_bucket_behind() {
        let items = items();
        let recipes = book(&items);
        let mut furnace = Furnace::new();
        furnace.slots[FURNACE_INPUT] = stack(&items, "minecraft:oak_log", 1);
        furnace.slots[FURNACE_FUEL] = stack(&items, "minecraft:lava_bucket", 1);
        assert!(furnace.tick(&recipes, &items));
        assert_eq!(furnace.burn_total, 20000);
        assert_eq!(
            furnace.slots[FURNACE_FUEL],
            stack(&items, "minecraft:bucket", 1)
        );
    }

    #[test]
    fn the_properties_report_burn_and_cook_progress() {
        let mut furnace = Furnace::new();
        assert_eq!(furnace.properties(), [0, 0, 0, 200]);
        furnace.burn_left = 20_000;
        furnace.burn_total = 70_000;
        furnace.cook = 12;
        assert_eq!(furnace.properties(), [20_000, i16::MAX, 12, 200]);
    }

    #[test]
    fn block_entities_are_created_for_chests_and_furnaces_only() {
        let mut entities = BlockEntities::default();
        let pos = BlockPos { x: 1, y: 2, z: 3 };
        assert!(entities.ensure(pos, "dirt").is_none());
        assert!(entities.ensure(pos, CHEST).is_some());
        assert_eq!(entities.get(pos).unwrap().slots().len(), CHEST_SLOTS);
        assert!(entities.ensure(pos, FURNACE).is_some());
        assert_eq!(entities.get(pos).unwrap().slots().len(), FURNACE_SLOTS);
        assert_eq!(entities.len(), 1);
        assert!(entities.remove(pos).is_some());
        assert!(entities.is_empty());
    }

    #[test]
    fn properties_read_and_change_through_the_state_name() {
        let blocks = BlockRegistry::from_blocks_report(
            br#"{
            "minecraft:furnace": {"states": [
                {"id": 10, "default": true, "properties": {"facing": "north", "lit": "true"}},
                {"id": 11, "properties": {"facing": "north", "lit": "false"}},
                {"id": 12, "properties": {"facing": "south", "lit": "true"}},
                {"id": 13, "properties": {"facing": "south", "lit": "false"}}
            ]}
        }"#,
        )
        .unwrap();
        assert_eq!(property(&blocks, 11, "lit"), Some("false"));
        assert_eq!(property(&blocks, 11, "facing"), Some("north"));
        assert_eq!(property(&blocks, 11, "part"), None);
        assert_eq!(with_property(&blocks, 11, "lit", "true"), Some(10));
        assert_eq!(with_property(&blocks, 13, "lit", "true"), Some(12));
        assert_eq!(with_property(&blocks, 10, "facing", "south"), Some(12));
        assert_eq!(with_property(&blocks, 10, "part", "head"), None);
    }

    #[test]
    fn block_entities_survive_a_save_and_load() {
        let items = items();
        let mut entities = BlockEntities::default();
        let chest = BlockPos { x: -3, y: 70, z: 9 };
        let furnace_pos = BlockPos { x: 4, y: 70, z: 9 };
        entities.insert(chest, BlockEntity::for_block(CHEST).unwrap());
        entities.insert(furnace_pos, BlockEntity::for_block(FURNACE).unwrap());
        entities.insert(
            BlockPos { x: 0, y: 0, z: 0 },
            BlockEntity::for_block(CHEST).unwrap(),
        );
        entities.get_mut(chest).unwrap().slots_mut()[5] = stack(&items, "minecraft:dirt", 12);
        entities.get_mut(chest).unwrap().slots_mut()[26] = stack(&items, "minecraft:stick", 3);
        if let Some(BlockEntity::Furnace(furnace)) = entities.get_mut(furnace_pos) {
            furnace.slots[FURNACE_INPUT] = stack(&items, "minecraft:raw_iron", 4);
            furnace.burn_left = 700;
            furnace.burn_total = 1600;
            furnace.cook = 33;
        }
        let saved = entities.to_saved(&items);
        assert_eq!(saved.len(), 2, "the empty chest is not kept");
        let restored = BlockEntities::restore(&saved, &items);
        assert_eq!(restored.len(), 2);
        assert_eq!(restored.get(chest), entities.get(chest));
        assert_eq!(restored.get(furnace_pos), entities.get(furnace_pos));
    }

    #[test]
    fn unknown_kinds_and_items_are_left_out_of_a_restore() {
        let items = items();
        let record = |kind: &str, item: &str| SavedBlockEntityV774 {
            position: [1, 2, 3],
            kind: kind.into(),
            slots: vec![SavedSlotV774 {
                slot: 0,
                stack: SavedItemV774 {
                    item: item.into(),
                    count: 2,
                    patch: ItemPatch::default(),
                },
            }],
            ..SavedBlockEntityV774::default()
        };
        assert!(BlockEntities::restore(&[record("hopper", "minecraft:dirt")], &items).is_empty());
        let restored = BlockEntities::restore(&[record("chest", "minecraft:unknown")], &items);
        let entity = restored.get(BlockPos { x: 1, y: 2, z: 3 }).unwrap();
        assert!(entity.slots().iter().all(Slot::is_empty));
    }
}
