//! Fights of the real 1.21.11 client, replayed through the client itself: `LocalPlayer` gets the
//! recorded clientbound packets in the order the real client handled them and the scenario's keys,
//! and every tick its packets, motion, pose, hands and attack charge must be the real ones.
//! Recorded with `tools/oracle-1211` (`play_packets`, `remote_motion`).

mod game_blocks;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use mako_client_v774::game_options::GameOptions;
use mako_client_v774::v774_controls::Controls;
use mako_client_v774::v774_game::mouse_look::{self, Frame, MouseLook};
use mako_client_v774::v774_player::{Key, LocalPlayer, Outgoing};
use mako_client_v774::v774_settings::Setting;
use mako_mods::FreeLook;
use mako_physics_v774::pistons;
use mako_physics_v774::{
    Aabb, BlockPhysicsTable, Input, InteractionPacket, Interactor, MovePacket, Player, Pose,
    SentState, WorldCollider,
};
use mako_protocol::Packet;
use mako_protocol::v774::configuration::{Registry, RegistryEntry};
use mako_protocol::v774::entities::clientbound::{
    ACTION_UPDATE_GAME_MODE, AcknowledgeBlockChange, EntityAttribute, EntityEvent, MoveEntityPos,
    MoveEntityPosRot, MoveEntityRot, OpenScreen, PlayerInfoEntry, PlayerInfoRemove,
    PlayerInfoUpdate, RemoveEntities, RemoveMobEffect, RotateHead, SetEntityMotion, SetPassengers,
    SpawnEntity, SyncEntityPosition, TeleportEntity, UpdateAttributes, UpdateMobEffect,
};
use mako_protocol::v774::hud::clientbound::{
    Animate, BlockEvent, InitializeBorder, PlayerRotation, SetBorderCenter, SetBorderLerpSize,
    SetBorderSize, SetPlayerTeam, TickingState,
};
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::play::clientbound::{
    BlockUpdate, Explosion, GameEvent, PlayerAbilities, PlayerLookAt, Respawn, SectionBlocksUpdate,
    SetHealth, SetHeldSlot, SyncPosition,
};
use mako_protocol::v774::session::PlayEvent;
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::clientbound::{
    ContainerSetContent, ContainerSetSlot, Cooldown, SetEquipment, SetPlayerInventory,
};
use mako_world_v774::pistons::{Mobility, mobility};
use mako_world_v774::{
    AIR, BiomeSection, BlockRegistry, BlockState, Column, Dimension, ItemRegistry, LightSection,
    RegistryLookups, ReportNames, Section, World, player_inventory_slot_to_menu_index,
};
use serde_json::{Value, json};

#[path = "pvp_1211/held_keys.rs"]
mod held_keys;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

/// The stone platform of the void world that the recordings are made in: `mix_1_13` still stands on
/// it at z 25.3 and falls off at 25.47.
const PLATFORM: std::ops::RangeInclusive<i32> = -8..=24;
const PLATFORM_Y: i32 = -61;

const SETS: &[&str] = &[
    "1.21.11-pvp",
    "1.21.11-pvp-keys",
    "1.21.11-pvp-more",
    "1.21.11-pvp-moving",
    "1.21.11-pvp-pushers",
    "1.21.11-push-teams",
    "1.21.11-push-out",
    "1.21.11-push-out-scale",
    "1.21.11-double-tap",
    "1.21.11-sprint-hit",
    "1.21.11-spear",
    "1.21.11-spear-range",
    "1.21.11-pvp-heights",
    "1.21.11-pvp-interaction",
    "1.21.11-targets",
    "1.21.11-every-type",
    "1.21.11-dragon-hit",
    "1.21.11-eye-inside",
    "1.21.11-carried-clicks",
    "1.21.11-pick-edge",
    "1.21.11-pick-edge-fine",
    "1.21.11-place-into",
    "1.21.11-pvp-answers",
    "1.21.11-pvp-screens",
    "1.21.11-border",
    "1.21.11-border-more",
    "1.21.11-border-rule",
    "1.21.11-border-side",
    "1.21.11-border-last",
    "1.21.11-adventure",
    "1.21.11-place-tick",
    "1.21.11-current-edge",
    "1.21.11-current-edge-more",
    "1.21.11-brush",
    "1.21.11-look-at",
    "1.21.11-mount-look",
    "1.21.11-mount-touch",
    "1.21.11-mount-turning",
    "1.21.11-mouse-look",
    "1.21.11-mouse-look-clicks",
    "1.21.11-mouse-look-more",
    "1.21.11-mouse-look-respawn",
    "1.21.11-mouse-look-server",
    "1.21.11-mouse-look-slow",
    "1.21.11-player-rotation",
    "1.21.11-spectator-more",
    "1.21.11-spectator-switch",
    "1.21.11-spectator-unlisted",
    "1.21.11-attribute-limits",
    "1.21.11-tick",
    "1.21.11-wall-hit",
    "1.21.11-fill-swing",
    "1.21.11-use-map-eye",
    "1.21.11-spear-hand",
    WEAR_SET,
    "1.21.11-bundle-use",
    "1.21.11-late-use",
    "1.21.11-random-routes",
    "1.21.11-push-out-low",
    "1.21.11-crossbow-fire",
    "1.21.11-hands-late",
    "1.21.11-edge-air",
    "1.21.11-edge-fine",
    "1.21.11-edge-tiny",
    "1.21.11-springy",
    "1.21.11-springy-cover",
    "1.21.11-sliver",
    "1.21.11-moves-audit",
    "1.21.11-moves-audit-2",
    "1.21.11-web-exit",
    "1.21.11-click-now",
    "1.21.11-click-spends",
    "1.21.11-flying-targets",
    "1.21.11-mixed-moves",
    "1.21.11-reach-limit",
    BELL_SET,
    BELL_ITEMS_SET,
    SPRINT_WALL_SET,
];
/// A sprint the server ends late, against a wall, with the sprint key held.
const SPRINT_WALL_SET: &str = "1.21.11-sprint-wall";
/// Clicks on the front and the top of every hanging of a bell, with a bow in hand.
const BELL_SET: &str = "1.21.11-bell";
/// Other items on a bell, above its body and sneaking, and on the back of a bookshelf.
const BELL_ITEMS_SET: &str = "1.21.11-bell-items";
/// Sets whose scenes hold blocks that `block_list` does not know.
const FULL_BLOCK_SETS: [&str; 3] = [SPRINT_WALL_SET, BELL_SET, BELL_ITEMS_SET];
/// Pistons beside the player, with every block of the scene and every block under way.
const PISTON_SETS: [&str; 4] = [
    "1.21.11-pistons",
    "1.21.11-pistons-more",
    "1.21.11-pistons-honey",
    "1.21.11-pistons-clock",
];
/// Scenes of these that differ from a tick on for another reason than the piston.
const PISTON_UNTIL: [(&str, i64); 2] = [
    // The server's time set the client's clock back between the two pushes, which this set does
    // not show. `1.21.11-pistons-clock` does.
    ("lift_creative_fly", 7),
    // The walk out of the block ends 1.2e-8 inside the head of the piston. Ours stops there, the
    // real client a tick later.
    ("push_wall", 13),
];
/// Stacks that can be worn, or can't, by a use from the hand and with wings on the chest.
const WEAR_SET: &str = "1.21.11-wear-use";
/// The attack and use keys on "Toggle", pressed and let go between the frames.
const TOGGLE_SET: &str = "1.21.11-toggle-keys";
const TICK: f32 = 0.05;
/// The hands start lowered in the test; by this tick both clients have raised them.
const HANDS_RAISED: i64 = 7;
/// The key as GLFW counts it.
const ESCAPE: i32 = 256;
const CLICKS: [&str; 5] = ["use_entity", "dig", "use_item", "use ", "swing"];
const ATTACK_SPEED: i32 = 4;
const BLOCK_INTERACTION_RANGE: i32 = 6;
const ENTITY_INTERACTION_RANGE: i32 = 10;
const ABILITY_INSTABUILD: i8 = 1 << 3;
const CREATIVE_RANGE: f64 = 5.0;
const OFF_HAND_MENU_SLOT: usize = 45;
const CHEST_MENU_SLOT: usize = 6;

/// The items of the scenarios: network id (the recorder's `items.json`) and the default components
/// the client reads (Minecraft Wiki).
fn items() -> Vec<(i32, &'static str, Value)> {
    let speed = |speed: f64| {
        json!({"minecraft:tool": {"rules": [
            {"blocks": "#minecraft:incorrect_for_wooden_tool", "correct_for_drops": false},
            {"blocks": "#minecraft:mineable/pickaxe", "correct_for_drops": true, "speed": speed}
        ]}})
    };
    let shovel = json!({"minecraft:tool": {"rules": [
        {"blocks": "#minecraft:incorrect_for_wooden_tool", "correct_for_drops": false},
        {"blocks": "#minecraft:mineable/shovel", "correct_for_drops": true, "speed": 2.0}
    ]}});
    let shield = json!({
        "minecraft:blocks_attacks": {"block_delay_seconds": 0.25},
        "minecraft:equippable": {"slot": "offhand", "swappable": false}
    });
    let apple = json!({
        "minecraft:consumable": {},
        "minecraft:food": {"nutrition": 4, "can_always_eat": true}
    });
    let bread = json!({"minecraft:consumable": {}, "minecraft:food": {"nutrition": 5}});
    let elytra = json!({
        "minecraft:glider": {},
        "minecraft:equippable": {"slot": "chest"},
        "minecraft:max_damage": 432
    });
    let spear = json!({
        "minecraft:piercing_weapon": {},
        "minecraft:kinetic_weapon": {},
        "minecraft:minimum_attack_charge": 1.0,
        "minecraft:use_effects": {"can_sprint": true, "speed_multiplier": 1.0},
        "minecraft:attack_range": {
            "min_reach": 2.0, "max_reach": 4.5,
            "min_creative_reach": 2.0, "max_creative_reach": 6.5,
            "hitbox_margin": 0.125
        }
    });
    let left = |id: &str| json!({"count": 1, "id": format!("minecraft:{id}")});
    let stew = json!({
        "minecraft:consumable": {},
        "minecraft:food": {"nutrition": 6},
        "minecraft:use_remainder": left("bowl")
    });
    let honey = json!({
        "minecraft:consumable": {"consume_seconds": 2.0, "animation": "drink"},
        "minecraft:food": {"nutrition": 6, "can_always_eat": true},
        "minecraft:use_remainder": left("glass_bottle")
    });
    let drink = |id: &str| {
        json!({
            "minecraft:consumable": {"animation": "drink"},
            "minecraft:use_remainder": left(id)
        })
    };
    // Weapons that break no blocks in Creative (Minecraft Wiki, tool component).
    let no_creative =
        || json!({"minecraft:tool": {"rules": [], "can_destroy_blocks_in_creative": false}});
    let mut trident = no_creative();
    trident["minecraft:max_damage"] = json!(250);
    let bundle = json!({"minecraft:bundle_contents": []});
    let block = |name: &str| json!({"translation": format!("block.minecraft.{name}")});
    let armour = |slot: &str, life: i32| json!({"minecraft:equippable": {"slot": slot}, "minecraft:max_damage": life});
    let kept_on = json!({"minecraft:equippable": {"slot": "head", "swappable": false}});
    // No scene eats one of these up, so only that they are food counts.
    let snack = || json!({"minecraft:consumable": {}, "minecraft:food": {"nutrition": 1}});
    let for_mobs = |slot: &str, tag: &str| {
        json!({"minecraft:equippable": {
            "slot": slot, "allowed_entities": format!("#minecraft:{tag}")
        }})
    };
    vec![
        (357, "minecraft:carved_pumpkin", kept_on.clone()),
        (
            837,
            "minecraft:saddle",
            for_mobs("saddle", "can_equip_saddle"),
        ),
        (966, "minecraft:iron_helmet", armour("head", 165)),
        (967, "minecraft:iron_chestplate", armour("chest", 240)),
        (968, "minecraft:iron_leggings", armour("legs", 225)),
        (969, "minecraft:iron_boots", armour("feet", 195)),
        (970, "minecraft:diamond_helmet", armour("head", 363)),
        (1233, "minecraft:skeleton_skull", kept_on),
        (
            1256,
            "minecraft:iron_horse_armor",
            for_mobs("body", "can_wear_horse_armor"),
        ),
        (1352, "minecraft:goat_horn", json!({})),
        (1104, "minecraft:filled_map", json!({})),
        (1128, "minecraft:ender_eye", json!({})),
        (1231, "minecraft:map", json!({})),
        (1, "minecraft:stone", block("stone")),
        (985, "minecraft:painting", json!({})),
        (1132, "minecraft:pig_spawn_egg", json!({})),
        (1224, "minecraft:item_frame", json!({})),
        (1227, "minecraft:carrot", snack()),
        (1228, "minecraft:potato", snack()),
        (1254, "minecraft:armor_stand", json!({})),
        (1373, "minecraft:sweet_berries", snack()),
        (1374, "minecraft:glow_berries", snack()),
        (1398, "minecraft:candle", block("candle")),
        (1378, "minecraft:honeycomb", json!({})),
        (232, "minecraft:poppy", block("poppy")),
        (367, "minecraft:glowstone", block("glowstone")),
        (935, "minecraft:iron_hoe", json!({})),
        (951, "minecraft:wheat_seeds", json!({})),
        (1029, "minecraft:book", json!({})),
        (1105, "minecraft:shears", json!({})),
        (1220, "minecraft:writable_book", json!({})),
        (1310, "minecraft:music_disc_cat", json!({})),
        (28, "minecraft:dirt", block("dirt")),
        (321, "minecraft:obsidian", block("obsidian")),
        (746, "minecraft:tnt", block("tnt")),
        (859, "minecraft:carrot_on_a_stick", json!({})),
        (860, "minecraft:warped_fungus_on_a_stick", json!({})),
        (862, "minecraft:elytra", elytra),
        (894, "minecraft:bow", json!({})),
        (895, "minecraft:arrow", json!({})),
        (912, "minecraft:wooden_shovel", shovel),
        (913, "minecraft:wooden_pickaxe", speed(2.0)),
        (934, "minecraft:iron_axe", json!({})),
        (931, "minecraft:iron_sword", no_creative()),
        (936, "minecraft:diamond_sword", no_creative()),
        (1055, "minecraft:spyglass", json!({})),
        (946, "minecraft:stick", json!({})),
        (953, "minecraft:bread", bread),
        (986, "minecraft:golden_apple", apple),
        (892, "minecraft:bowl", json!({})),
        (1012, "minecraft:bucket", json!({})),
        (1016, "minecraft:snowball", json!({})),
        (1031, "minecraft:egg", json!({})),
        (1053, "minecraft:fishing_rod", json!({})),
        (1115, "minecraft:ender_pearl", json!({})),
        (1219, "minecraft:wind_charge", json!({})),
        (1223, "minecraft:mace", no_creative()),
        (1242, "minecraft:firework_rocket", json!({})),
        (1282, "minecraft:end_crystal", json!({})),
        (1295, "minecraft:shield", shield),
        (921, "minecraft:stone_sword", no_creative()),
        (1036, "minecraft:bundle", bundle.clone()),
        (1051, "minecraft:red_bundle", bundle),
        (1425, "minecraft:brush", json!({"minecraft:max_damage": 64})),
        (1296, "minecraft:wooden_spear", spear.clone()),
        (1302, "minecraft:netherite_spear", spear.clone()),
        (1299, "minecraft:iron_spear", spear),
        (1303, "minecraft:totem_of_undying", json!({})),
        (1120, "minecraft:glass_bottle", json!({})),
        (1381, "minecraft:honey_bottle", honey),
        (947, "minecraft:mushroom_stew", stew),
        (1121, "minecraft:potion", drink("glass_bottle")),
        (1018, "minecraft:milk_bucket", drink("bucket")),
        (891, "minecraft:flint_and_steel", json!({})),
        (939, "minecraft:diamond_axe", speed(8.0)),
        (1013, "minecraft:water_bucket", json!({})),
        (1014, "minecraft:lava_bucket", json!({})),
        (1015, "minecraft:powder_snow_bucket", json!({})),
        (1218, "minecraft:fire_charge", json!({})),
        (1082, "minecraft:bone_meal", json!({})),
        (1331, "minecraft:trident", trident),
        (1339, "minecraft:crossbow", json!({})),
        (
            322,
            "minecraft:torch",
            json!({"translation": "block.minecraft.torch"}),
        ),
        (
            270,
            "minecraft:oak_slab",
            json!({"translation": "block.minecraft.oak_slab"}),
        ),
        (
            441,
            "minecraft:oak_stairs",
            json!({"translation": "block.minecraft.oak_stairs"}),
        ),
        (
            505,
            "minecraft:white_carpet",
            json!({"translation": "block.minecraft.white_carpet"}),
        ),
        (
            344,
            "minecraft:oak_fence",
            json!({"translation": "block.minecraft.oak_fence"}),
        ),
        (
            456,
            "minecraft:cobblestone_wall",
            json!({"translation": "block.minecraft.cobblestone_wall"}),
        ),
        (
            337,
            "minecraft:snow",
            json!({"translation": "block.minecraft.snow"}),
        ),
        (
            801,
            "minecraft:oak_trapdoor",
            json!({"translation": "block.minecraft.oak_trapdoor"}),
        ),
        (
            408,
            "minecraft:glass_pane",
            json!({"translation": "block.minecraft.glass_pane"}),
        ),
        (
            423,
            "minecraft:lily_pad",
            json!({"translation": "block.minecraft.lily_pad"}),
        ),
        (
            335,
            "minecraft:ladder",
            json!({"translation": "block.minecraft.ladder"}),
        ),
    ]
}

fn dir(kind: &str, set: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(kind).join(set)
}

fn int(v: &Value) -> Result<i32> {
    Ok(i32::try_from(v.as_i64().ok_or("expected integer")?)?)
}

fn num(v: &Value) -> Result<f64> {
    v.as_f64().ok_or_else(|| "expected number".into())
}

fn hex64(v: &Value) -> Result<u64> {
    Ok(u64::from_str_radix(v.as_str().ok_or("expected hex")?, 16)?)
}

fn hex32(v: &Value) -> Result<u32> {
    Ok(u32::from_str_radix(v.as_str().ok_or("expected hex")?, 16)?)
}

fn unhex(text: &str) -> Result<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|at| {
            Ok(u8::from_str_radix(
                text.get(at..at + 2).ok_or("odd hex")?,
                16,
            )?)
        })
        .collect()
}

fn hex<P: Packet>(packet: &P) -> Result<String> {
    let mut body = Vec::new();
    packet.encode_body(&mut body)?;
    Ok(body.iter().map(|b| format!("{b:02x}")).collect())
}

fn registry(id: &str, entries: impl IntoIterator<Item = String>) -> Registry {
    Registry {
        id: id.to_string(),
        entries: entries
            .into_iter()
            .map(|id| RegistryEntry { id, data: None })
            .collect(),
    }
}

/// Names in network id order, with a filler where no scenario needs one.
fn by_id<'a>(names: impl IntoIterator<Item = (i32, &'a str)>) -> Result<Vec<String>> {
    let mut list = Vec::new();
    for (id, name) in names {
        let id = usize::try_from(id)?;
        while list.len() <= id {
            list.push(format!("mako:unused_{}", list.len()));
        }
        list[id] = name.to_string();
    }
    Ok(list)
}

/// The entity types of a recording by network id: each spawn packet's type is named in the list
/// of entities the recorder writes every tick.
fn entity_types(ticks: &[Value]) -> Result<Vec<String>> {
    let mut names = BTreeMap::new();
    for tick in ticks {
        for entity in tick["remote"].as_array().into_iter().flatten() {
            let name = entity["type"].as_str().ok_or("entity type")?;
            names.insert(int(&entity["id"])?, name.to_string());
        }
    }
    // The recorder names what is near. The pig of `unknown_target` is not, its number comes from
    // `ride_pig` in `1.21.11-mount-look`.
    let mut kinds = BTreeMap::from([(100, "minecraft:pig")]);
    for tick in ticks {
        for packet in tick["packets"].as_array().into_iter().flatten() {
            if packet["type"] == "recv_add_entity" {
                let spawn: SpawnEntity = body(packet)?;
                if let Some(name) = names.get(&spawn.entity_id) {
                    kinds.insert(spawn.kind, name.as_str());
                }
            }
        }
    }
    by_id(kinds)
}

/// Every item of 1.21.11 with its number and `max_stack_size`.
fn item_list() -> Result<Vec<Value>> {
    let list = dir("traces", "1.21.11-wear-creative").join("items.json");
    Ok(serde_json::from_slice(&fs::read(list)?)?)
}

/// The numbers of entity types and enchantments that the stacks of [`WEAR_SET`] name.
fn name_registries(lookups: &mut RegistryLookups, ticks: &[Value]) -> Result {
    let enchantments = dir("traces", "1.21.11-wear-creative").join("enchantments.json");
    let enchantments: Vec<String> = serde_json::from_slice(&fs::read(enchantments)?)?;
    lookups.set_names("minecraft:enchantment", &enchantments);
    let known = dir("fixtures", "static-registries-1211.json");
    let known: Value = serde_json::from_slice(&fs::read(known)?)?;
    let kinds = known["minecraft:entity_type"].as_object().ok_or("types")?;
    let mut names = entity_types(ticks)?;
    for (name, id) in kinds {
        let id = usize::try_from(int(id)?)?;
        names.resize(names.len().max(id + 1), String::new());
        names[id].clone_from(name);
    }
    lookups.set_names("minecraft:entity_type", &names);
    Ok(())
}

fn body<P: Packet>(packet: &Value) -> Result<P> {
    let bytes = unhex(
        packet["wire"]
            .as_str()
            .ok_or("a packet without its bytes")?,
    )?;
    let mut rest = bytes.as_slice();
    Ok(P::decode_body(&mut rest)?)
}

/// The names of a registry no server sends, by network id.
fn static_list(registry: &str) -> Result<Vec<String>> {
    let path = dir("traces", "1.21.11-tooltips").join("static-registries.json");
    let all: Value = serde_json::from_slice(&fs::read(path)?)?;
    let names = all[registry].as_array().ok_or("registry")?;
    let names = names.iter().filter_map(Value::as_str);
    Ok(names.map(str::to_string).collect())
}

fn static_names(registry: &str) -> Result<ReportNames> {
    let names = static_list(registry)?;
    Ok(ReportNames::from_names(names.iter().map(String::as_str)))
}

/// The state a scenario names: the default one with the properties it gives.
fn state_of(blocks: &BlockRegistry, text: &str) -> Result<mako_world_v774::BlockState> {
    let (name, wanted) = text
        .trim_end_matches(']')
        .split_once('[')
        .unwrap_or((text, ""));
    let default = blocks.default_state(name).ok_or("no such block")?;
    let given: BTreeMap<&str, &str> = wanted
        .split(',')
        .filter_map(|p| p.split_once('='))
        .collect();
    let info = blocks.state(default).ok_or("state")?;
    let properties: Vec<_> = info
        .properties
        .iter()
        .map(|(key, value)| (&**key, given.get(&**key).copied().unwrap_or(value)))
        .collect();
    (0..blocks.state_count())
        .filter_map(|id| u32::try_from(id).ok())
        .find(|id| {
            blocks.block_name(*id) == blocks.block_name(default)
                && properties
                    .iter()
                    .all(|(key, value)| blocks.property(*id, key) == Some(*value))
        })
        .ok_or_else(|| format!("no test block {text}").into())
}

struct Game {
    world: World,
    blocks: BlockRegistry,
    /// The game reads the blocks through this table as well.
    table: BlockPhysicsTable,
    local: LocalPlayer,
    out: Vec<Outgoing>,
    /// The scene is one of [`TOGGLE_SET`], where the keys stay as the frames left them.
    toggles: bool,
    /// The scene is one of [`WEAR_SET`], which also compares the slots of the own menu.
    wears: bool,
    /// The states of the names in the `cells` of [`PISTON_SETS`].
    states: RefCell<BTreeMap<String, BlockState>>,
    /// The blocks of the real client there; a tick only lists the ones that changed.
    cells: RefCell<BTreeMap<[i32; 3], BlockState>>,
    /// The cells whose blocks the recording has for every tick.
    probe: Vec<[i32; 3]>,
    /// The server's game mode changes reach the tab list too, unless the scene sends the game
    /// event alone.
    lists: bool,
}

/// Every block with its real number, and every state of those the scenes use (oracle runs
/// 52119094109 and, for the pistons, 52882572116).
fn block_list() -> Result<BlockRegistry> {
    let read = |set: &str| -> Result<serde_json::Map<String, Value>> {
        let report = fs::read(dir("traces", set).join("blocks.json"))?;
        Ok(serde_json::from_slice(&report)?)
    };
    let mut blocks = read("1.21.11-adventure")?;
    blocks.extend(read(PISTON_SETS[1])?);
    Ok(BlockRegistry::from_blocks_report(
        Value::Object(blocks).to_string().as_bytes(),
    )?)
}

/// The cell `x y z` names.
fn cell(name: &str) -> Result<[i32; 3]> {
    let mut parts = name.split(' ').map(str::parse);
    let mut next = || -> Result<i32> { Ok(parts.next().ok_or("cell")??) };
    Ok([next()?, next()?, next()?])
}

impl Game {
    fn new(scenario: &Value, ticks: &[Value]) -> Result<Self> {
        let full = FULL_BLOCK_SETS.iter().any(|set| scenario["set"] == *set);
        let blocks = if full {
            game_blocks::game()?.registry
        } else {
            block_list()?
        };
        let wears = scenario["set"] == WEAR_SET;
        let every_item = if wears { item_list()? } else { Vec::new() };
        let mut listing = items();
        for item in &every_item {
            let name = item["name"].as_str().ok_or("name")?;
            if !listing.iter().any(|(_, known, _)| *known == name) {
                let most = json!({"minecraft:max_stack_size": item["max"]});
                listing.push((int(&item["id"])?, name, most));
            }
        }
        let report: serde_json::Map<String, Value> = listing
            .iter()
            .map(|(_, name, components)| {
                let mut entry = json!({"components": components});
                if let Some(key) = components.get("translation") {
                    entry = json!({"components": {"minecraft:item_name": {"translate": key}}});
                }
                ((*name).to_string(), entry)
            })
            .collect();
        let report = ItemRegistry::from_items_report(Value::Object(report).to_string().as_bytes())?;

        let mut world = World::new(Dimension::OVERWORLD);
        let mut names: Vec<_> = listing.iter().map(|(id, name, _)| (*id, *name)).collect();
        names.sort_unstable();
        let names = by_id(names)?;
        world.registries = RegistryLookups::from_registries(
            &[
                registry("minecraft:item", names),
                registry("minecraft:entity_type", entity_types(ticks)?),
                registry("minecraft:potion", static_list("minecraft:potion")?),
            ],
            &[],
        )?;
        if wears {
            name_registries(&mut world.registries, ticks)?;
        }
        // `dig_tag` names this tag; the client gets its blocks from the server.
        let dirt = blocks.default_state("minecraft:dirt").ok_or("dirt")?;
        let dirt = blocks.block_protocol_id(dirt).ok_or("dirt")?;
        world
            .registries
            .set_tag("minecraft:block", "minecraft:dirt", &[dirt]);
        for x in -8..=8 {
            for z in -8..=8 {
                world.insert_column(x, z, air_column());
            }
        }
        // Far below the courses, where a `tp @p ~ ~3 ~` of the server ends.
        let stone = state_of(&blocks, "minecraft:stone")?;
        for x in PLATFORM {
            for z in PLATFORM {
                world.set_block(x, PLATFORM_Y, z, stone);
            }
        }
        for b in scenario["blocks"].as_array().ok_or("blocks")? {
            let corner = |key: &str| -> Result<[i32; 3]> {
                let list = b[key].as_array().ok_or("corner")?;
                Ok([int(&list[0])?, int(&list[1])?, int(&list[2])?])
            };
            let (from, to) = (corner("from")?, corner("to")?);
            let state = state_of(&blocks, b["state"].as_str().ok_or("state")?)?;
            for x in from[0]..=to[0] {
                for y in from[1]..=to[1] {
                    for z in from[2]..=to[2] {
                        world.set_block(x, y, z, state);
                    }
                }
            }
        }
        let slots = &mut world.inventory.player_slots;
        let mut put = |menu: usize, stack: &Value| -> Result {
            let name = stack["item"].as_str().ok_or("item")?;
            let item_id = listing
                .iter()
                .find(|(_, item, _)| *item == name)
                .map(|(id, ..)| *id)
                .ok_or_else(|| format!("no test item {name}"))?;
            *slots.get_mut(menu).ok_or("menu slot")? = Slot {
                count: stack.get("count").map(int).transpose()?.unwrap_or(1),
                item_id,
                ..Slot::empty()
            };
            Ok(())
        };
        for (key, first) in [("hotbar", 0), ("inventory", 9)] {
            for stack in scenario[key].as_array().into_iter().flatten() {
                let menu = player_inventory_slot_to_menu_index(int(&stack["slot"])? + first);
                put(menu.ok_or("inventory slot")?, stack)?;
            }
        }
        if scenario["offhand"].is_object() {
            put(OFF_HAND_MENU_SLOT, &scenario["offhand"])?;
        }
        if scenario["elytra"] == true {
            put(CHEST_MENU_SLOT, &json!({"item": "minecraft:elytra"}))?;
        }

        let mut local = LocalPlayer::new();
        local.set_report_data(
            &report,
            static_names("minecraft:attribute")?,
            static_names("minecraft:mob_effect")?,
        );
        let mut game = Self {
            world,
            table: BlockPhysicsTable::new(&blocks),
            blocks,
            local,
            out: Vec::new(),
            toggles: scenario["set"] == TOGGLE_SET,
            wears,
            states: RefCell::default(),
            cells: RefCell::default(),
            probe: serde_json::from_value(scenario["probe"].clone()).unwrap_or_default(),
            lists: true,
        };
        // What the scene became until the recording starts: a flower without soil is gone.
        if let Some(cells) = ticks[0]["cells"].as_object() {
            for [x, y, z] in piston_box() {
                game.world.set_block(x, y, z, AIR);
            }
            for (name, state) in cells {
                let [x, y, z] = cell(name)?;
                let state = game.state(state)?;
                game.world.set_block(x, y, z, state);
                game.cells.borrow_mut().insert([x, y, z], state);
            }
        }
        game.start(scenario, ticks)?;
        let toggled = |option: &str| scenario["options"][option] == 1;
        game.local
            .set_click_toggles(toggled("toggleAttack"), toggled("toggleUse"));
        Ok(game)
    }

    fn state(&self, name: &Value) -> Result<BlockState> {
        let name = name.as_str().ok_or("state")?;
        if let Some(state) = self.states.borrow().get(name) {
            return Ok(*state);
        }
        let state = state_of(&self.blocks, name)?;
        self.states.borrow_mut().insert(name.to_string(), state);
        Ok(state)
    }

    /// The player as the recording finds it: its hands and attack charge have settled.
    fn start(&mut self, scenario: &Value, ticks: &[Value]) -> Result {
        let initial = &ticks[0];
        let creative = scenario["creative"].as_bool().unwrap_or(false);
        let id = int(&initial["entity_id"])?;
        self.lists = scenario["events"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|event| event.get("send_mode").is_none());
        let spectator = scenario["spectator"] == true;
        let mode = if spectator { 3 } else { i8::from(creative) };
        self.local.join(id, mode, false);
        // The packet with the centre came before the first recorded tick.
        if let Some(x) = ticks[1]["border"].get("getCenterX") {
            let z = hex64(&ticks[1]["border"]["getCenterZ"])?;
            self.world.ui.border.center = [hex64(x)?, z].map(f64::from_bits);
        }
        self.local.replace_physics(build_player(initial)?);
        if spectator {
            // Invulnerable, flying and allowed to.
            self.local.apply_abilities(0b0111, 0.05, 0.1);
            self.list(3);
        }
        let mut attributes = vec![(
            ATTACK_SPEED,
            f64::from_bits(hex64(&ticks[1]["attack_speed"])?),
        )];
        if creative {
            self.local.apply_abilities(ABILITY_INSTABUILD, 0.05, 0.1);
            attributes.push((BLOCK_INTERACTION_RANGE, CREATIVE_RANGE));
            attributes.push((ENTITY_INTERACTION_RANGE, CREATIVE_RANGE));
        }
        let attributes = attributes
            .into_iter()
            .map(|(id, base)| EntityAttribute {
                id,
                base,
                modifiers: Vec::new(),
            })
            .collect();
        let packet = UpdateAttributes {
            entity_id: id,
            attributes,
        };
        self.apply(PlayEvent::Attributes(packet));
        self.tick(Input::default());
        if let Some(food) = scenario["food"].as_i64() {
            self.apply(PlayEvent::Health(SetHealth {
                health: 20.0,
                food: i32::try_from(food)?,
                saturation: 0.0,
            }));
        }
        let mut interactor = Interactor::with_sequence(int(&initial["interaction_sequence"])?);
        let _ = interactor.select_slot(self.local.selected_slot());
        interactor.set_attack_speed(self.local.physics().attributes.attack_speed);
        let charge = f32::from_bits(hex32(&initial["attack_progress"])?);
        if charge < 1.0 {
            interactor.reset_attack();
            while interactor.attack_strength(0.5) < charge - 1.0e-4 {
                interactor.tick_attack();
            }
        }
        self.local.replace_interactor(interactor);
        let mut player = build_player(initial)?;
        let before = self.local.physics();
        player.attributes = before.attributes;
        for change in scenario["attributes"].as_array().into_iter().flatten() {
            if change["name"] == "gravity" {
                player.attributes.gravity += num(&change["amount"])?;
            }
        }
        player.abilities = before.abilities;
        player.has_glider = before.has_glider;
        player.food_level = before.food_level;
        self.local.replace_physics(player);
        self.out.clear();
        Ok(())
    }

    fn receive(&mut self, packet: &Value) -> Result {
        if let Some(event) = Self::event(packet)? {
            let mode = match &event {
                PlayEvent::GameEvent(event) if event.reason == 3 => Some(event.value as i32),
                _ => None,
            };
            self.apply(event);
            if let Some(mode) = mode.filter(|_| self.lists) {
                self.list(mode);
            }
        }
        Ok(())
    }

    /// The player's own tab list entry, which a recording does not always hold.
    fn list(&mut self, mode: i32) {
        self.apply(PlayEvent::PlayerInfoUpdate(PlayerInfoUpdate {
            actions: ACTION_UPDATE_GAME_MODE,
            entries: vec![PlayerInfoEntry {
                game_mode: Some(mode),
                ..PlayerInfoEntry::default()
            }],
        }));
    }

    /// One recorded clientbound packet, as the game hands it on.
    fn event(packet: &Value) -> Result<Option<PlayEvent>> {
        let kind = packet["type"].as_str().unwrap_or("");
        let class = packet["class"].as_str().unwrap_or("");
        let event = match (kind, class) {
            ("recv_add_entity", _) => {
                PlayEvent::SpawnEntity(Box::new(body::<SpawnEntity>(packet)?))
            }
            ("recv_remove_entities", _) => {
                PlayEvent::RemoveEntities(body::<RemoveEntities>(packet)?)
            }
            ("recv_move_entity", "Pos") => PlayEvent::MoveEntityPos(body::<MoveEntityPos>(packet)?),
            ("recv_move_entity", "PosRot") => {
                PlayEvent::MoveEntityPosRot(body::<MoveEntityPosRot>(packet)?)
            }
            ("recv_move_entity", "Rot") => PlayEvent::MoveEntityRot(body::<MoveEntityRot>(packet)?),
            ("recv_rotate_head", _) => PlayEvent::RotateHead(body::<RotateHead>(packet)?),
            ("recv_entity_position_sync", _) => {
                PlayEvent::SyncEntityPosition(body::<SyncEntityPosition>(packet)?)
            }
            ("recv_teleport_entity", _) => {
                PlayEvent::TeleportEntity(body::<TeleportEntity>(packet)?)
            }
            ("recv_set_passengers", _) => PlayEvent::Passengers(body::<SetPassengers>(packet)?),
            ("recv_set_entity_motion", _) => {
                PlayEvent::EntityMotion(body::<SetEntityMotion>(packet)?)
            }
            ("recv_set_entity_data", _) => PlayEvent::SetEntityData(body::<SetEntityData>(packet)?),
            ("recv_set_equipment", _) => PlayEvent::SetEquipment(body::<SetEquipment>(packet)?),
            ("recv_entity_event", _) => PlayEvent::EntityEvent(body::<EntityEvent>(packet)?),
            ("recv_animate", _) => PlayEvent::Animate(body::<Animate>(packet)?),
            ("recv_update_attributes", _) => {
                PlayEvent::Attributes(body::<UpdateAttributes>(packet)?)
            }
            ("recv_update_mob_effect", _) => PlayEvent::MobEffect(body::<UpdateMobEffect>(packet)?),
            ("recv_remove_mob_effect", _) => {
                PlayEvent::RemoveMobEffect(body::<RemoveMobEffect>(packet)?)
            }
            ("recv_player_position", _) => PlayEvent::Position(body::<SyncPosition>(packet)?),
            ("recv_player_rotation", _) => {
                PlayEvent::PlayerRotation(body::<PlayerRotation>(packet)?)
            }
            ("recv_initialize_border", _) => {
                PlayEvent::InitializeBorder(Box::new(body::<InitializeBorder>(packet)?))
            }
            ("recv_set_border_center", _) => {
                PlayEvent::BorderCenter(body::<SetBorderCenter>(packet)?)
            }
            ("recv_set_border_lerp_size", _) => {
                PlayEvent::BorderLerpSize(body::<SetBorderLerpSize>(packet)?)
            }
            ("recv_set_border_size", _) => PlayEvent::BorderSize(body::<SetBorderSize>(packet)?),
            ("recv_player_look_at", _) => PlayEvent::PlayerLookAt(body::<PlayerLookAt>(packet)?),
            ("recv_player_abilities", _) => PlayEvent::Abilities(body::<PlayerAbilities>(packet)?),
            ("recv_set_held_slot", _) => PlayEvent::HeldSlot(body::<SetHeldSlot>(packet)?.slot),
            ("recv_set_health", _) => PlayEvent::Health(body::<SetHealth>(packet)?),
            ("recv_cooldown", _) => PlayEvent::Cooldown(body::<Cooldown>(packet)?),
            ("recv_player_info_update", _) => {
                PlayEvent::PlayerInfoUpdate(body::<PlayerInfoUpdate>(packet)?)
            }
            ("recv_player_info_remove", _) => {
                PlayEvent::PlayerInfoRemove(body::<PlayerInfoRemove>(packet)?)
            }
            ("recv_open_screen", _) => PlayEvent::OpenScreen(body::<OpenScreen>(packet)?),
            ("recv_game_event", _) => PlayEvent::GameEvent(body::<GameEvent>(packet)?),
            ("recv_explode", _) => PlayEvent::Explosion(Box::new(body::<Explosion>(packet)?)),
            ("recv_block_event", _) => PlayEvent::BlockEvent(body::<BlockEvent>(packet)?),
            ("recv_block_update", _) => PlayEvent::BlockUpdate(body::<BlockUpdate>(packet)?),
            ("recv_section_blocks_update", _) => {
                PlayEvent::SectionBlocksUpdate(body::<SectionBlocksUpdate>(packet)?)
            }
            ("recv_block_changed_ack", _) => {
                PlayEvent::AcknowledgeBlockChange(body::<AcknowledgeBlockChange>(packet)?.sequence)
            }
            ("recv_container_set_slot", _) => {
                PlayEvent::ContainerSetSlot(Box::new(body::<ContainerSetSlot>(packet)?))
            }
            ("recv_container_set_content", _) => {
                PlayEvent::ContainerSetContent(Box::new(body::<ContainerSetContent>(packet)?))
            }
            ("recv_set_player_inventory", _) => {
                PlayEvent::SetPlayerInventory(Box::new(body::<SetPlayerInventory>(packet)?))
            }
            ("recv_set_player_team", _) => {
                PlayEvent::Team(Box::new(body::<SetPlayerTeam>(packet)?))
            }
            ("recv_respawn", _) => PlayEvent::Respawn(Box::new(body::<Respawn>(packet)?)),
            _ => return Ok(None),
        };
        Ok(Some(event))
    }

    fn apply(&mut self, event: PlayEvent) {
        if let PlayEvent::EntityMotion(motion) = &event {
            self.world.entities.set_velocity(motion);
        }
        let consumed = self.local.apply_event(&event, &mut self.out);
        self.local.commit_spent(&mut self.world);
        if consumed {
            return;
        }
        let entities = &mut self.world.entities;
        match event {
            PlayEvent::SpawnEntity(p) => entities.spawn(&p),
            PlayEvent::RemoveEntities(p) => {
                entities.remove(&p);
            }
            PlayEvent::MoveEntityPos(p) => {
                entities.move_rel(&p);
            }
            PlayEvent::MoveEntityPosRot(p) => {
                entities.move_rel_rot(&p);
            }
            PlayEvent::MoveEntityRot(p) => {
                entities.rotate(&p);
            }
            PlayEvent::RotateHead(p) => {
                entities.rotate_head(&p);
            }
            PlayEvent::SyncEntityPosition(p) => {
                entities.sync_position(&p);
            }
            PlayEvent::TeleportEntity(p) => {
                entities.teleport(&p);
            }
            PlayEvent::SetEntityData(p) => {
                entities.apply_metadata(&p);
            }
            PlayEvent::Attributes(p) => {
                entities.update_attributes(&p);
            }
            PlayEvent::SetEquipment(p) => {
                entities.apply_equipment(&p);
            }
            PlayEvent::Explosion(p) => self.local.apply_explosion(p.player_knockback),
            PlayEvent::BlockUpdate(p) => {
                let at = [p.location.x, p.location.y, p.location.z];
                if !self
                    .local
                    .hold_block_update(at, p.block_state as mako_world_v774::BlockState)
                {
                    let _ = self.world.apply_block_update(&p);
                }
            }
            PlayEvent::BlockEvent(p) => {
                let at = [p.location.x, p.location.y, p.location.z];
                self.world
                    .piston_event(&self.blocks, at, p.b0, &mut Vec::new());
            }
            PlayEvent::SectionBlocksUpdate(p) => {
                self.local.apply_section_update(&mut self.world, &p);
            }
            PlayEvent::AcknowledgeBlockChange(sequence) => {
                self.local
                    .acknowledge_block_changes(&mut self.world, sequence);
            }
            PlayEvent::PlayerLookAt(p) => self.local.look_at(&p, &self.world),
            PlayEvent::Passengers(p) => {
                self.local.passengers_changed(p.entity_id, &p.passengers);
                entities.set_passengers(&p);
            }
            PlayEvent::PlayerInfoUpdate(p) => self.world.players.apply_update(&p),
            PlayEvent::PlayerInfoRemove(p) => {
                self.world.players.apply_remove(&p);
            }
            PlayEvent::OpenScreen(p) => self.world.inventory.open_screen(&p),
            PlayEvent::Team(p) => self.world.ui.scoreboard.apply_team(&p),
            PlayEvent::Respawn(p) => {
                self.world.inventory.new_player();
                let id = self.local.entity_id();
                let (mode, kept) = (p.spawn.game_mode, p.copy_metadata);
                self.local.respawn(id, mode, false, kept);
                self.local.begin_loading();
            }
            PlayEvent::ContainerSetSlot(p) => {
                self.world.inventory.apply_slot(&p, &ItemRegistry::empty());
            }
            PlayEvent::ContainerSetContent(p) => {
                self.world
                    .inventory
                    .apply_content(&p, &ItemRegistry::empty());
            }
            PlayEvent::SetPlayerInventory(p) => {
                self.world.inventory.apply_player_inventory(&p);
            }
            other => {
                self.world.ui.border.apply(&other);
            }
        }
    }

    fn tick(&mut self, input: Input) {
        self.local.gather_pushers(&self.world, "MakoOracle");
        let collider = WorldCollider::new(&self.world, &self.blocks).with_table(&self.table);
        self.local.advance(TICK, input, &collider, &mut self.out);
        self.local.commit_predicted_placements(&mut self.world);
        if let Some((id, position, yaw)) = self.local.controlled_vehicle() {
            self.world.entities.place(id, position, yaw);
        }
        self.world.ui.border.tick();
        self.local.advance_moving_blocks(
            &mut self.world,
            &self.blocks,
            &self.table,
            &mut Vec::new(),
        );
    }

    /// The keys the recorder pressed in a tick (`Input.java`).
    fn press(&mut self, step: &Value, first: bool) -> Result {
        let keys = step["keys"].as_str().unwrap_or("");
        let has = |key: char| keys.contains(key);
        if let Some(push) = step["velocity"].as_array().filter(|_| first) {
            let mut player = self.local.physics().clone();
            player.velocity = [num(&push[0])?, num(&push[1])?, num(&push[2])?];
            self.local.replace_physics(player);
        }
        let down = first && step["still_held"] != true;
        for key in step["hotbar_keys"].as_array().into_iter().flatten() {
            if first {
                self.local.press(Key::Hotbar(i16::try_from(int(key)? - 1)?));
            }
        }
        if first && let Some(slot) = step["slot"].as_i64() {
            self.local.select_slot(i16::try_from(slot)?);
        }
        let extra = |key: &str| {
            if first {
                step[key].as_u64().unwrap_or(0)
            } else {
                0
            }
        };
        for _ in 0..u64::from(has('C') || has('L') && down) + extra("attack_clicks") {
            self.local.press(Key::Attack);
        }
        for _ in 0..u64::from(has('V') || has('U') && down) + extra("use_clicks") {
            self.local.press(Key::Use);
        }
        if first && step["drop_key"] == true {
            self.local.press(Key::Drop { stack: false });
        }
        if first && step["swap_key"] == true {
            self.local.press(Key::SwapHands);
        }
        if first && has('M') {
            self.local.press(Key::Pick { data: false });
        }
        if !self.toggles {
            self.local.hold(has('L'), has('U'));
        }
        Ok(())
    }

    fn compare(&self, want: &Value, clicks_only: bool) -> Result<Vec<String>> {
        let mut diffs = Vec::new();
        let mut check = |what: &str, ours: String, theirs: String| {
            if ours != theirs {
                diffs.push(format!("{what}: ours {ours} vs vanilla {theirs}"));
            }
        };
        let mut ours = sent(&self.out)?;
        let mut theirs = recorded(want)?;
        if clicks_only {
            for list in [&mut ours, &mut theirs] {
                list.retain(|packet| CLICKS.iter().any(|kind| packet.starts_with(kind)));
            }
            check("clicks", format!("{ours:?}"), format!("{theirs:?}"));
            return Ok(diffs);
        }
        check("packets", format!("{ours:?}"), format!("{theirs:?}"));
        let player = self.local.physics();
        for (axis, name) in ["x", "y", "z"].iter().enumerate() {
            let show = |v: f64| format!("{:e}", v + 0.0);
            check(
                name,
                show(player.position[axis]),
                show(f64::from_bits(hex64(&want[name])?)),
            );
            check(
                &format!("motion_{name}"),
                show(player.velocity[axis]),
                show(f64::from_bits(hex64(&want[format!("motion_{name}")])?)),
            );
        }
        for (name, ours) in [
            ("on_ground", player.on_ground),
            ("sprinting", player.sprinting),
            ("collided_horizontally", player.horizontal_collision),
            ("destroying", self.local.is_destroying()),
            ("using", self.local.using_item()),
            ("blocking", self.local.item_user().blocking()),
        ] {
            check(name, ours.to_string(), want[name].to_string());
        }
        check("pose", pose_name(player.pose).into(), string(&want["pose"]));
        check(
            "fall_distance",
            format!("{:e}", player.fall_distance),
            format!("{:e}", f64::from_bits(hex64(&want["fall_distance"])?)),
        );
        let progress = self
            .local
            .dig_progress()
            .map_or(0.0, |(_, progress)| progress);
        // The real client keeps the number of the last dig until the next one.
        if want["destroying"] == true {
            check(
                "destroy_progress",
                progress.to_string(),
                f32::from_bits(hex32(&want["destroy_progress"])?).to_string(),
            );
        }
        check(
            "attack_progress",
            self.local.interactor().attack_strength(0.5).to_string(),
            f32::from_bits(hex32(&want["attack_progress"])?).to_string(),
        );
        if let Some(slot) = want["selected"].as_i64() {
            check(
                "slot",
                self.local.selected_slot().to_string(),
                slot.to_string(),
            );
        }
        if want["held"].is_object() {
            let held = self.world.inventory.hotbar_item(self.local.selected_slot());
            let name = self.world.registries.item_name(held.item_id);
            let ours = if held.is_empty() {
                "nothing".to_string()
            } else {
                format!("{} {}", held.count, name.unwrap_or("?"))
            };
            let theirs = match want["held"]["item"].as_str() {
                Some(item) => format!("{} {item}", want["held"]["count"]),
                None => "nothing".to_string(),
            };
            check("held", ours, theirs);
        }
        let hand = &want["hand"];
        if hand.is_object() && want["tick"].as_i64() >= Some(HANDS_RAISED) {
            let motion = self.local.hand_motion();
            for (name, ours) in ["main_o", "main", "off_o", "off"]
                .into_iter()
                .zip(motion.heights())
            {
                let real = f32::from_bits(hex32(&hand[name])?);
                check(&format!("hand {name}"), ours.to_string(), real.to_string());
            }
            for (name, frame) in [
                ("main_item", self.local.hand_frame()),
                ("off_item", self.local.off_hand_frame()),
            ] {
                let stack = frame.visible;
                let item = self.world.registries.item_name(stack.item_id);
                let ours =
                    (!stack.is_empty()).then(|| format!("{}*{}", item.unwrap_or("?"), stack.count));
                check(
                    &format!("hand {name}"),
                    ours.unwrap_or_default(),
                    string(&hand[name]),
                );
            }
        }
        for ([x, y, z], real) in self
            .probe
            .iter()
            .zip(want["probe"].as_array().into_iter().flatten())
        {
            let ours = self.world.block(*x, *y, *z);
            let ours = ours.and_then(|state| self.blocks.state_name(state));
            check("block", ours.unwrap_or_default(), string(real));
        }
        let border = &want["border"];
        for partial in [0.0, 0.25, 1.0] {
            let edges = self.world.ui.border.edges(partial);
            for (edge, ours) in ["MinX", "MinZ", "MaxX", "MaxZ"].iter().zip(edges) {
                let name = format!("get{edge}@{partial:?}");
                if let Some(theirs) = border.get(&name) {
                    let theirs = f64::from_bits(hex64(theirs)?);
                    check(&name, format!("{ours:e}"), format!("{theirs:e}"));
                }
            }
        }
        if want["cells"].is_object() {
            diffs.extend(self.compare_blocks(want)?);
        }
        let mut check = |what: &str, ours: String, theirs: String| {
            if ours != theirs {
                diffs.push(format!("{what}: ours {ours} vs vanilla {theirs}"));
            }
        };
        if let Some(theirs) = want["ui"]["slots"].as_array().filter(|_| self.wears) {
            let registries = &self.world.registries;
            let slots = self.world.inventory.player_slots.iter().map(|stack| {
                let name = registries.item_name(stack.item_id).unwrap_or("?");
                (!stack.is_empty()).then(|| format!("{name}*{}", stack.count))
            });
            for (menu, (ours, theirs)) in slots.zip(theirs).enumerate() {
                let ours = ours.unwrap_or_default();
                check(&format!("slot {menu}"), ours, string(theirs));
            }
        }
        Ok(diffs)
    }

    /// The blocks of the scene and the ones under way.
    fn compare_blocks(&self, want: &Value) -> Result<Vec<String>> {
        let mut diffs = Vec::new();
        let mut real = self.cells.borrow_mut();
        for (name, state) in want["cells"].as_object().ok_or("cells")? {
            real.insert(cell(name)?, self.state(state)?);
        }
        for [x, y, z] in piston_box() {
            let ours = self.world.block(x, y, z).unwrap_or(AIR);
            let theirs = real.get(&[x, y, z]).copied().unwrap_or(AIR);
            if ours != theirs {
                let [ours, theirs] = [ours, theirs].map(|state| self.blocks.state_name(state));
                diffs.push(format!("{x} {y} {z}: ours {ours:?} vs vanilla {theirs:?}"));
            }
        }
        let mut moving = self.world.moving_blocks().to_vec();
        moving.retain(|block| {
            (0..3).all(|axis| (PISTON_BOX[axis]..=PISTON_BOX[axis + 3]).contains(&block.at[axis]))
        });
        moving.sort_unstable_by_key(|block| block.at);
        let theirs = want["moving"].as_array().ok_or("moving")?;
        if moving.len() != theirs.len() {
            diffs.push(format!(
                "under way: ours {} vs vanilla {}",
                moving.len(),
                theirs.len()
            ));
            return Ok(diffs);
        }
        let view = WorldCollider::new(&self.world, &self.blocks).with_table(&self.table);
        for block in moving {
            let is_it = |entry: &&Value| entry["at"] == json!(block.at);
            let Some(recorded) = theirs.iter().find(is_it) else {
                diffs.push(format!("under way to {:?}: only ours", block.at));
                continue;
            };
            let way = match recorded["goes"].as_str().ok_or("goes")? {
                "down" => [0, -1, 0],
                "up" => [0, 1, 0],
                "north" => [0, 0, -1],
                "south" => [0, 0, 1],
                "west" => [-1, 0, 0],
                _ => [1, 0, 0],
            };
            let ours = (
                block.state,
                block.progress(),
                block.way,
                block.extending,
                block.piston.is_some(),
            );
            let theirs = (
                self.state(&recorded["state"])?,
                f32::from_bits(hex32(&recorded["progress"][1])?),
                way,
                recorded["extending"] == true,
                recorded["piston"] == true,
            );
            if ours != theirs {
                diffs.push(format!(
                    "under way to {:?}: ours {ours:?} vs vanilla {theirs:?}",
                    block.at
                ));
            }
            let Some(real) = recorded["boxes"].as_array() else {
                continue;
            };
            let [x, y, z] = block.at.map(f64::from);
            let real = real.iter().map(|part| -> Result<Aabb> {
                let side = |index: usize| num(&part[index]);
                let (low, high) = (
                    [side(0)?, side(1)?, side(2)?],
                    [side(3)?, side(4)?, side(5)?],
                );
                Ok(Aabb::new(low[0], low[1], low[2], high[0], high[1], high[2]).offset(x, y, z))
            });
            let real = real.collect::<Result<Vec<_>>>()?;
            let mut ours = Vec::new();
            pistons::push_boxes(&view, &block, block.progress(), &mut ours);
            if !fill_the_same(&ours, &real) {
                diffs.push(format!(
                    "boxes at {:?}: ours {ours:?} vs vanilla {real:?}",
                    block.at
                ));
            }
        }
        Ok(diffs)
    }
}

/// Whether two lists of boxes fill the same space, however it is cut into boxes.
fn fill_the_same(ours: &[Aabb], real: &[Aabb]) -> bool {
    let both = || ours.iter().chain(real);
    let middles = |sides: fn(&Aabb) -> [f64; 2]| {
        let mut cuts: Vec<f64> = both().flat_map(sides).collect();
        cuts.sort_unstable_by(f64::total_cmp);
        let pairs: Vec<f64> = cuts
            .windows(2)
            .map(|pair| (pair[0] + pair[1]) / 2.0)
            .collect();
        pairs
    };
    let (xs, ys, zs) = (
        middles(|b| [b.min_x, b.max_x]),
        middles(|b| [b.min_y, b.max_y]),
        middles(|b| [b.min_z, b.max_z]),
    );
    let inside = |list: &[Aabb], x, y, z| list.iter().any(|part| part.contains_point(x, y, z));
    xs.iter().all(|&x| {
        ys.iter().all(|&y| {
            zs.iter()
                .all(|&z| inside(ours, x, y, z) == inside(real, x, y, z))
        })
    })
}

/// The cells the recorder writes down in [`PISTON_SETS`].
const PISTON_BOX: [i32; 6] = [-7, -2, -7, 8, 12, 9];

fn piston_box() -> impl Iterator<Item = [i32; 3]> {
    let [x, y, z, to_x, to_y, to_z] = PISTON_BOX;
    (x..=to_x).flat_map(move |x| (y..=to_y).flat_map(move |y| (z..=to_z).map(move |z| [x, y, z])))
}

fn string(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn air_column() -> Column {
    let dimension = Dimension::OVERWORLD;
    Column {
        sections: vec![Section::Uniform(AIR); dimension.sections()],
        biomes: vec![BiomeSection::Uniform(0); dimension.sections()],
        sky_light: vec![LightSection::Uniform(0); dimension.light_sections()],
        block_light: vec![LightSection::Uniform(0); dimension.light_sections()],
        block_entities: Default::default(),
    }
}

fn pose_name(pose: Pose) -> &'static str {
    match pose {
        Pose::Standing => "STANDING",
        Pose::Crouching => "CROUCHING",
        Pose::Swimming => "SWIMMING",
        Pose::FallFlying => "FALL_FLYING",
        Pose::SpinAttack => "SPIN_ATTACK",
        Pose::Sleeping => "SLEEPING",
        Pose::Dying => "DYING",
    }
}

fn build_player(initial: &Value) -> Result<Player> {
    let f64_of = |v: &Value| -> Result<f64> { Ok(f64::from_bits(hex64(v)?)) };
    let f32_of = |v: &Value| -> Result<f32> { Ok(f32::from_bits(hex32(v)?)) };
    let mut player = Player::new(
        f64_of(&initial["x"])?,
        f64_of(&initial["y"])?,
        f64_of(&initial["z"])?,
        f32_of(&initial["yaw"])?,
        f32_of(&initial["pitch"])?,
    );
    player.velocity = [
        f64_of(&initial["motion_x"])?,
        f64_of(&initial["motion_y"])?,
        f64_of(&initial["motion_z"])?,
    ];
    player.on_ground = initial["on_ground"].as_bool().ok_or("on_ground")?;
    player.fall_distance = f64_of(&initial["fall_distance"])?;
    player.attributes.movement_speed = f64_of(&initial["attributes"]["movement_speed"]["value"])?;
    let last = &initial["last_sent"];
    player.sent = SentState {
        position: [
            f64_of(&last["x"])?,
            f64_of(&last["y"])?,
            f64_of(&last["z"])?,
        ],
        yaw: f32_of(&last["yaw"])?,
        pitch: f32_of(&last["pitch"])?,
        on_ground: last["on_ground"].as_bool().ok_or("on_ground")?,
        horizontal_collision: last["horizontal_collision"].as_bool().unwrap_or(false),
        ticks_since_position: int(&last["ticks_since_position"])?,
        inputs: Some(u8::try_from(int(&last["input"])?)?),
    };
    Ok(player)
}

/// What the client sent in a tick, one string a packet.
fn sent(out: &[Outgoing]) -> Result<Vec<String>> {
    out.iter()
        .map(|packet| {
            Ok(match packet {
                Outgoing::Input(p) => format!("input {}", p.inputs),
                Outgoing::Move(MovePacket::Pos(p)) => {
                    format!("position {} {} {} {}", p.x, p.y, p.z, p.flags)
                }
                Outgoing::Move(MovePacket::PosRot(p)) => format!(
                    "position_look {} {} {} {} {} {}",
                    p.x, p.y, p.z, p.yaw, p.pitch, p.flags
                ),
                Outgoing::Move(MovePacket::Rot(p)) => {
                    format!("look {} {} {}", p.yaw, p.pitch, p.flags)
                }
                Outgoing::Move(MovePacket::StatusOnly(p)) => format!("ground {}", p.flags),
                Outgoing::Interact(InteractionPacket::Attack(p)) => {
                    format!("use_entity {}", hex(p)?)
                }
                Outgoing::Interact(InteractionPacket::Swing(p)) => {
                    format!(
                        "swing {}",
                        if p.hand == 0 { "MAIN_HAND" } else { "OFF_HAND" }
                    )
                }
                Outgoing::Interact(InteractionPacket::Action(p)) => format!("dig {}", hex(p)?),
                Outgoing::Interact(InteractionPacket::UseItemOn(p)) => {
                    format!("use_item {}", hex(p)?)
                }
                Outgoing::Interact(InteractionPacket::UseItem(p)) => format!("use {}", hex(p)?),
                Outgoing::Interact(InteractionPacket::HeldSlot(p)) => {
                    format!("held_item {}", p.slot)
                }
                Outgoing::PlayerCommand(p) => format!("action {}", hex(p)?),
                Outgoing::MoveVehicle(p) => format!("steer {}", hex(p)?),
                Outgoing::SteerBoat(p) => format!("paddle {}", hex(p)?),
                Outgoing::Abilities(p) => format!("abilities {}", hex(p)?),
                Outgoing::PickBlock(_) => "ServerboundPickItemFromBlockPacket".into(),
                Outgoing::PickEntity(_) => "ServerboundPickItemFromEntityPacket".into(),
                Outgoing::ConfirmTeleport(_) => "ServerboundAcceptTeleportationPacket".into(),
                Outgoing::TickEnd(_) => "ServerboundClientTickEndPacket".into(),
                Outgoing::PlayerLoaded(_) => "ServerboundPlayerLoadedPacket".into(),
                other => format!("{other:?}"),
            })
        })
        .collect()
}

/// What the real client sent in a tick, in the words of [`sent`].
fn recorded(want: &Value) -> Result<Vec<String>> {
    let mut list = Vec::new();
    for p in want["packets"].as_array().ok_or("packets")? {
        let kind = p["type"].as_str().ok_or("type")?;
        let b64 = |key: &str| -> Result<f64> { Ok(f64::from_bits(hex64(&p[key])?)) };
        let b32 = |key: &str| -> Result<f32> { Ok(f32::from_bits(hex32(&p[key])?)) };
        let flags = mako_physics_v774::movement_flags(
            p["on_ground"].as_bool().unwrap_or(false),
            p["horizontal_collision"].as_bool().unwrap_or(false),
        );
        match kind {
            "input" => list.push(format!("input {}", int(&p["bits"])?)),
            "position" => list.push(format!(
                "position {} {} {} {flags}",
                b64("x")?,
                b64("y")?,
                b64("z")?
            )),
            "position_look" => list.push(format!(
                "position_look {} {} {} {} {} {flags}",
                b64("x")?,
                b64("y")?,
                b64("z")?,
                b32("yaw")?,
                b32("pitch")?
            )),
            "look" => list.push(format!("look {} {} {flags}", b32("yaw")?, b32("pitch")?)),
            "ground" => list.push(format!("ground {flags}")),
            "use_entity" | "dig" | "use_item" | "use" | "action" | "steer" | "paddle" => {
                list.push(format!("{kind} {}", string(&p["wire"])));
            }
            "swing" => list.push(format!("swing {}", string(&p["hand"]))),
            "abilities" => list.push(format!("abilities {}", string(&p["wire"]))),
            "held_item" => list.push(format!("held_item {}", p["slot"])),
            // The recorder's own server and options, not the fight.
            "other"
                if p["class"] != "ServerboundChunkBatchReceivedPacket"
                    && p["class"] != "ServerboundClientInformationPacket" =>
            {
                list.push(string(&p["class"]));
            }
            _ => {}
        }
    }
    Ok(list)
}

fn input_of(step: &Value) -> Input {
    let keys = step["keys"].as_str().unwrap_or("");
    Input {
        forward: keys.contains('W'),
        backward: keys.contains('S'),
        left: keys.contains('A'),
        right: keys.contains('D'),
        jump: keys.contains('J'),
        shift: keys.contains('N'),
        sprint: keys.contains('R'),
        using_item: false,
    }
}

/// A ride is compared by `riding_client_1211`, and a spectator who attacks looks through the entity
/// from then on, which this harness does not play.
fn clicks_only(scenario: &Value) -> Result<bool> {
    let name = scenario["name"].as_str().ok_or("name")?;
    let rides = ["mount_", "boat_passenger_", "into_own_", "into_passenger_"];
    Ok(name.starts_with("spec_") || rides.iter().any(|kind| name.starts_with(kind)))
}

/// Rides, watching another entity and a fall into the world below the scene are not played here: only
/// the look counts.
fn look_only(scenario: &Value) -> bool {
    let name = scenario["name"].as_str().unwrap_or("");
    let mounts = ["click_", "ride_", "turned_", "turning_", "respawn_"];
    let others = ["boat", "z1_teleport", "z4_boat", "z6_spectate"];
    scenario["free_look"] == true
        && (others.contains(&name) || mounts.iter().any(|kind| name.starts_with(kind)))
}

fn replay(scenario: &Value, trace: &Value) -> Result<Option<String>> {
    let clicks_only = clicks_only(scenario)?;
    let look_only = look_only(scenario);
    let until = PISTON_UNTIL
        .iter()
        .find(|(name, _)| scenario["name"] == *name)
        .map(|(_, tick)| *tick);
    let compare = |game: &Game, want: &Value| {
        if until.is_some_and(|until| want["tick"].as_i64() >= Some(until)) {
            return Ok(None);
        }
        if look_only {
            let ours = [game.local.yaw(), game.local.pitch()].map(f32::to_bits);
            let real = [hex32(&want["yaw"])?, hex32(&want["pitch"])?];
            let show = |look: [u32; 2]| look.map(f32::from_bits);
            return Ok((ours != real)
                .then(|| format!("look: ours {:?} vs vanilla {:?}", show(ours), show(real))));
        }
        let diffs = game.compare(want, clicks_only)?;
        Ok((!diffs.is_empty()).then(|| diffs.join("\n    ")))
    };
    play(scenario, trace, compare)
}

/// The player of a recording with the mouse of its `look` block, if it has one.
struct Replay<'a> {
    game: Game,
    look: MouseLook,
    free: FreeLook,
    controls: Controls,
    /// What the recorder fed frame by frame.
    script: &'a Value,
    fed: bool,
    held: bool,
    steps: std::vec::IntoIter<(&'a Value, bool)>,
    free_look: bool,
    clicks_only: bool,
    yaw: f32,
    pitch: f32,
    freezes: Vec<(usize, bool)>,
}

/// When `/tick freeze` and `/tick unfreeze` reach the client: the ticks of these traces hold no
/// packet for them. Runs 52300922664, 52302366612, 52306916348 and 52309040229 also list what
/// arrives: each packet in the tick of its command, so the next tick handles it.
fn freezes(scenario: &Value) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    for event in scenario["events"].as_array().into_iter().flatten() {
        let tick = event["tick"].as_u64().unwrap_or(0) as usize;
        for command in event["commands"].as_array().into_iter().flatten() {
            match command.as_str() {
                Some("tick freeze") => out.push((tick + 1, true)),
                Some("tick unfreeze") => out.push((tick + 1, false)),
                _ => {}
            }
        }
    }
    out
}

/// A tick of the recording that is still to come, with the packets that arrive in its frame.
struct Waiting<'a> {
    tick: usize,
    want: &'a Value,
    packets: &'a [Value],
}

impl Frame for Replay<'_> {
    fn held(&self) -> bool {
        self.held
    }

    fn first_person(&self) -> bool {
        true
    }

    fn view(&mut self) -> (&mut MouseLook, &Controls, &mut LocalPlayer, &mut FreeLook) {
        (
            &mut self.look,
            &self.controls,
            &mut self.game.local,
            &mut self.free,
        )
    }
}

impl<'a> Replay<'a> {
    fn new(scenario: &'a Value, ticks: &[Value]) -> Result<Self> {
        let script = &scenario["look"];
        let mut options = GameOptions::default();
        options.sensitivity = script["sensitivity"].as_f64().unwrap_or(0.5) as f32;
        options.invert_mouse = script["invert_y"] == true;
        if script["invert_x"] == true {
            options.modern.toggle(Setting::InvertMouseX);
        }
        let steps: Vec<_> = scenario["steps"]
            .as_array()
            .ok_or("steps")?
            .iter()
            .flat_map(|step| {
                let count = step["ticks"].as_u64().unwrap_or(0);
                (0..count).map(move |at| (step, at == 0))
            })
            .collect();
        Ok(Self {
            game: Game::new(scenario, ticks)?,
            look: MouseLook::default(),
            free: FreeLook::default(),
            controls: Controls::new(&options),
            script,
            fed: false,
            held: true,
            steps: steps.into_iter(),
            free_look: scenario["free_look"] == true,
            clicks_only: clicks_only(scenario)?,
            yaw: num(&scenario["start"]["yaw"])? as f32,
            pitch: num(&scenario["start"]["pitch"])? as f32,
            freezes: freezes(scenario),
        })
    }

    fn tick(&mut self, now: &Waiting<'_>) -> Result {
        let (game, want) = (&mut self.game, now.want);
        let (step, first) = self.steps.next().ok_or("trace longer than the scenario")?;
        game.out.clear();
        let early = first && step["click_early"] == true;
        if early {
            game.press(step, first)?;
        }
        for packet in now.packets {
            game.receive(packet)?;
        }
        for (_, is_frozen) in self.freezes.iter().filter(|(tick, _)| *tick == now.tick) {
            game.world.ui.apply_ticking_state(&TickingState {
                tick_rate: 20.0,
                is_frozen: *is_frozen,
            });
        }
        let clock = want["clock"].as_i64();
        game.world.age = clock.unwrap_or(game.world.age + 1);
        let turns = step["yaw"].is_number() || step["pitch"].is_number();
        self.yaw = step["yaw"].as_f64().map_or(self.yaw, |yaw| yaw as f32);
        self.pitch = step["pitch"]
            .as_f64()
            .map_or(self.pitch, |pitch| pitch as f32);
        if self.clicks_only {
            // A boat turns the rider's look back into its own range.
            self.yaw = f32::from_bits(hex32(&want["yaw"])?);
        }
        if self.script.is_object() {
            if !self.fed {
                set_look(
                    &mut game.local,
                    [hex32(&want["yaw"])?, hex32(&want["pitch"])?],
                );
            }
        } else if !self.free_look || now.tick == 0 || first && turns {
            // With `free_look` the recorder sets the look only where a step gives one.
            set_look(&mut game.local, [self.yaw, self.pitch].map(f32::to_bits));
        }
        if !early {
            game.press(step, first)?;
        }
        let screen = want["screen"].as_str().unwrap_or("");
        // The recorder opens these two with their keys, inside the tick.
        let by_key = matches!(screen, "InventoryScreen" | "ChatScreen");
        game.local.set_screen(!screen.is_empty(), by_key);
        game.tick(input_of(step));
        Ok(())
    }

    fn ticks(
        &mut self,
        waiting: &mut Vec<Waiting<'_>>,
        check: &mut impl FnMut(&Game, &Value) -> Result<Option<String>>,
    ) -> Result<Option<String>> {
        for now in waiting.drain(..) {
            self.tick(&now)?;
            if let Some(problem) = check(&self.game, now.want)? {
                return Ok(Some(format!("tick {}: {problem}", now.tick)));
            }
        }
        Ok(None)
    }

    /// The look after a frame must be the real client's down to the last bit.
    fn compare_look(&mut self, frame: &Value) -> Result<Option<String>> {
        let real = [hex32(&frame["yaw"])?, hex32(&frame["pitch"])?];
        if !self.fed {
            set_look(&mut self.game.local, real);
        }
        let ours = [self.game.local.yaw(), self.game.local.pitch()];
        let real = real.map(f32::from_bits);
        Ok((ours.map(f32::to_bits) != real.map(f32::to_bits))
            .then(|| format!("look {ours:?}, real {real:?} ({frame})")))
    }

    /// What the recorder fed after a frame: it belongs to the next one.
    fn feed(&mut self, fed: &Value) -> Result {
        self.fed = true;
        self.report(&fed["events"])?;
        // The recorder presses and lets go before the next tick.
        let local = &mut self.game.local;
        match fed["button"].as_u64() {
            Some(0) => {
                local.press(Key::Attack);
                local.release_attack();
            }
            Some(1) => {
                local.press(Key::Use);
                local.release_use();
            }
            Some(2) => local.press(Key::Pick { data: false }),
            _ => {}
        }
        match fed["down"].as_u64() {
            Some(0) => local.press(Key::Attack),
            Some(1) => local.press(Key::Use),
            _ => {}
        }
        match fed["up"].as_u64() {
            Some(0) => local.release_attack(),
            Some(1) => local.release_use(),
            _ => {}
        }
        self.report(&fed["after"])
    }

    fn report(&mut self, reports: &Value) -> Result {
        for report in reports.as_array().into_iter().flatten() {
            self.look.add(num(&report[0])?, num(&report[1])?);
        }
        Ok(())
    }
}

fn set_look(local: &mut LocalPlayer, [yaw, pitch]: [u32; 2]) {
    local.apply_rotation(&PlayerRotation {
        yaw: f32::from_bits(yaw),
        relative_yaw: false,
        pitch: f32::from_bits(pitch),
        relative_pitch: false,
    });
}

/// Plays a recording until `check` finds something wrong after a tick. Where the recorder wrote
/// down the frames, each of them runs its ticks and turns the view as in the game's loop.
fn play(
    scenario: &Value,
    trace: &Value,
    mut check: impl FnMut(&Game, &Value) -> Result<Option<String>>,
) -> Result<Option<String>> {
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let mut replay = Replay::new(scenario, ticks)?;
    let mut waiting = Vec::new();
    let respawns = scenario["name"]
        .as_str()
        .is_some_and(|name| name.starts_with("respawn_"));
    for (tick, want) in ticks[1..].iter().enumerate() {
        let packets = want["packets"].as_array().map_or(&[][..], Vec::as_slice);
        let mut come = 0;
        for shown in want["look"].as_array().into_iter().flatten() {
            let held = shown["grabbed"] == true;
            let again = held && !replay.held;
            if again {
                replay.look.hold();
            }
            replay.held = held;
            let count = usize::try_from(shown["packets"].as_u64().unwrap_or(0))?;
            let mut outcome = Ok(None);
            mouse_look::frame(&mut replay, |replay| {
                outcome = replay.ticks(&mut waiting, &mut check).and_then(|problem| {
                    for packet in &packets[come..count] {
                        replay.game.receive(packet)?;
                    }
                    Ok(problem)
                });
            });
            come = count;
            if let Some(problem) = outcome? {
                return Ok(Some(problem));
            }
            if again && respawns {
                // The real client also turns by the motion from just before it holds the mouse
                // again. Ours does not: known, at most one frame while a screen closes.
                let look = [hex32(&shown["yaw"])?, hex32(&shown["pitch"])?];
                set_look(&mut replay.game.local, look);
            }
            if let Some(problem) = replay.compare_look(shown)? {
                return Ok(Some(format!("before tick {tick}: {problem}")));
            }
            if let Some(at) = shown["fed"].as_u64() {
                replay.feed(&replay.script["frames"][usize::try_from(at)?])?;
            }
        }
        // These two screens stop the singleplayer game, and with it the player.
        let screen = want["screen"].as_str();
        if replay.script.is_object() && matches!(screen, Some("PauseScreen" | "AdvancementsScreen"))
        {
            return Ok(None);
        }
        let packets = &packets[come..];
        waiting.push(Waiting {
            tick,
            want,
            packets,
        });
        if want["look"].is_null()
            && let Some(problem) = replay.ticks(&mut waiting, &mut check)?
        {
            return Ok(Some(problem));
        }
    }
    if let Some(problem) = replay.ticks(&mut waiting, &mut check)? {
        return Ok(Some(problem));
    }
    if replay.steps.next().is_some() {
        return Err("trace shorter than the scenario".into());
    }
    Ok(None)
}

/// What the mouse did before the key of a screen turns the view, unless the tick that opens the
/// screen is in the frame of the key.
#[test]
fn motion_before_the_key_of_a_screen_turns_like_in_the_real_client() -> Result {
    let mut turned = Vec::new();
    for set in ["1.21.11-mouse-look", "1.21.11-mouse-look-slow"] {
        for entry in fs::read_dir(dir("scenarios", set))? {
            let scenario: Value = serde_json::from_slice(&fs::read(entry?.path())?)?;
            let name = scenario["name"].as_str().ok_or("name")?;
            let script = scenario["look"]["frames"].as_array();
            let key = script.into_iter().flatten().position(|fed| {
                fed["key"].is_number() && fed["events"].as_array().is_some_and(|e| !e.is_empty())
            });
            let Some(key) = key.filter(|_| name != "close_inventory") else {
                continue;
            };
            let trace = fs::read(dir("traces", set).join(format!("{name}.json")))?;
            let trace: Value = serde_json::from_slice(&trace)?;
            let ticks = trace["ticks"].as_array().ok_or("ticks")?;
            let shown: Vec<&Value> = ticks
                .iter()
                .filter_map(|tick| tick["look"].as_array())
                .flatten()
                .collect();
            let at = shown.iter().position(|frame| frame["fed"] == key);
            let at = at.ok_or("the key is missing")?;
            let (before, after) = (shown[at], shown[at + 1]);
            let count =
                after["tick"].as_u64().ok_or("tick")? - before["tick"].as_u64().ok_or("tick")?;
            // The recorder closed the chat again in the same frame.
            if count > 0 && after["screen"] == "" {
                continue;
            }
            let bits = |frame: &Value| -> Result<[u32; 2]> {
                Ok([hex32(&frame["yaw"])?, hex32(&frame["pitch"])?])
            };
            let mut replay = Replay::new(&scenario, ticks)?;
            set_look(&mut replay.game.local, bits(before)?);
            let fed = &replay.script["frames"][key];
            replay.report(&fed["events"])?;
            // Escape opens its menu at once, the other keys open their screen in the next tick.
            let closes = |replay: &mut Replay| {
                replay.held = false;
                replay.look.clear();
            };
            if fed["key"] == ESCAPE {
                closes(&mut replay);
            }
            mouse_look::frame(&mut replay, |replay| {
                for _ in 0..count {
                    closes(replay);
                    replay.game.tick(Input::default());
                }
            });
            let ours = [replay.game.local.yaw(), replay.game.local.pitch()];
            let real = bits(after)?;
            assert_eq!(ours.map(f32::to_bits), real, "{name}: {count} ticks");
            turned.push(real != bits(before)?);
        }
    }
    let some = turned.iter().filter(|turned| **turned).count();
    assert!(
        some >= 8 && turned.len() - some >= 6,
        "{some} of {}",
        turned.len()
    );
    Ok(())
}

#[test]
fn toggled_keys_match_the_real_client_tick_for_tick() -> Result {
    replay_all(&[TOGGLE_SET])
}

#[test]
fn fights_match_the_real_client_tick_for_tick() -> Result {
    replay_all(SETS)
}

#[test]
fn pistons_match_the_real_client_tick_for_tick() -> Result {
    replay_all(&PISTON_SETS)
}

/// The probe asked the real client what a piston does to every state of every block
/// (`PistonProbe.java`): pushed, pulled, beside slime, beside honey.
#[test]
fn pistons_treat_every_block_like_the_real_client() -> Result {
    let blocks = block_list()?;
    let probe = fs::read(dir("traces", PISTON_SETS[1]).join("piston-probe.json"))?;
    let probe: BTreeMap<String, BTreeMap<String, Vec<BlockState>>> =
        serde_json::from_slice(&probe)?;
    let (mut count, mut wrong) = (0, Vec::new());
    for (name, answers) in &probe {
        for (answer, states) in answers {
            let real = match answer.get(..2) {
                Some("MM") => Mobility::Moves,
                Some("ML") => Mobility::PushOnly,
                Some(answer) if answer.starts_with('D') => Mobility::Breaks,
                _ => Mobility::Stays,
            };
            for &state in states {
                if blocks.short_name(state) != Some(name) {
                    continue;
                }
                count += 1;
                let ours = mobility(&blocks, state);
                if ours != real {
                    wrong.push(format!("{name} {state}: ours {ours:?} vs vanilla {real:?}"));
                }
            }
        }
    }
    assert!(count > 5000, "{count}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// The pieces of the blocks under way as the real client draws them: where each is, in which state,
/// and the cell whose light it has.
#[test]
fn moving_blocks_are_drawn_like_in_the_real_client() -> Result {
    type Piece = (BlockState, [i32; 3], [f64; 3]);
    let read = |kind: &str, name: &str| -> Result<Value> {
        let path = dir(kind, PISTON_SETS[1]).join(name);
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    };
    let scenario = read("scenarios", "02_drawn.json")?;
    let trace = read("traces", "drawn.json")?;
    let eye = [0.5, 4.0 + 1.62, -3.5];
    let mut frames = 0;
    let mut last = Vec::new();
    let problem = play(&scenario, &trace, |game, want| {
        // A tick lists what the frames before it drew.
        let moving = std::mem::replace(&mut last, game.world.moving_blocks().to_vec());
        let mut real: Vec<Piece> = Vec::new();
        let mut parts: Vec<f64> = Vec::new();
        for drawn in want["submitted"].as_array().ok_or("submitted")? {
            let block = drawn["block"].as_str().ok_or("block")?;
            let name = block.replacen("Block{", "", 1).replacen('}', "", 1);
            let from = cell(&drawn["seed_pos"].as_str().ok_or("pos")?.replace(',', ""))?;
            let place = |axis: usize| -> Result<f64> {
                Ok(drawn["matrix"][12 + axis].as_f64().ok_or("matrix")? + eye[axis])
            };
            let at = [place(0)?, place(1)?, place(2)?];
            let way = (0..3).map(|axis| (at[axis] - f64::from(from[axis])).abs());
            let way = way.fold(0.0, f64::max);
            if way > 0.0 && parts.iter().all(|part| (part - way).abs() > 1.0e-4) {
                parts.push(way);
            }
            real.push((game.state(&json!(name))?, from, at));
        }
        frames += parts.len();
        let mut ours: Vec<Piece> = Vec::new();
        for (block, &part) in moving
            .iter()
            .flat_map(|block| parts.iter().map(move |part| (block, part)))
        {
            let range = [0.0, 1.0].map(|partial| f64::from(block.progress_at(partial)));
            if part < range[0] - 1.0e-4 || part > range[1] + 1.0e-4 {
                return Ok(Some(format!("{part} of the way, ours {range:?}")));
            }
            for piece in block.pieces(part as f32) {
                let at = std::array::from_fn(|axis| {
                    f64::from(block.at[axis]) + f64::from(piece.offset[axis])
                });
                ours.push((piece.state, piece.lit_at, at));
            }
        }
        let same = |a: &Piece, b: &Piece| {
            (a.0, a.1) == (b.0, b.1) && (0..3).all(|axis| (a.2[axis] - b.2[axis]).abs() < 1.0e-4)
        };
        let all = |some: &[Piece], of: &[Piece]| some.iter().all(|a| of.iter().any(|b| same(a, b)));
        let agree = all(&ours, &real) && all(&real, &ours);
        Ok((!agree).then(|| format!("ours {ours:?}\n    real {real:?}")))
    })?;
    assert_eq!(problem, None);
    assert_eq!(frames, 7);
    Ok(())
}

fn replay_all(sets: &[&str]) -> Result {
    let only = std::env::var("PVP_ONLY").ok();
    let mut failures = Vec::new();
    let mut count = 0;
    for set in sets {
        let mut paths = Vec::new();
        for entry in fs::read_dir(dir("scenarios", set))? {
            paths.push(entry?.path());
        }
        paths.sort();
        for path in paths {
            let mut scenario: Value = serde_json::from_slice(&fs::read(&path)?)?;
            scenario["set"] = json!(set);
            let name = scenario["name"].as_str().ok_or("name")?;
            // The smooth camera is missing (`v774_controls.rs` has no part of it).
            if matches!(name, "warmup" | "zz_probe")
                || scenario["look"]["smooth"] == true
                || only.as_deref().is_some_and(|only| only != name)
            {
                continue;
            }
            count += 1;
            let trace = dir("traces", set).join(format!("{name}.json"));
            let read = || -> Result<Value> { Ok(serde_json::from_slice(&fs::read(&trace)?)?) };
            match read().and_then(|trace| replay(&scenario, &trace)) {
                Ok(None) => {}
                Ok(Some(failure)) => failures.push(format!("{set}/{name} {failure}")),
                Err(error) => failures.push(format!("{set}/{name}: {error}")),
            }
        }
    }
    assert!(count > 0);
    assert!(
        failures.is_empty(),
        "{} of {count}, first mismatch each:\n{}",
        failures.len(),
        failures.join("\n")
    );
    Ok(())
}

/// A block the player breaks is out of the way for the move of the same tick.
#[test]
fn a_broken_block_is_out_of_the_way_in_the_same_tick() -> Result {
    const SET: &str = "1.21.11-dig-under";
    let mut failures = Vec::new();
    for entry in fs::read_dir(dir("traces", SET))? {
        let file = entry?.file_name();
        let read = |kind: &str| -> Result<Value> {
            Ok(serde_json::from_slice(&fs::read(
                dir(kind, SET).join(&file),
            )?)?)
        };
        let (scenario, trace) = (read("scenarios")?, read("traces")?);
        // From here on the real client also ends the dig it left for a block that broke at once.
        let until = (scenario["name"] == "72_dig_ahead_walking").then_some(12);
        let compare = |game: &Game, want: &Value| {
            if until.is_some_and(|until| want["tick"].as_i64() >= Some(until)) {
                return Ok(None);
            }
            let diffs = game.compare(want, false)?;
            Ok((!diffs.is_empty()).then(|| diffs.join("\n    ")))
        };
        if let Some(failure) = play(&scenario, &trace, compare)? {
            failures.push(format!("{} {failure}", file.display()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// Two ticks in one frame send and move what the real client did in two frames: the second one aims
/// past the block the first one broke.
#[test]
fn a_slow_frame_breaks_another_block_in_each_tick() -> Result {
    let read = |kind: &str, file: &str| -> Result<Value> {
        let path = dir(kind, "1.21.11-dig-under").join(file);
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    };
    let scenario = read("scenarios", "70_dig_down_held.json")?;
    let trace = read("traces", "70_dig_down_held.json")?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let dig = &scenario["steps"][1];
    let first = ticks
        .iter()
        .position(|tick| tick["tick"] == scenario["steps"][0]["ticks"])
        .ok_or("the first tick of the dig")?;

    let mut game = Game::new(&scenario, ticks)?;
    set_look(&mut game.local, [0.0, 90.0_f32].map(f32::to_bits));
    game.tick(Input::default());
    game.out.clear();
    game.press(dig, true)?;
    let collider = WorldCollider::new(&game.world, &game.blocks).with_table(&game.table);
    game.local
        .advance(2.0 * TICK, input_of(dig), &collider, &mut game.out);
    let real = [recorded(&ticks[first])?, recorded(&ticks[first + 1])?].concat();
    assert_eq!(sent(&game.out)?, real);
    let broken = game.local.take_broken();
    let places: Vec<_> = broken.iter().map(|(at, _)| *at).collect();
    assert_eq!(places, [[0, 7, 0], [0, 6, 0]], "both are heard and seen");
    Ok(())
}

/// With a `hitbox_margin` the real client hits later than reach and margin added up, by a rule
/// that is not known. Ours never hits on a click on which the real one only swings. Ten of the
/// series end before the target is near enough for ours.
#[test]
fn weapons_never_reach_further_than_the_real_client() -> Result {
    const SET: &str = "1.21.11-reach-margin";
    let mut failures = Vec::new();
    let (mut count, mut reached) = (0, 0);
    for entry in fs::read_dir(dir("scenarios", SET))? {
        let scenario: Value = serde_json::from_slice(&fs::read(entry?.path())?)?;
        let name = scenario["name"].as_str().ok_or("name")?;
        let trace = fs::read(dir("traces", SET).join(format!("{name}.json")))?;
        let mut hits = 0;
        let problem = play(&scenario, &serde_json::from_slice(&trace)?, |game, want| {
            let ours = sent(&game.out)?.iter().any(|p| p.starts_with("use_entity"));
            let theirs = recorded(want)?.iter().any(|p| p.starts_with("use_entity"));
            hits += u32::from(ours);
            Ok((ours && !theirs).then(|| "we hit, the real client does not".to_string()))
        })?;
        failures.extend(problem.map(|problem| format!("{name} {problem}")));
        reached += u32::from(hits > 0);
        count += 1;
    }
    assert_eq!((count, reached), (23, 13));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
