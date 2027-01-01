//! Types the recorded commands (`1.21.11-own-commands`, run 52155847355) into an own world and
//! compares what the server answers.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use mako_integrated_server::v774::{
    FlatBlocks, ItemPatch, LocalConnection, LocalServer, SavedContainerV774, SavedItemV774,
    SavedSlotV774, SavesV774, ServerConfig, WorldTypeV774, read_containers, write_containers,
};
use mako_integrated_server::{GameMode, now_ms};
use mako_protocol::packet::{Handshake, NextState, Packet, packet_id};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::configuration::clientbound as cfg_cb;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::entities::clientbound::{CloseContainer, OpenScreen, SpawnEntity};
use mako_protocol::v774::entities::serverbound::{ContainerClick, PlayerAction, UseItemOn};
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::clientbound::SectionBlocksUpdate;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_world_v774::{BlockRegistry, ItemRegistry};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(10);
/// The recorder's player.
const NAME: &str = "MakoOracle";
const UUID: u128 = 0xe6fe_4328_f877_35aa_9a44_1529_4b77_b1e6;

/// A property, its values and the one a placed block has (`1.21.11-chat-line/command-names.json` and
/// `1.21.11-command-states`).
type Property = (&'static str, &'static [&'static str], &'static str);

const FACING: Property = ("facing", &["north", "south", "west", "east"], "north");
const HALF: Property = ("half", &["top", "bottom"], "bottom");
const WATERLOGGED: Property = ("waterlogged", &["true", "false"], "false");
const CHEST_PROPERTIES: &[Property] = &[
    FACING,
    ("type", &["single", "left", "right"], "single"),
    WATERLOGGED,
];

/// Their states are numbered in this order, from 0.
const BLOCKS: &[(&str, &[Property])] = &[
    ("air", &[]),
    ("stone", &[]),
    ("grass_block", &[]),
    ("dirt", &[]),
    ("bedrock", &[]),
    ("gold_block", &[]),
    ("chest", CHEST_PROPERTIES),
    ("trapped_chest", CHEST_PROPERTIES),
    (
        "oak_stairs",
        &[
            FACING,
            HALF,
            (
                "shape",
                &[
                    "straight",
                    "inner_left",
                    "inner_right",
                    "outer_left",
                    "outer_right",
                ],
                "straight",
            ),
            WATERLOGGED,
        ],
    ),
    (
        "oak_trapdoor",
        &[
            FACING,
            HALF,
            ("open", &["true", "false"], "false"),
            ("powered", &["true", "false"], "false"),
            WATERLOGGED,
        ],
    ),
    ("oak_log", &[("axis", &["x", "y", "z"], "y")]),
    (
        "snow",
        &[("layers", &["1", "2", "3", "4", "5", "6", "7", "8"], "1")],
    ),
];

fn block_registry() -> BlockRegistry {
    let mut report = serde_json::Map::new();
    let mut id = 0;
    for (name, properties) in BLOCKS {
        let mut states = vec![serde_json::Map::new()];
        for (key, values, _) in *properties {
            let with = |state: &serde_json::Map<String, Value>, value: &&str| {
                let mut state = state.clone();
                state.insert((*key).into(), json!(value));
                state
            };
            states = states
                .iter()
                .flat_map(|state| values.iter().map(move |value| with(state, value)))
                .collect();
        }
        let states: Vec<Value> = states
            .into_iter()
            .map(|state| {
                let default = properties
                    .iter()
                    .all(|(key, _, value)| state[*key] == *value);
                id += 1;
                json!({"id": id - 1, "default": default, "properties": state})
            })
            .collect();
        report.insert(format!("minecraft:{name}"), json!({ "states": states }));
    }
    BlockRegistry::from_blocks_report(&serde_json::to_vec(&report).unwrap()).unwrap()
}

const ITEMS_REPORT: &[u8] = br#"{
    "minecraft:stone": {"components": {"minecraft:item_name": {"translate": "block.minecraft.stone"}, "minecraft:max_stack_size": 64}},
    "minecraft:diamond": {"components": {"minecraft:item_name": {"translate": "item.minecraft.diamond"}, "minecraft:max_stack_size": 64}},
    "minecraft:chest": {"components": {"minecraft:item_name": {"translate": "block.minecraft.chest"}, "minecraft:max_stack_size": 64}},
    "minecraft:apple": {"components": {"minecraft:item_name": {"translate": "item.minecraft.apple"}, "minecraft:max_stack_size": 64}}
}"#;

fn serve(dir: &std::path::Path, mode: GameMode, commands: Option<bool>) -> LocalServer {
    let folder = create(dir, mode, commands);
    open(dir, &folder, ServerConfig::default())
}

fn create(dir: &std::path::Path, mode: GameMode, commands: Option<bool>) -> String {
    let saves = SavesV774::new(Some(dir.join("saves")));
    let (folder, _) = saves
        .create("Test", 0, mode, WorldTypeV774::Flat, now_ms())
        .unwrap();
    if let Some(commands) = commands {
        saves.set_commands(&folder, commands).unwrap();
    }
    folder
}

fn open(dir: &std::path::Path, folder: &str, config: ServerConfig) -> LocalServer {
    let saves = SavesV774::new(Some(dir.join("saves")));
    let blocks = Arc::new(block_registry());
    let items = Arc::new(ItemRegistry::from_items_report(ITEMS_REPORT).unwrap());
    let target = saves.open_locked(folder, blocks.clone(), items).unwrap();
    let config = ServerConfig {
        one_player: true,
        ..config
    };
    LocalServer::spawn_saved(config, FlatBlocks::from_registry(&blocks), target).unwrap()
}

struct Client(LocalConnection);

impl Client {
    fn send(&self, packet: &impl Packet) {
        self.0.send(packet.encode().unwrap()).unwrap();
    }

    fn join(server: &LocalServer) -> Self {
        Self::join_as(server, NAME, UUID)
    }

    fn join_as(server: &LocalServer, name: &str, uuid: u128) -> Self {
        let client = Self(server.connect().unwrap());
        client.send(&Handshake {
            protocol_version: PROTOCOL,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        });
        client.send(&LoginStart {
            name: name.into(),
            uuid,
        });
        LoginSuccess::decode(&client.0.recv_timeout(WAIT).unwrap()).unwrap();
        client.send(&LoginAcknowledged);
        loop {
            let payload = client.0.recv_timeout(WAIT).unwrap();
            match packet_id(&payload).unwrap() {
                cfg_cb::KnownPacks::ID => {
                    client.send(&cfg_sb::ClientInformation::default());
                    client.send(&cfg_sb::KnownPacks { packs: Vec::new() });
                }
                cfg_cb::FinishConfiguration::ID => break,
                _ => {}
            }
        }
        client.send(&cfg_sb::AcknowledgeFinishConfiguration);
        // Without what a new world hands out, and past everything the join sends.
        client.run("clear");
        client
    }

    /// Everything that comes for a command; `list` behind it marks the end.
    fn run(&self, typed: &str) -> Vec<Vec<u8>> {
        for command in [typed, "list"] {
            self.send(&play_sb::ChatCommand {
                command: command.into(),
            });
        }
        let mut came = Vec::new();
        loop {
            let payload = self.0.recv_timeout(WAIT).unwrap();
            if chat(&payload).is_some_and(|line| {
                line.get("translate").and_then(Nbt::as_str) == Some("commands.list.players")
            }) {
                return came;
            }
            came.push(payload);
        }
    }
}

fn chat(payload: &[u8]) -> Option<Nbt> {
    (packet_id(payload).unwrap() == play_cb::SystemChat::ID)
        .then(|| play_cb::SystemChat::decode(payload).unwrap().content)
}

/// A text without the ways to write the same one: a part in a mixed list is wrapped in a compound
/// with an empty name, and a plain text can be a string.
fn plain(nbt: &Nbt) -> String {
    match nbt {
        Nbt::Compound(entries) => {
            if let [(name, inner)] = &entries[..]
                && (name.is_empty() || name == "text")
            {
                return plain(inner);
            }
            let sorted: BTreeMap<&str, String> = entries
                .iter()
                .map(|(name, inner)| match (name.as_str(), inner) {
                    // Every summoned mob has its own id.
                    ("uuid", Nbt::IntArray(ids)) => ("uuid", ids.len().to_string()),
                    ("insertion", Nbt::String(id)) if id.len() == 36 => ("insertion", "id".into()),
                    (name, inner) => (name, plain(inner)),
                })
                .collect();
            format!("{sorted:?}")
        }
        Nbt::List(list) => format!("{:?}", list.iter().map(plain).collect::<Vec<_>>()),
        other => format!("{other:?}"),
    }
}

const ANSWERS: &str = "1.21.11-own-commands/answers.json";

struct Row {
    typed: String,
    answers: Vec<String>,
    /// What was at some places afterwards.
    blocks: Vec<([i32; 3], String)>,
}

fn recorded(file: &str, scene: &str) -> Vec<Row> {
    let traces = concat!(env!("CARGO_MANIFEST_DIR"), "/../mako-difftest/traces");
    let path = std::path::Path::new(traces).join(file);
    let all: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let rows = all[scene].as_array().unwrap().iter().map(|row| {
        let lines = row["answers"].as_array().unwrap().iter().map(|wire| {
            let wire = wire.as_str().unwrap();
            let mut payload = vec![u8::try_from(play_cb::SystemChat::ID).unwrap()];
            payload.extend(
                (0..wire.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&wire[i..i + 2], 16).unwrap()),
            );
            plain(&chat(&payload).unwrap())
        });
        let blocks = row["blocks"].as_object().into_iter().flatten();
        let blocks = blocks.map(|(place, state)| {
            let place: Vec<i32> = place.split(' ').map(|v| v.parse().unwrap()).collect();
            let state = format!("minecraft:{}", state.as_str().unwrap());
            (place.try_into().unwrap(), state)
        });
        Row {
            typed: row["typed"].as_str().unwrap().to_string(),
            answers: lines.collect(),
            blocks: blocks.collect(),
        }
    });
    rows.collect()
}

/// Commands ours does not have, or whose answer holds the clock of the recording.
fn compared(typed: &str) -> bool {
    let name = typed.split(' ').next().unwrap();
    !matches!(
        name,
        "enchant" | "effect" | "gamerule" | "spawnpoint" | "setworldspawn" | "list" // The recorded player had fallen back to the ground before `tp ~ ~1 ~`; this one floats.
    ) && !["time add", "time query", "say", "me ", "tp ~"]
        .iter()
        .any(|start| typed.starts_with(start))
}

fn replay(file: &str, scene: &str) -> usize {
    replay_after(&[], file, scene)
}

fn replay_after(before: &[&str], file: &str, scene: &str) -> usize {
    let temp = tempfile::tempdir().unwrap();
    let server = serve(temp.path(), GameMode::Survival, Some(true));
    let client = Client::join(&server);
    for typed in before {
        client.run(typed);
    }
    let names = block_registry();
    let mut count = 0;
    let mut wrong = Vec::new();
    for row in recorded(file, scene) {
        let typed = row.typed;
        if !compared(&typed) {
            // `list` marks the end of every answer, so it cannot stand alone.
            if typed != "list" {
                client.run(&typed);
            }
            continue;
        }
        let came = client.run(&typed);
        let ours: Vec<String> = came
            .iter()
            .filter_map(|payload| chat(payload))
            .map(|line| plain(&line))
            .collect();
        if ours != row.answers {
            let real = row.answers;
            wrong.push(format!("/{typed}\n  ours {ours:?}\n  real {real:?}"));
        }
        for ([x, y, z], real) in row.blocks {
            let state = server.block(x, y, z).unwrap().unwrap();
            let ours = names.state_name(state).unwrap();
            if ours != real {
                wrong.push(format!("/{typed}\n  {x} {y} {z}: ours {ours}, real {real}"));
            }
        }
        count += 1;
    }
    server.shutdown().unwrap();
    assert!(wrong.is_empty(), "{scene}:\n{}", wrong.join("\n"));
    count
}

#[test]
fn commands_answer_like_the_real_server() {
    let counts = ["mode", "time", "items", "world"].map(|scene| replay(ANSWERS, scene));
    assert_eq!(counts, [11, 13, 15, 16]);
    // Run 52177251734 (`1.21.11-setblock-contents`).
    let scenes = [
        ("limits", 4),
        ("setblock_replace", 3),
        ("setblock_explicit", 2),
        ("setblock_destroy", 3),
        ("setblock_destroy_stone", 2),
        ("setblock_keep", 4),
        ("setblock_turned", 5),
        ("setblock_strict", 2),
        ("setblock_turn_destroy", 2),
        ("setblock_same_destroy", 4),
        ("setblock_air_destroy", 2),
    ];
    for (scene, count) in scenes {
        assert_eq!(replay(ANSWERS, scene), count, "{scene}");
    }
}

#[test]
fn fill_answers_like_the_real_server() {
    assert_eq!(replay("1.21.11-own-worlds/fill.json", "fill"), 21);
}

const STATES: &str = "1.21.11-command-states/answers.json";

/// Run 53166328107 (`1.21.11-command-states`), on its floor of stone.
fn states_answer(scenes: &[(&str, usize)]) {
    for (scene, count) in scenes {
        let floor = ["fill 0 3 0 8 3 8 stone"];
        assert_eq!(replay_after(&floor, STATES, scene), *count, "{scene}");
    }
}

#[test]
fn a_placed_block_needs_only_the_properties_that_differ() {
    states_answer(&[("place", 31), ("fill", 13)]);
}

#[test]
fn a_filter_means_any_value_of_a_property_it_leaves_out() {
    states_answer(&[("filter", 33)]);
}

#[test]
fn a_wrong_block_state_is_marked_where_it_is_wrong() {
    states_answer(&[("place_errors_1", 24), ("place_errors_2", 23)]);
}

#[test]
fn a_wrong_filter_is_marked_where_it_is_wrong() {
    states_answer(&[("filter_errors_1", 24), ("filter_errors_2", 20)]);
}

#[test]
fn block_states_may_be_quoted_and_padded() {
    states_answer(&[
        ("place_more_1", 24),
        ("place_more_2", 18),
        ("filter_more", 14),
    ]);
}

#[test]
fn a_fill_reaches_the_client_section_by_section() {
    let temp = tempfile::tempdir().unwrap();
    let server = serve(temp.path(), GameMode::Creative, None);
    let client = Client::join(&server);
    // Across the corner of eight sections, with one block inside the walls.
    client.run("fill -1 -1 -1 1 1 1 stone");
    let came = client.run("fill -1 -1 -1 1 1 1 dirt replace stone hollow");
    let sections: Vec<SectionBlocksUpdate> = came
        .iter()
        .filter(|p| packet_id(p).unwrap() == SectionBlocksUpdate::ID)
        .map(|p| SectionBlocksUpdate::decode(p).unwrap())
        .collect();
    assert_eq!(sections.len(), 8);
    let blocks = sections.iter().map(|section| section.records.len());
    assert_eq!(blocks.sum::<usize>(), 27);
    let state = |at: i32| server.block(at, at, at).unwrap().unwrap();
    assert_eq!([-1, 0, 1].map(state), [3, 0, 3]);
    server.shutdown().unwrap();
}

#[test]
fn a_game_mode_reaches_the_client_as_recorded() {
    let temp = tempfile::tempdir().unwrap();
    let server = serve(temp.path(), GameMode::Survival, Some(true));
    let client = Client::join(&server);
    for (name, flags, id) in [
        ("creative", 0x0d, 1.0),
        ("spectator", 0x07, 3.0),
        ("adventure", 0, 2.0),
    ] {
        let came = client.run(&format!("gamemode {name}"));
        let abilities = came
            .iter()
            .find(|p| packet_id(p).unwrap() == play_cb::PlayerAbilities::ID)
            .map(|p| play_cb::PlayerAbilities::decode(p).unwrap().flags);
        assert_eq!(abilities, Some(flags), "{name}");
        let event = came
            .iter()
            .filter(|p| packet_id(p).unwrap() == play_cb::GameEvent::ID)
            .map(|p| play_cb::GameEvent::decode(p).unwrap())
            .find(|event| event.reason == 3)
            .unwrap();
        assert_eq!(event.value, id, "{name}");
    }
    server.shutdown().unwrap();
}

/// Survival worlds have no commands unless the player allowed them, Creative ones have.
#[test]
fn commands_have_to_be_allowed() {
    for (mode, commands, works) in [
        (GameMode::Survival, None, false),
        (GameMode::Creative, None, true),
        (GameMode::Creative, Some(false), false),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let server = serve(temp.path(), mode, commands);
        let client = Client::join(&server);
        let came = client.run("time set day");
        let answer = came.iter().find_map(|payload| chat(payload)).unwrap();
        assert_eq!(plain(&answer).contains("commands.time.set"), works);
        server.shutdown().unwrap();
    }
}

/// Worlds from before there was a choice follow their game mode, but only once.
#[test]
fn a_new_default_game_mode_leaves_the_commands_alone() {
    let temp = tempfile::tempdir().unwrap();
    let folder = create(temp.path(), GameMode::Creative, None);
    for typed in ["defaultgamemode survival", "time set day"] {
        let server = open(temp.path(), &folder, ServerConfig::default());
        let client = Client::join(&server);
        let came = client.run(typed);
        let answer = came.iter().find_map(|payload| chat(payload)).unwrap();
        assert!(!plain(&answer).contains("unknown"), "/{typed}: {answer:?}");
        drop(client);
        server.shutdown().unwrap();
    }
}

const CHEST: BlockPos = BlockPos { x: 3, y: -60, z: 3 };

/// Types a command over a chest that holds five stones; what the saved world still has there.
fn chest_after(typed: &str) -> (usize, Vec<Vec<u8>>) {
    with_chest(|_, client| client.run(typed))
}

/// Joins a world where a chest holds five stones in its fifth place; how many chests hold
/// something in the saved world afterwards.
fn with_chest<T>(play: impl FnOnce(&LocalServer, &Client) -> T) -> (usize, T) {
    let temp = tempfile::tempdir().unwrap();
    let folder = create(temp.path(), GameMode::Creative, Some(true));
    let dir = SavesV774::new(Some(temp.path().join("saves")))
        .dir(&folder)
        .unwrap();
    let start = || open(temp.path(), &folder, ServerConfig::default());
    {
        let server = start();
        Client::join(&server).run("setblock 3 -60 3 chest");
        server.shutdown().unwrap();
    }
    let stones = SavedSlotV774 {
        slot: 4,
        stack: SavedItemV774 {
            item: "minecraft:stone".into(),
            count: 5,
            patch: ItemPatch::default(),
        },
    };
    let chest = SavedContainerV774 {
        position: [3, -60, 3],
        items: vec![stones],
        furnace: None,
    };
    write_containers(&dir, &[chest]).unwrap();
    let server = start();
    let client = Client::join(&server);
    let came = play(&server, &client);
    drop(client);
    server.shutdown().unwrap();
    (read_containers(&dir).unwrap().len(), came)
}

fn container_click(id: i32, slot: i16) -> ContainerClick {
    ContainerClick {
        container_id: id,
        state_id: 0,
        slot,
        button: 0,
        mode: 0,
        changed_slots: Vec::new(),
        cursor: None,
    }
}

impl Client {
    /// Opens the chest; the number of its window.
    fn open_chest(&self) -> i32 {
        self.run("tp 2 -60 2");
        self.send(&UseItemOn {
            hand: 0,
            location: CHEST,
            direction: 1,
            cursor: [0.5, 1.0, 0.5],
            inside_block: false,
            world_border_hit: false,
            sequence: 1,
        });
        let came = self.run("seed");
        let opened = came
            .iter()
            .find(|p| packet_id(p).unwrap() == OpenScreen::ID);
        OpenScreen::decode(opened.unwrap()).unwrap().container_id
    }
}

fn closes(came: &[Vec<u8>], id: i32) -> bool {
    came.iter().any(|p| {
        packet_id(p).unwrap() == CloseContainer::ID
            && CloseContainer::decode(p).unwrap().container_id == id
    })
}

fn spawns(came: &[Vec<u8>]) -> usize {
    let spawned = |p: &&Vec<u8>| packet_id(p).unwrap() == SpawnEntity::ID;
    came.iter().filter(spawned).count()
}

/// Whatever takes the chest away, a stack that was on the cursor must not be lost.
#[test]
fn a_carried_stack_without_room_falls_out_when_the_chest_goes() {
    let (left, came) = with_chest(|_, client| {
        let id = client.open_chest();
        client.send(&container_click(id, 4));
        client.run("give @s diamond 2304");
        let came = client.run("setblock 3 -60 3 air");
        assert!(closes(&came, id));
        came
    });
    assert_eq!((left, spawns(&came)), (0, 1));
}

#[test]
fn a_window_closes_when_somebody_else_breaks_the_chest() {
    let (left, ()) = with_chest(|server, client| {
        let id = client.open_chest();
        client.send(&container_click(id, 4));
        let other = Client::join_as(server, "Other", 7);
        other.run("tp 2 -60 2");
        other.send(&PlayerAction {
            status: 0,
            location: CHEST,
            face: 1,
            sequence: 1,
        });
        other.run("seed");
        assert!(closes(&client.run("seed"), id));
        // Too late: nothing may be stored at the empty place.
        client.send(&container_click(id, 5));
        client.run("seed");
    });
    assert_eq!(left, 0);
}

#[test]
fn a_replaced_chest_leaves_nothing_for_the_next_one() {
    assert_eq!(chest_after("seed").0, 1);
    // What stays in the place, and how many stacks drop (`1.21.11-setblock-contents`, run
    // 52177251734).
    for (typed, left, dropped) in [
        ("air", 0, 0),
        ("stone replace", 0, 0),
        ("air strict", 0, 0),
        ("air destroy", 0, 2),
        ("stone keep", 1, 0),
        ("chest[facing=east]", 1, 0),
        // Run 52183053259 (`1.21.11-chest-gone`): it breaks even when only a turned one or the same
        // one comes.
        ("chest[facing=east] destroy", 0, 2),
        ("chest destroy", 0, 2),
    ] {
        let (chests, came) = chest_after(&format!("setblock 3 -60 3 {typed}"));
        assert_eq!((chests, spawns(&came)), (left, dropped), "{typed}");
    }
}

#[test]
fn a_fill_takes_what_a_chest_holds_like_setblock() {
    for (how, left, dropped) in [
        ("stone", 0, 0),
        ("stone keep", 1, 0),
        ("air destroy", 0, 2),
        ("stone replace chest[facing=east]", 1, 0),
        ("stone replace chest[facing=north]", 0, 0),
    ] {
        let (chests, came) = chest_after(&format!("fill 3 -60 3 4 -59 4 {how}"));
        assert_eq!((chests, spawns(&came)), (left, dropped), "{how}");
    }
}
