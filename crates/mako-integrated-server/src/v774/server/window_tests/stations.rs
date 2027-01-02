//! The windows of work stations against the real 1.21.11 server. Two kinds of proof: [`replay`] sends
//! what the real client sent in recordings of `mako-difftest`, the other tests repeat what
//! `tools/server-probe/stations.py` asked the real server.

mod replay;
mod smithing;
mod stonecutter;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use mako_protocol::v774::configuration::clientbound::{RegistryData, UpdateTags};
use mako_protocol::v774::containers::clientbound::DeclareRecipes;
use mako_protocol::v774::entities::serverbound as ent_sb;
use mako_protocol::v774::hud::SoundHolder;
use mako_protocol::v774::hud::clientbound::{LevelEvent, Sound};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_protocol::v774::slot::DataComponent;
use mako_protocol::v774::slot::clientbound::{ContainerSetData, SetCursorItem};
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_world_v774::{BlockRegistry, ItemRegistry};
use serde_json::{Map, Value, json};

use super::super::super::game_data::{BUILT_IN, EntityIds, GameData};
use super::super::super::recipes::RecipeBook;
use super::super::super::registries::REGISTRY_ENTITY_TYPE;
use super::super::hostile_tests::BLOCKS;
use super::*;

/// Where the station stands, as in the recordings: two blocks in front of the player.
const AT: (i32, i32) = (0, 2);
const FIRST_OWN: usize = 9;
const HOTBAR: usize = 36;
const OFF_HAND: usize = 45;
const OUTSIDE: i16 = -999;

const STATIONS: &[u8] = br#"{
    "minecraft:stonecutter": {"states": [
        {"id": 200, "default": true, "properties": {"facing": "north"}},
        {"id": 201, "properties": {"facing": "south"}}]},
    "minecraft:smithing_table": {"states": [{"id": 202, "default": true}]},
    "minecraft:grindstone": {"states": [
        {"id": 203, "default": true, "properties": {"face": "floor", "facing": "north"}},
        {"id": 204, "properties": {"face": "wall", "facing": "south"}}]},
    "minecraft:loom": {"states": [
        {"id": 205, "default": true, "properties": {"facing": "north"}},
        {"id": 206, "properties": {"facing": "south"}}]},
    "minecraft:cartography_table": {"states": [{"id": 207, "default": true}]},
    "minecraft:dispenser": {"states": [
        {"id": 210, "default": true, "properties": {"facing": "north", "triggered": "false"}},
        {"id": 211, "properties": {"facing": "up", "triggered": "false"}}]},
    "minecraft:dropper": {"states": [
        {"id": 212, "default": true, "properties": {"facing": "north", "triggered": "false"}}]},
    "minecraft:crafter": {"states": [
        {"id": 213, "default": true, "properties": {"crafting": "false", "orientation": "north_up", "triggered": "false"}},
        {"id": 214, "properties": {"crafting": "false", "orientation": "north_up", "triggered": "true"}}]},
    "minecraft:brewing_stand": {"states": [
        {"id": 220, "properties": {"has_bottle_0": "true", "has_bottle_1": "true", "has_bottle_2": "true"}},
        {"id": 221, "properties": {"has_bottle_0": "true", "has_bottle_1": "true", "has_bottle_2": "false"}},
        {"id": 222, "properties": {"has_bottle_0": "true", "has_bottle_1": "false", "has_bottle_2": "true"}},
        {"id": 223, "properties": {"has_bottle_0": "true", "has_bottle_1": "false", "has_bottle_2": "false"}},
        {"id": 224, "properties": {"has_bottle_0": "false", "has_bottle_1": "true", "has_bottle_2": "true"}},
        {"id": 225, "properties": {"has_bottle_0": "false", "has_bottle_1": "true", "has_bottle_2": "false"}},
        {"id": 226, "properties": {"has_bottle_0": "false", "has_bottle_1": "false", "has_bottle_2": "true"}},
        {"id": 227, "default": true, "properties": {"has_bottle_0": "false", "has_bottle_1": "false", "has_bottle_2": "false"}}]}
}"#;
/// From the other blocks of these tests.
const CRAFTING_TABLE: u32 = 88;
const SINGLE_CHEST: u32 = 90;
const STONECUTTER: u32 = 200;
const SMITHING: u32 = 202;
const GRINDSTONE: u32 = 203;
const LOOM: u32 = 205;
const CARTOGRAPHY: u32 = 207;

/// Files as the jar has them, in an order that is not the game's: the stonecutter lists its cuts by
/// the names of the files.
const RECIPES: [(&str, &str); 12] = [
    (
        "stone_brick_stairs_from_stone_stonecutting",
        r#"{"type":"minecraft:stonecutting","ingredient":"minecraft:stone","result":{"id":"minecraft:stone_brick_stairs","count":1}}"#,
    ),
    (
        "stone_brick_slab_from_stone_stonecutting",
        r#"{"type":"minecraft:stonecutting","ingredient":"minecraft:stone","result":{"id":"minecraft:stone_brick_slab","count":2}}"#,
    ),
    (
        "chiseled_stone_bricks_stone_from_stonecutting",
        r#"{"type":"minecraft:stonecutting","ingredient":"minecraft:stone","result":{"id":"minecraft:chiseled_stone_bricks","count":1}}"#,
    ),
    (
        "stone_slab_from_stone_stonecutting",
        r#"{"type":"minecraft:stonecutting","ingredient":"minecraft:stone","result":{"id":"minecraft:stone_slab","count":2}}"#,
    ),
    (
        "copper_grate_from_copper_block_stonecutting",
        r#"{"type":"minecraft:stonecutting","ingredient":"minecraft:copper_block","result":{"id":"minecraft:copper_grate","count":4}}"#,
    ),
    (
        "chiseled_copper_from_copper_block_stonecutting",
        r#"{"type":"minecraft:stonecutting","ingredient":"minecraft:copper_block","result":{"id":"minecraft:chiseled_copper","count":4}}"#,
    ),
    (
        "andesite_slab_from_andesite_stonecutting",
        r#"{"type":"minecraft:stonecutting","ingredient":"minecraft:andesite","result":{"id":"minecraft:andesite_slab","count":2}}"#,
    ),
    (
        "netherite_sword_smithing",
        r##"{"type":"minecraft:smithing_transform","addition":"#minecraft:netherite_tool_materials","base":"minecraft:diamond_sword","result":{"id":"minecraft:netherite_sword"},"template":"minecraft:netherite_upgrade_smithing_template"}"##,
    ),
    (
        "netherite_chestplate_smithing",
        r##"{"type":"minecraft:smithing_transform","addition":"#minecraft:netherite_tool_materials","base":"minecraft:diamond_chestplate","result":{"id":"minecraft:netherite_chestplate"},"template":"minecraft:netherite_upgrade_smithing_template"}"##,
    ),
    (
        "coast_armor_trim_smithing_template_smithing_trim",
        r##"{"type":"minecraft:smithing_trim","addition":"#minecraft:trim_materials","base":"#minecraft:trimmable_armor","pattern":"minecraft:coast","template":"minecraft:coast_armor_trim_smithing_template"}"##,
    ),
    (
        "oak_button",
        r#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:oak_planks"],"result":{"id":"minecraft:oak_button","count":1}}"#,
    ),
    (
        "stone_button",
        r#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:stone"],"result":{"id":"minecraft:stone_button","count":1}}"#,
    ),
];

/// What the items of the scenes say about themselves in the game's items report.
fn components() -> Value {
    json!({
        "minecraft:iron_sword": {"minecraft:max_damage": 250},
        "minecraft:diamond_sword": {"minecraft:max_damage": 1561},
        "minecraft:netherite_sword": {"minecraft:max_damage": 2031},
        "minecraft:diamond_chestplate": {"minecraft:max_damage": 528},
        "minecraft:netherite_chestplate": {"minecraft:max_damage": 592},
        "minecraft:iron_boots": {"minecraft:max_damage": 195},
        "minecraft:iron_helmet": {"minecraft:max_damage": 165},
        "minecraft:gold_ingot": {"minecraft:provides_trim_material": "minecraft:gold"},
        "minecraft:iron_ingot": {"minecraft:provides_trim_material": "minecraft:iron"},
        "minecraft:netherite_ingot": {"minecraft:provides_trim_material": "minecraft:netherite"}
    })
}

fn difftest(path: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../mako-difftest");
    fs::read_to_string(root.join(path)).unwrap()
}

fn recording(path: &str) -> Value {
    serde_json::from_str(&difftest(path)).unwrap()
}

fn from_hex(text: &str) -> Vec<u8> {
    let digits = text.trim().as_bytes().chunks(2);
    digits
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn short(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// The registries and the tags of items, enchantments and banner patterns as the real host sends
/// them, in the shape of the jar's files.
fn game_data(items: &[String]) -> GameData {
    let join = recording("traces/1.21.11-sound/join.json");
    let mut names: HashMap<String, Vec<String>> = HashMap::new();
    for packet in join["traffic"].as_array().unwrap() {
        if packet["name"] == "minecraft:registry_data" {
            let wire = from_hex(packet["wire"].as_str().unwrap());
            let sent = RegistryData::decode_body(&mut Cursor::new(wire)).unwrap();
            let entries = sent.registry.entries.into_iter().map(|entry| entry.id);
            names.insert(sent.registry.id, entries.collect());
        }
    }
    let paths: Vec<String> = names
        .iter()
        .flat_map(|(registry, entries)| {
            let file =
                |name: &String| format!("data/minecraft/{}/{}.json", short(registry), short(name));
            entries.iter().map(file).collect::<Vec<_>>()
        })
        .collect();
    names.insert("minecraft:item".into(), items.to_vec());
    let sent = from_hex(&difftest("fixtures/update-tags-1211.hex"));
    let sent = UpdateTags::decode_body(&mut Cursor::new(sent)).unwrap();
    let mut files = HashMap::new();
    for of in sent.registries {
        if ![
            "minecraft:item",
            "minecraft:enchantment",
            "minecraft:banner_pattern",
        ]
        .contains(&of.registry.as_str())
        {
            continue;
        }
        let known = &names[&of.registry];
        for tag in of.tags {
            let members: Vec<&String> = tag.entries.iter().map(|&id| &known[id as usize]).collect();
            files.insert(
                format!(
                    "data/minecraft/tags/{}/{}.json",
                    short(&of.registry),
                    short(&tag.name)
                ),
                serde_json::to_vec(&json!({ "values": members })).unwrap(),
            );
        }
    }
    for (name, base, per_level) in ENCHANTMENT_COSTS {
        let cost = json!({"min_cost": {"base": base, "per_level_above_first": per_level}});
        files.insert(
            format!("data/minecraft/enchantment/{name}.json"),
            serde_json::to_vec(&cost).unwrap(),
        );
    }
    let built_in = BUILT_IN.map(|registry| match registry {
        "minecraft:item" => items.to_vec(),
        REGISTRY_ENTITY_TYPE => EntityIds::own_names().map(str::to_owned).collect(),
        _ => vec!["minecraft:one".to_owned()],
    });
    GameData::read(&paths, &files, &built_in).unwrap()
}

/// `min_cost` of the enchantments in the tests, from the jar's `data/minecraft/enchantment`.
const ENCHANTMENT_COSTS: [(&str, i32, i32); 3] = [
    ("sharpness", 1, 11),
    ("looting", 15, 9),
    ("vanishing_curse", 25, 0),
];

fn station_config() -> ServerConfig {
    let mut blocks: Map<String, Value> = serde_json::from_slice(BLOCKS).unwrap();
    blocks.extend(serde_json::from_slice::<Map<String, Value>>(STATIONS).unwrap());
    let blocks = serde_json::to_vec(&blocks).unwrap();
    let blocks = BlockRegistry::from_blocks_report(&blocks).unwrap();

    let extra = components();
    let list = recording("traces/1.21.11-crafting/items.json");
    let mut names = Vec::new();
    let listing = list.as_array().unwrap().iter().map(|entry| {
        let name = entry["name"].as_str().unwrap().to_owned();
        names.push(name.clone());
        let mut components = extra[&name].as_object().cloned().unwrap_or_default();
        if let Some(slot) = entry["equip"].as_str() {
            components.insert("minecraft:equippable".into(), json!({ "slot": slot }));
        }
        (name, entry["max"].as_i64().unwrap() as i32, components)
    });
    let items = ItemRegistry::from_listing(listing.collect::<Vec<_>>());

    let files = RECIPES.map(|(name, text)| (format!("minecraft:{name}"), text.as_bytes().to_vec()));
    let tags = json!({
        "minecraft:netherite_tool_materials": ["minecraft:netherite_ingot"],
        "minecraft:trim_materials": ["minecraft:gold_ingot", "minecraft:iron_ingot", "minecraft:netherite_ingot"],
        "minecraft:trimmable_armor": ["minecraft:iron_boots", "minecraft:iron_helmet", "minecraft:diamond_chestplate"]
    });
    let recipes = RecipeBook::load_with_unlocks(&items, &files, &[], &mut |tag| {
        let values = tags.get(tag)?;
        serde_json::to_vec(&json!({ "values": values })).ok()
    });
    ServerConfig {
        recipes: Arc::new(recipes),
        data: Some(Arc::new(game_data(&names))),
        items: Arc::new(items),
        blocks: Arc::new(blocks),
        ..config()
    }
}

/// What the server told the player, but for the slots, which [`Seat`] keeps.
#[derive(Debug, Clone, PartialEq)]
enum Told {
    Open(i32, Nbt),
    Content,
    Slot(i16),
    Number(i16, i16),
    Close(i32),
    Sound {
        name: String,
        category: i32,
        at: [i32; 3],
        volume: f32,
        pitch: f32,
    },
    Event(i32, BlockPos),
}

/// A player in front of a station, who sees only what the server sends.
struct Seat {
    server: Server,
    window: i32,
    state: i32,
    slots: Vec<Slot>,
    cursor: Slot,
    numbers: BTreeMap<i16, i16>,
    told: Vec<Told>,
    recipes: Option<DeclareRecipes>,
}

impl Seat {
    fn at(block: u32) -> Self {
        let mut server = Server::new(station_config());
        let (x, z) = AT;
        assert!(server.state.world.set_block(x, server.y, z, block));
        let mut seat = Self {
            server,
            window: 0,
            state: 0,
            slots: Vec::new(),
            cursor: Slot::empty(),
            numbers: BTreeMap::new(),
            told: Vec::new(),
            recipes: None,
        };
        seat.order(&format!("tp @s 0.5 {} 0.5", seat.server.y));
        seat.order("clear @s");
        seat
    }

    fn read(&mut self) {
        let payloads: Vec<Vec<u8>> = self.server.owner.try_iter().collect();
        for payload in payloads {
            if let Ok(open) = OpenScreen::decode(&payload) {
                self.window = open.container_id;
                self.numbers.clear();
                self.told.push(Told::Open(open.kind, open.title));
            } else if let Ok(content) = ContainerSetContent::decode(&payload) {
                if content.container_id == self.window {
                    self.state = content.state_id;
                    self.slots = content.items;
                    self.told.push(Told::Content);
                }
                self.cursor = content.carried_item;
            } else if let Ok(slot) = ContainerSetSlot::decode(&payload) {
                if slot.container_id == self.window {
                    self.state = slot.state_id;
                    self.slots[slot.slot as usize] = slot.item;
                    self.told.push(Told::Slot(slot.slot));
                }
            } else if let Ok(cursor) = SetCursorItem::decode(&payload) {
                self.cursor = cursor.item;
            } else if let Ok(number) = ContainerSetData::decode(&payload) {
                assert_eq!(number.container_id, self.window);
                self.numbers.insert(number.property, number.value);
                self.told.push(Told::Number(number.property, number.value));
            } else if let Ok(closed) = CloseContainer::decode(&payload) {
                self.window = 0;
                self.told.push(Told::Close(closed.container_id));
            } else if let Ok(sound) = Sound::decode(&payload) {
                let name = match sound.sound {
                    SoundHolder::Registry(id) => id.to_string(),
                    SoundHolder::Direct(sound) => sound.name,
                };
                self.told.push(Told::Sound {
                    name,
                    category: sound.source,
                    at: [sound.x, sound.y, sound.z],
                    volume: sound.volume,
                    pitch: sound.pitch,
                });
            } else if let Ok(recipes) = DeclareRecipes::decode(&payload) {
                self.recipes = Some(recipes);
            } else if let Ok(event) = LevelEvent::decode(&payload) {
                self.told.push(Told::Event(event.event, event.location));
            }
        }
    }

    fn send(&mut self, packet: &impl Packet) {
        self.server.send(OWNER, packet);
        self.read();
    }

    fn order(&mut self, line: &str) {
        self.send(&command(line));
    }

    fn id(&self, item: &str) -> i32 {
        i32::from(self.server.state.config.items.index(item).unwrap())
    }

    fn stack(&self, item: &str, count: i32) -> Slot {
        Slot {
            count,
            item_id: self.id(&format!("minecraft:{item}")),
            ..Slot::empty()
        }
    }

    fn with(&self, item: &str, count: i32, added: Vec<DataComponent>) -> Slot {
        Slot {
            added,
            ..self.stack(item, count)
        }
    }

    /// Puts stacks into slots of the player's own menu.
    fn give(&mut self, stacks: impl IntoIterator<Item = (usize, Slot)>) {
        self.order("gamemode creative @s");
        for (slot, item) in stacks {
            let slot = slot as i16;
            self.send(&SetCreativeModeSlot { slot, item });
        }
        self.order("gamemode survival @s");
    }

    fn open(&mut self) {
        let before = self.window;
        let (x, z) = AT;
        self.told.clear();
        self.send(&use_on(x, self.server.y, z));
        assert_ne!(self.window, before, "no window opened");
    }

    fn click_as(&mut self, click: ent_sb::ContainerClick) {
        self.send(&ent_sb::ContainerClick {
            container_id: self.window,
            state_id: self.state,
            ..click
        });
    }

    fn click(&mut self, slot: i16, button: i8, mode: i32) {
        self.click_as(ent_sb::ContainerClick {
            container_id: 0,
            state_id: 0,
            slot,
            button,
            mode,
            changed_slots: Vec::new(),
            cursor: None,
        });
    }

    fn button(&mut self, button: i8) {
        let container_id = self.window;
        self.send(&play_sb::ContainerButtonClick {
            container_id,
            button,
        });
    }

    fn close(&mut self) {
        let container_id = std::mem::take(&mut self.window);
        self.send(&ent_sb::CloseContainer { container_id });
    }

    /// Asks for everything the server holds: a click with an old state number is answered with the
    /// whole window. It names no slot, so it does nothing even if it is played.
    fn ask(&mut self) {
        let told = std::mem::take(&mut self.told);
        self.send(&ent_sb::ContainerClick {
            container_id: self.window,
            state_id: -1,
            slot: -1,
            button: LEFT,
            mode: MODE_PICKUP,
            changed_slots: Vec::new(),
            cursor: None,
        });
        assert!(
            self.told.contains(&Told::Content),
            "window {} is not answered",
            self.window
        );
        self.told = told;
    }

    /// Item and count of every stack on the ground.
    fn on_the_ground(&self) -> Vec<(String, i64)> {
        let state = &self.server.state;
        let saved = state.items.to_saved(&state.config.items);
        let mut stacks: Vec<_> = saved
            .into_iter()
            .map(|item| (item.stack.item, item.stack.count))
            .collect();
        stacks.sort_unstable();
        stacks
    }
}

/// One block per kind of window, with the menu's number, the key of its title, how many slots it has
/// before the player's and the numbers it starts with (answers of the real server, scene `open`).
const WINDOWS: [(u32, i32, &str, usize, usize); 5] = [
    (STONECUTTER, 24, "container.stonecutter", 2, 1),
    (SMITHING, 21, "container.upgrade", 4, 1),
    (GRINDSTONE, 15, "container.grindstone_title", 3, 0),
    (LOOM, 18, "container.loom", 4, 1),
    (CARTOGRAPHY, 23, "container.cartography_table", 3, 0),
];

/// What goes into the inputs of a station, from the first slot on.
fn filling(seat: &Seat, block: u32) -> Vec<Slot> {
    let worn = |uses| seat.with("iron_sword", 1, vec![DataComponent::Damage(uses)]);
    match block {
        STONECUTTER => vec![seat.stack("stone", 5)],
        SMITHING => vec![
            seat.stack("netherite_upgrade_smithing_template", 2),
            seat.stack("diamond_sword", 1),
            seat.stack("netherite_ingot", 3),
        ],
        GRINDSTONE => vec![worn(40), worn(50)],
        LOOM => vec![
            seat.stack("white_banner", 3),
            seat.stack("red_dye", 4),
            seat.stack("creeper_banner_pattern", 1),
        ],
        _ => vec![
            seat.with("filled_map", 1, vec![DataComponent::MapId(0)]),
            seat.stack("paper", 5),
        ],
    }
}

/// The station with its inputs in it and nine diamonds on the cursor.
fn filled(block: u32, own: usize) -> (Seat, Vec<Slot>) {
    let mut seat = Seat::at(block);
    let stacks = filling(&seat, block);
    let diamonds = seat.stack("diamond", 9);
    let in_hotbar = (HOTBAR..).zip(stacks.iter().cloned());
    seat.give(in_hotbar.chain([(HOTBAR + 7, diamonds.clone())]));
    seat.open();
    let hotbar = own + 27;
    for slot in 0..stacks.len() {
        seat.click((hotbar + slot) as i16, LEFT, MODE_PICKUP);
        seat.click(slot as i16, LEFT, MODE_PICKUP);
    }
    seat.click((hotbar + 7) as i16, LEFT, MODE_PICKUP);
    seat.ask();
    assert_eq!(seat.slots[..stacks.len()], stacks, "{block} is filled");
    assert_eq!(seat.cursor, diamonds);
    // The cursor comes back first.
    let back = std::iter::once(diamonds).chain(stacks).collect();
    (seat, back)
}

fn hotbar_of(seat: &mut Seat) -> Vec<Slot> {
    assert_eq!(seat.window, 0, "the window is shut");
    seat.ask();
    assert!(seat.cursor.is_empty());
    let carried = seat.slots[HOTBAR..HOTBAR + 9].iter();
    carried.filter(|slot| !slot.is_empty()).cloned().collect()
}

mod keeping;

mod windows {
    use super::*;

    #[test]
    fn a_station_opens_like_the_real_one() {
        let table = (CRAFTING_TABLE, 12, "container.crafting", 10, 0);
        for (block, kind, title, own, numbers) in WINDOWS.into_iter().chain([table]) {
            let mut seat = Seat::at(block);
            let stone = seat.stack("stone", 3);
            seat.give([(HOTBAR, stone.clone())]);
            seat.open();
            let title = Nbt::Compound(vec![("translate".into(), Nbt::String(title.into()))]);
            let mut told = vec![Told::Open(kind, title), Told::Content];
            told.extend((0..numbers as i16).map(|index| Told::Number(index, 0)));
            assert_eq!(seat.told, told, "{block}");
            assert_eq!(seat.state, 1);
            assert_eq!(seat.slots.len(), own + 36);
            assert_eq!(seat.slots[own + 27], stone);
            let others = seat.slots.iter().filter(|slot| !slot.is_empty()).count();
            assert_eq!(others, 1, "nothing was placed or taken");
        }
    }

    #[test]
    fn what_lies_in_a_station_comes_back() {
        for (block, _, _, own, _) in WINDOWS {
            let (mut seat, back) = filled(block, own);
            seat.close();
            assert_eq!(hotbar_of(&mut seat), back, "{block}");
            assert!(seat.on_the_ground().is_empty());
        }
    }

    /// One slot is free: the stack of the cursor takes it, the others fall.
    #[test]
    fn what_finds_no_room_is_thrown() {
        for (block, _, _, own, _) in WINDOWS {
            let (mut seat, back) = filled(block, own);
            let dirt = seat.stack("dirt", 64);
            seat.give((FIRST_OWN + 1..OFF_HAND).map(|slot| (slot, dirt.clone())));
            seat.close();
            seat.ask();
            assert_eq!(seat.slots[FIRST_OWN], back[0], "{block}");
            let name = |slot: &Slot| {
                let item = seat.server.state.config.items.name(slot.item_id as u16);
                (item.unwrap().to_owned(), i64::from(slot.count))
            };
            let mut rest: Vec<_> = back[1..].iter().map(name).collect();
            rest.sort_unstable();
            assert_eq!(seat.on_the_ground(), rest, "{block}");
        }
    }

    #[test]
    fn a_station_shuts_when_its_block_goes_away() {
        let (x, z) = AT;
        for (block, _, _, own, _) in WINDOWS {
            for instead in ["air", "stone"] {
                let (mut seat, back) = filled(block, own);
                let window = seat.window;
                seat.told.clear();
                seat.order(&format!("setblock {x} {} {z} {instead}", seat.server.y));
                assert_eq!(seat.told[0], Told::Close(window), "{block} to {instead}");
                assert_eq!(hotbar_of(&mut seat), back, "{block} to {instead}");
            }
        }
        // Turned only, it is still the same station.
        for (block, turned) in [(STONECUTTER, 201), (GRINDSTONE, 204), (LOOM, 206)] {
            let own = WINDOWS.iter().find(|window| window.0 == block).unwrap().3;
            let (mut seat, _) = filled(block, own);
            let (window, y) = (seat.window, seat.server.y);
            drop(seat.server.state.set_block(BlockPos { x, y, z }, turned));
            seat.read();
            seat.ask();
            assert_eq!(seat.window, window);
            assert!(!seat.slots[0].is_empty() && !seat.cursor.is_empty());
        }
    }

    #[test]
    fn a_crafting_table_shuts_when_it_goes_away() {
        let mut seat = Seat::at(CRAFTING_TABLE);
        let planks = seat.stack("oak_planks", 7);
        seat.give([(HOTBAR, planks.clone())]);
        seat.open();
        let window = seat.window;
        seat.click(37, LEFT, MODE_PICKUP);
        seat.click(1, LEFT, MODE_PICKUP);
        seat.told.clear();
        let (x, z) = AT;
        seat.order(&format!("setblock {x} {} {z} air", seat.server.y));
        assert_eq!(seat.told[0], Told::Close(window));
        assert_eq!(hotbar_of(&mut seat), [planks]);
    }

    /// The eye is 0.62 above the block: 8.45 blocks beside it is still in reach, 8.5 is not (the real
    /// server shuts it at 8.48).
    #[test]
    fn a_station_shuts_when_the_player_goes_away() {
        let (x, z) = AT;
        for (block, _, _, own, _) in WINDOWS {
            let (mut seat, back) = filled(block, own);
            let window = seat.window;
            for (off, shut) in [(8.45, false), (8.5, true)] {
                seat.told.clear();
                let away = f64::from(z) + 1.0 + off;
                seat.order(&format!("tp @s {x}.5 {} {away}", seat.server.y));
                seat.server.state.tick();
                seat.read();
                assert_eq!(
                    seat.told.contains(&Told::Close(window)),
                    shut,
                    "{block} at {off}"
                );
            }
            assert_eq!(hotbar_of(&mut seat), back, "{block}");
        }
    }

    /// The window that was open is shut first, then the new one comes, with what lay in the first.
    #[test]
    fn another_window_over_a_station_takes_its_place() {
        let (x, z) = AT;
        for (block, kind, _, own, _) in WINDOWS {
            let (mut seat, back) = filled(block, own);
            let window = seat.window;
            seat.told.clear();
            seat.send(&use_on(x, seat.server.y, z));
            let place = |wanted: &dyn Fn(&Told) -> bool| seat.told.iter().position(wanted);
            let shut = place(&|told| *told == Told::Close(window));
            let open = place(&|told| matches!(told, Told::Open(new, _) if *new == kind));
            assert!(shut.is_some() && shut < open, "{block}: {:?}", seat.told);
            assert_eq!(seat.window, window + 1);
            assert!(seat.slots[..own].iter().all(Slot::is_empty));
            assert_eq!(seat.slots[own + 27..own + 27 + back.len()], back);
        }
    }

    /// An old state number only means that the client is told everything once more.
    #[test]
    fn a_click_with_an_old_number_is_played() {
        let windows = WINDOWS.map(|(block, _, _, own, _)| (block, 0, own + 27));
        // In the crafting table and the chest the slot for the click is not the first.
        for (block, slot, hotbar) in windows
            .into_iter()
            .chain([(CRAFTING_TABLE, 1, 37), (SINGLE_CHEST, 0, 54)])
        {
            let mut seat = Seat::at(block);
            let mut stack = seat.stack("oak_planks", 7);
            if block != CRAFTING_TABLE && block != SINGLE_CHEST {
                stack = filling(&seat, block).swap_remove(0);
            }
            seat.give([(HOTBAR, stack.clone())]);
            seat.open();
            seat.click(hotbar as i16, LEFT, MODE_PICKUP);
            seat.click(slot, LEFT, MODE_PICKUP);
            seat.told.clear();
            let (container_id, state_id) = (seat.window, seat.state - 1);
            seat.send(&ent_sb::ContainerClick {
                container_id,
                state_id,
                slot,
                button: LEFT,
                mode: MODE_PICKUP,
                changed_slots: Vec::new(),
                cursor: None,
            });
            assert!(seat.told.contains(&Told::Content), "{block}");
            assert_eq!(seat.cursor, stack, "{block}");
            assert!(seat.slots[slot as usize].is_empty(), "{block}");
        }
    }

    /// One counter for all windows of a player, from 1 to 100 and again from 1.
    #[test]
    fn windows_are_counted_together() {
        let mut seat = Seat::at(STONECUTTER);
        let (y, mut before) = (seat.server.y, 0);
        seat.order(&format!("tp @s 3.5 {y} 0.5"));
        for _ in 0..40 {
            // The station, the table and the chest.
            for x in [0, 6, 2] {
                seat.send(&use_on(x, y, 2));
                assert_eq!(seat.window, before % 100 + 1);
                before = seat.window;
                seat.close();
            }
        }
    }
}
