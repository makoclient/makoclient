//! An own world, a client that types into it, and the recorded answers.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use mako_integrated_server::v774::{
    FlatBlocks, LocalConnection, LocalServer, SavesV774, ServerConfig, WorldTypeV774,
};
use mako_integrated_server::{GameMode, now_ms};
use mako_protocol::packet::{Handshake, NextState, Packet, packet_id};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::configuration::{clientbound as cfg_cb, serverbound as cfg_sb};
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::{clientbound as play_cb, serverbound as play_sb};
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

pub fn block_registry() -> BlockRegistry {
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

pub fn serve(dir: &std::path::Path, mode: GameMode, commands: Option<bool>) -> LocalServer {
    let folder = create(dir, mode, commands);
    open(dir, &folder, ServerConfig::default())
}

pub fn create(dir: &std::path::Path, mode: GameMode, commands: Option<bool>) -> String {
    let saves = SavesV774::new(Some(dir.join("saves")));
    let (folder, _) = saves
        .create("Test", 0, mode, WorldTypeV774::Flat, now_ms())
        .unwrap();
    if let Some(commands) = commands {
        saves.set_commands(&folder, commands).unwrap();
    }
    folder
}

pub fn open(dir: &std::path::Path, folder: &str, config: ServerConfig) -> LocalServer {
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

pub struct Client(LocalConnection);

impl Client {
    pub fn send(&self, packet: &impl Packet) {
        self.0.send(packet.encode().unwrap()).unwrap();
    }

    pub fn join(server: &LocalServer) -> Self {
        Self::join_as(server, NAME, UUID)
    }

    pub fn join_as(server: &LocalServer, name: &str, uuid: u128) -> Self {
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
    pub fn run(&self, typed: &str) -> Vec<Vec<u8>> {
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

pub fn chat(payload: &[u8]) -> Option<Nbt> {
    (packet_id(payload).unwrap() == play_cb::SystemChat::ID)
        .then(|| play_cb::SystemChat::decode(payload).unwrap().content)
}

/// A text without the ways to write the same one: a part in a mixed list is wrapped in a compound
/// with an empty name, and a plain text can be a string.
pub fn plain(nbt: &Nbt) -> String {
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

pub const ANSWERS: &str = "1.21.11-own-commands/answers.json";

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

/// Commands that ours does not have.
const NOT_OURS: &[&str] = &[
    "effect",
    "enchant",
    "gamerule",
    "setworldspawn",
    "spawnpoint",
];

/// Commands whose answer holds the clock of the recording, or that say something else here.
const NOT_COMPARED: &[&str] = &[
    "list",
    "me ",
    "say",
    "time add",
    "time query",
    // The recorded player had fallen back to the ground before `tp ~ ~1 ~`; this one floats.
    "tp ~",
];

fn compared(typed: &str) -> bool {
    let name = typed.split(' ').next().unwrap();
    !NOT_OURS.contains(&name) && !NOT_COMPARED.iter().any(|start| typed.starts_with(start))
}

pub fn replay(file: &str, scene: &str) -> usize {
    replay_after(&[], file, scene)
}

pub fn replay_after(before: &[&str], file: &str, scene: &str) -> usize {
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
