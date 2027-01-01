//! An own world, and a player in it who digs and hears about orbs.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use mako_integrated_server::v774::{
    EntityIds, FlatBlocks, ItemPatch, LocalConnection, LocalServer, PlayerDataV774, SavedItemV774,
    SavedSlotV774, SavesV774, ServerConfig, WorldTypeV774, write_player,
};
use mako_integrated_server::{GameMode, now_ms};
use mako_protocol::packet::{Handshake, NextState, Packet, packet_id};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::configuration::clientbound as cfg_cb;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::entities::clientbound::{RemoveEntities, SpawnEntity};
use mako_protocol::v774::entities::serverbound::{ContainerClick, PlayerAction, UseItemOn};
use mako_protocol::v774::hud::clientbound::TakeItemEntity;
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess};
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_protocol::v774::slot::clientbound::ContainerSetContent;
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_world_v774::{BlockRegistry, ItemRegistry};
use serde_json::{Map, Value, json};

pub const WAIT: Duration = Duration::from_secs(10);
/// An orb in reach is taken two ticks after the one before, so this long without one is the end.
const QUIET: Duration = Duration::from_millis(1500);
const PLAYER: u128 = 7;
const ORB_VALUE: u8 = 8;
const SILK_TOUCH: i32 = 34;

/// Every block of these tests, with its states.
pub const BLOCKS: [&str; 27] = [
    "air",
    "stone",
    "grass_block",
    "dirt",
    "bedrock",
    "coal_ore",
    "deepslate_coal_ore",
    "diamond_ore",
    "deepslate_diamond_ore",
    "emerald_ore",
    "deepslate_emerald_ore",
    "lapis_ore",
    "deepslate_lapis_ore",
    "redstone_ore",
    "deepslate_redstone_ore",
    "nether_quartz_ore",
    "nether_gold_ore",
    "iron_ore",
    "gold_ore",
    "copper_ore",
    "spawner",
    "sculk",
    "sculk_sensor",
    "calibrated_sculk_sensor",
    "sculk_catalyst",
    "sculk_shrieker",
    "furnace",
];

/// The tools, each in its hotbar slot, and the ores that drop something for it (recorded).
pub const TOOLS: [&str; 5] = [
    "netherite_pickaxe",
    "silk_touch",
    "wooden_pickaxe",
    "stone_pickaxe",
    "netherite_hoe",
];

pub fn registries() -> (Arc<BlockRegistry>, Arc<ItemRegistry>) {
    let mut blocks = Map::new();
    for (id, name) in BLOCKS.iter().enumerate() {
        let states = json!({"states": [{"id": id, "default": true}]});
        blocks.insert(format!("minecraft:{name}"), states);
    }
    let heart = |id: usize, natural: &str| json!({"id": BLOCKS.len() + id, "default": id == 0, "properties": {"natural": natural}});
    blocks.insert(
        "minecraft:creaking_heart".into(),
        json!({"states": [heart(0, "false"), heart(1, "true")]}),
    );
    let blocks = BlockRegistry::from_blocks_report(&serde_json::to_vec(&blocks).unwrap()).unwrap();

    let easy = vec![
        "coal_ore",
        "deepslate_coal_ore",
        "nether_quartz_ore",
        "nether_gold_ore",
        "spawner",
    ];
    let mut more = easy.clone();
    more.extend(["lapis_ore", "deepslate_lapis_ore", "iron_ore", "copper_ore"]);
    let all: Vec<&str> = BLOCKS[5..].to_vec();
    let tool = |blocks: &[&str]| {
        let rule = json!({"blocks": blocks, "correct_for_drops": true});
        json!({"components": {"minecraft:tool": {"default_mining_speed": 1.0e6, "rules": [rule]}}})
    };
    let items = json!({
        "minecraft:air": {},
        "minecraft:netherite_pickaxe": tool(&all),
        "minecraft:wooden_pickaxe": tool(&easy),
        "minecraft:stone_pickaxe": tool(&more),
        "minecraft:netherite_hoe": tool(&["sculk", "sculk_sensor"]),
        "minecraft:diamond": {},
        "minecraft:coal": {},
    });
    let items = ItemRegistry::from_items_report(&serde_json::to_vec(&items).unwrap()).unwrap();
    (Arc::new(blocks), Arc::new(items))
}

fn held(tool: &str) -> SavedItemV774 {
    let silk = tool == "silk_touch";
    let mut patch = ItemPatch::default();
    if silk {
        let mut bytes = Vec::new();
        let slot = Slot {
            count: 1,
            item_id: 1,
            added: vec![DataComponent::Enchantments(vec![(SILK_TOUCH, 1)])],
            removed: Vec::new(),
        };
        slot.write(&mut bytes).unwrap();
        patch.data = Some(STANDARD_NO_PAD.encode(bytes));
    }
    let name = if silk { TOOLS[0] } else { tool };
    SavedItemV774 {
        item: format!("minecraft:{name}"),
        count: 1,
        patch,
    }
}

pub struct World {
    _temp: tempfile::TempDir,
    saves: SavesV774,
    folder: String,
    pub blocks: Arc<BlockRegistry>,
    pub items: Arc<ItemRegistry>,
}

impl World {
    /// A flat world whose player has all the tools and `experience` points.
    pub fn new(mode: GameMode, experience: i32) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let saves = SavesV774::new(Some(temp.path().join("saves")));
        let (folder, _) = saves
            .create("Orbs", 0, mode, WorldTypeV774::Flat, now_ms())
            .unwrap();
        saves.set_commands(&folder, true).unwrap();
        let mut player = PlayerDataV774::new();
        player.experience = experience;
        player.inventory = (0..)
            .zip(TOOLS)
            .map(|(slot, tool)| SavedSlotV774 {
                slot,
                stack: held(tool),
            })
            .collect();
        write_player(&saves.dir(&folder).unwrap(), PLAYER, &player).unwrap();
        let (blocks, items) = registries();
        Self {
            _temp: temp,
            saves,
            folder,
            blocks,
            items,
        }
    }

    pub fn dir(&self) -> std::path::PathBuf {
        self.saves.dir(&self.folder).unwrap()
    }

    pub fn serve(&self) -> LocalServer {
        let target = self
            .saves
            .open_locked(&self.folder, self.blocks.clone(), self.items.clone())
            .unwrap();
        let config = ServerConfig {
            view_distance: 3,
            one_player: true,
            ..ServerConfig::default()
        };
        LocalServer::spawn_saved(config, FlatBlocks::from_registry(&self.blocks), target).unwrap()
    }

    pub fn state(&self, block: &str) -> u32 {
        let name = format!("minecraft:{block}");
        self.blocks.state_by_name(&name).expect(block)
    }
}

/// What the player hears about experience.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    Orb {
        id: i32,
        at: [f64; 3],
        motion: [f64; 3],
    },
    Value {
        id: i32,
        value: i32,
    },
    Take {
        id: i32,
    },
    Gone(Vec<i32>),
    Points(i32),
}

pub struct Client {
    connection: LocalConnection,
    sequence: std::cell::Cell<i32>,
}

impl Client {
    pub fn send(&self, packet: &impl Packet) {
        self.connection.send(packet.encode().unwrap()).unwrap();
    }

    pub fn join(server: &LocalServer) -> Self {
        let client = Self {
            connection: server.connect().unwrap(),
            sequence: std::cell::Cell::new(0),
        };
        client.send(&Handshake {
            protocol_version: PROTOCOL,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        });
        client.send(&LoginStart {
            name: "Digger".into(),
            uuid: PLAYER,
        });
        let next = || client.connection.recv_timeout(WAIT).unwrap();
        LoginSuccess::decode(&next()).unwrap();
        client.send(&LoginAcknowledged);
        loop {
            match packet_id(&next()).unwrap() {
                cfg_cb::KnownPacks::ID => {
                    client.send(&cfg_sb::ClientInformation::default());
                    client.send(&cfg_sb::KnownPacks { packs: Vec::new() });
                }
                cfg_cb::FinishConfiguration::ID => break,
                _ => {}
            }
        }
        client.send(&cfg_sb::AcknowledgeFinishConfiguration);
        loop {
            let payload = next();
            match packet_id(&payload).unwrap() {
                play_cb::SyncPosition::ID => {
                    let teleport_id = play_cb::SyncPosition::decode(&payload).unwrap().teleport_id;
                    client.send(&play_sb::ConfirmTeleport { teleport_id });
                }
                play_cb::ChunkBatchFinished::ID => break,
                _ => {}
            }
        }
        client.send(&play_sb::ChunkBatchReceived {
            chunks_per_tick: 10.0,
        });
        client.send(&play_sb::PlayerLoaded);
        client.walk([0.5, -60.0, 0.5]);
        client
    }

    pub fn walk(&self, [x, y, z]: [f64; 3]) {
        self.send(&play_sb::MovePlayerPos { x, y, z, flags: 1 });
    }

    pub fn hold(&self, tool: &str) {
        let slot = TOOLS.iter().position(|name| *name == tool);
        // The slots after the tools are empty.
        let slot = slot.unwrap_or(TOOLS.len()) as i16;
        self.send(&play_sb::SetHeldSlot { slot });
    }

    /// Breaks a block. The tools of these tests take no time for it.
    pub fn dig(&self, [x, y, z]: [i32; 3]) {
        self.sequence.set(self.sequence.get() + 1);
        for status in [0, 2] {
            self.send(&PlayerAction {
                status,
                location: BlockPos { x, y, z },
                face: 1,
                sequence: self.sequence.get(),
            });
        }
    }

    /// Opens the window of a block. Returns its number and that of its state.
    pub fn open(&self, [x, y, z]: [i32; 3]) -> (i32, i32) {
        self.sequence.set(self.sequence.get() + 1);
        self.send(&UseItemOn {
            hand: 0,
            location: BlockPos { x, y, z },
            direction: 1,
            cursor: [0.5, 1.0, 0.5],
            inside_block: false,
            world_border_hit: false,
            sequence: self.sequence.get(),
        });
        loop {
            let payload = self.connection.recv_timeout(WAIT).unwrap();
            if packet_id(&payload).unwrap() == ContainerSetContent::ID {
                let content = ContainerSetContent::decode(&payload).unwrap();
                if content.container_id != 0 {
                    return (content.container_id, content.state_id);
                }
            }
        }
    }

    /// Clicks a slot with the right button: it takes half of what is there.
    pub fn take_half(&self, (container_id, state_id): (i32, i32), slot: i16) {
        self.send(&ContainerClick {
            container_id,
            state_id,
            slot,
            button: 1,
            mode: 0,
            changed_slots: Vec::new(),
            cursor: None,
        });
    }

    pub fn command(&self, command: &str) {
        self.send(&play_sb::ChatCommand {
            command: command.into(),
        });
    }

    fn heard(payload: &[u8]) -> Vec<Heard> {
        match packet_id(payload).unwrap() {
            SpawnEntity::ID => {
                let spawn = SpawnEntity::decode(payload).unwrap();
                let orb = Heard::Orb {
                    id: spawn.entity_id,
                    at: spawn.position,
                    motion: spawn.velocity.0,
                };
                let is_orb = spawn.kind == EntityIds::default().experience_orb;
                is_orb.then_some(orb).into_iter().collect()
            }
            SetEntityData::ID => {
                let data = SetEntityData::decode(payload).unwrap();
                let id = data.entity_id;
                let values = data
                    .entries
                    .into_iter()
                    .filter_map(|entry| match entry.value {
                        EntityDataValue::Int(value) if entry.index == ORB_VALUE => {
                            Some(Heard::Value { id, value })
                        }
                        _ => None,
                    });
                values.collect()
            }
            TakeItemEntity::ID => {
                let id = TakeItemEntity::decode(payload).unwrap().item_entity_id;
                vec![Heard::Take { id }]
            }
            RemoveEntities::ID => {
                let gone = RemoveEntities::decode(payload).unwrap().entity_ids;
                vec![Heard::Gone(gone)]
            }
            play_cb::SetExperience::ID => {
                let total = play_cb::SetExperience::decode(payload).unwrap().total;
                vec![Heard::Points(total)]
            }
            _ => Vec::new(),
        }
    }

    /// Everything about experience until nothing more comes.
    pub fn listen(&self) -> Vec<Heard> {
        let mut all = Vec::new();
        let mut last = Instant::now();
        while last.elapsed() < QUIET {
            let left = QUIET.saturating_sub(last.elapsed());
            let Ok(payload) = self.connection.recv_timeout(left) else {
                break;
            };
            let heard = Self::heard(&payload);
            if !heard.is_empty() {
                last = Instant::now();
                all.extend(heard);
            }
        }
        all
    }

    /// The same until every orb is taken: one on the ground can take seconds to get here.
    pub fn take_all(&self) -> Vec<Heard> {
        let begun = Instant::now();
        let mut all = self.listen();
        while !all_taken(&all) && begun.elapsed() < WAIT {
            all.extend(self.listen());
        }
        all
    }
}

/// Where orbs came into the world, how fast, and what each is worth.
pub fn orbs(heard: &[Heard]) -> Vec<([f64; 3], [f64; 3], i32)> {
    let worth = |orb: i32| {
        heard.iter().find_map(|heard| match heard {
            Heard::Value { id, value } if *id == orb => Some(*value),
            _ => None,
        })
    };
    let born = heard.iter().filter_map(|heard| match heard {
        Heard::Orb { id, at, motion } => Some((*at, *motion, worth(*id)?)),
        _ => None,
    });
    born.collect()
}

pub fn values(heard: &[Heard]) -> Vec<i32> {
    orbs(heard).into_iter().map(|(_, _, value)| value).collect()
}

/// Whether each orb was taken by the player and then removed.
pub fn all_taken(heard: &[Heard]) -> bool {
    heard.iter().all(|orb| {
        let Heard::Orb { id: orb, .. } = orb else {
            return true;
        };
        let taken = |heard: &Heard| matches!(heard, Heard::Take { id } if id == orb);
        let gone = |heard: &Heard| matches!(heard, Heard::Gone(ids) if ids.contains(orb));
        heard.iter().any(taken) && heard.iter().any(gone)
    })
}

/// The player's points at the end.
pub fn points(heard: &[Heard]) -> Option<i32> {
    heard.iter().rev().find_map(|heard| match heard {
        Heard::Points(total) => Some(*total),
        _ => None,
    })
}

pub fn recording() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../mako-difftest/traces/1.21.11-experience/blocks.json"
    );
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}
