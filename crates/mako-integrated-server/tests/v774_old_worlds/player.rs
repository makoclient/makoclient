//! A player who joins a world and writes down what the server shows.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use mako_integrated_server::v774::{LocalConnection, LocalServer};
use mako_protocol::packet::{Handshake, NextState, Packet, packet_id};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::chunk::ChunkData;
use mako_protocol::v774::configuration::clientbound as cfg_cb;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::entities::serverbound::{CloseContainer, UseItemOn};
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_protocol::v774::screens::serverbound::{CommandBlockMode, ProgramCommandBlock};
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::clientbound::ContainerSetContent;
use mako_world_v774::{BlockRegistry, Dimension, ItemRegistry, World};
use serde_json::{Map, Value, json};

const WAIT: Duration = Duration::from_secs(20);
/// How long what belongs to the chunks may come after the last of them.
const REST: Duration = Duration::from_millis(600);
pub const VIEW: i32 = 2;
/// The slots of the player below those of the block in a window.
const OWN_SLOTS: usize = 36;
const BEGIN_RAIN: u8 = 1;

pub type Pos = [i32; 3];

pub fn block_pos([x, y, z]: Pos) -> BlockPos {
    BlockPos { x, y, z }
}

pub fn key([x, y, z]: Pos) -> String {
    format!("{x} {y} {z}")
}

/// FNV-1a.
pub fn hash(seed: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(seed, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

pub const HASH_START: u64 = 0xcbf2_9ce4_8422_2325;

pub fn name_hashes(blocks: &BlockRegistry) -> Vec<u64> {
    (0..blocks.state_count() as u32)
        .map(|state| hash(HASH_START, blocks.state_name(state).unwrap().as_bytes()))
        .collect()
}

pub struct Client {
    connection: LocalConnection,
    came: Vec<Vec<u8>>,
}

impl Client {
    pub fn send(&self, packet: &impl Packet) {
        self.connection.send(packet.encode().unwrap()).unwrap();
    }

    fn next(&self) -> Vec<u8> {
        self.connection.recv_timeout(WAIT).unwrap()
    }

    /// Joins and waits for the chunks and what comes with them.
    pub fn join(server: &LocalServer, uuid: u128) -> Self {
        let mut client = Self {
            connection: server.connect().unwrap(),
            came: Vec::new(),
        };
        client.send(&Handshake {
            protocol_version: PROTOCOL,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        });
        client.send(&LoginStart {
            name: "Settler".into(),
            uuid,
        });
        client.next();
        client.send(&LoginAcknowledged);
        loop {
            match packet_id(&client.next()).unwrap() {
                cfg_cb::KnownPacks::ID => {
                    client.send(&cfg_sb::ClientInformation::default());
                    client.send(&cfg_sb::KnownPacks { packs: Vec::new() });
                }
                cfg_cb::FinishConfiguration::ID => break,
                _ => {}
            }
        }
        client.send(&cfg_sb::AcknowledgeFinishConfiguration);
        let chunks = (2 * VIEW as usize + 1).pow(2);
        while client.all::<ChunkData>().len() < chunks
            || client.last::<play_cb::UpdateTime>().is_none()
        {
            let payload = client.next();
            if packet_id(&payload).unwrap() == play_cb::SyncPosition::ID {
                let teleport_id = play_cb::SyncPosition::decode(&payload).unwrap().teleport_id;
                client.send(&play_sb::ConfirmTeleport { teleport_id });
            }
            client.came.push(payload);
        }
        client.send(&play_sb::PlayerLoaded);
        client.rest();
        client
    }

    pub fn rest(&mut self) {
        let until = Instant::now() + REST;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            self.came.extend(self.connection.recv_timeout(left).ok());
        }
    }

    fn all<P: Packet>(&self) -> Vec<P> {
        let wanted = self.came.iter().filter(|p| packet_id(p).unwrap() == P::ID);
        wanted.map(|p| P::decode(p).unwrap()).collect()
    }

    fn last<P: Packet>(&self) -> Option<P> {
        self.all().pop()
    }

    pub fn click(&self, at: Pos) {
        self.send(&UseItemOn {
            hand: 0,
            location: block_pos(at),
            direction: 1,
            cursor: [0.5, 1.0, 0.5],
            inside_block: false,
            world_border_hit: false,
            sequence: 1,
        });
    }

    /// What lies in a chest or furnace, as its window shows it.
    fn window(&self, at: Pos, items: &ItemRegistry) -> Value {
        self.click(at);
        let until = Instant::now() + WAIT;
        while Instant::now() < until {
            let payload = self.next();
            if packet_id(&payload).unwrap() != ContainerSetContent::ID {
                continue;
            }
            let content = ContainerSetContent::decode(&payload).unwrap();
            if content.container_id != 0 {
                let container_id = content.container_id;
                self.send(&CloseContainer { container_id });
                return stacks(&content.items[..content.items.len() - OWN_SLOTS], items);
            }
        }
        json!("no window opens")
    }
}

/// `slot item count`, and the bytes of whatever else the item has.
fn stacks(slots: &[Slot], items: &ItemRegistry) -> Value {
    let filled = slots
        .iter()
        .enumerate()
        .filter(|(_, slot)| !slot.is_empty());
    let lines = filled.map(|(index, slot)| {
        let name = items.name(slot.item_id as u16).unwrap();
        let mut line = format!("{index} {name} {}", slot.count);
        if !slot.added.is_empty() || !slot.removed.is_empty() {
            let plain = Slot {
                count: 1,
                item_id: 1,
                ..slot.clone()
            };
            let mut bytes = Vec::new();
            plain.write(&mut bytes).unwrap();
            line.push(' ');
            line.extend(bytes.iter().map(|byte| format!("{byte:02x}")));
        }
        line
    });
    lines.collect()
}

fn readable(data: &Nbt) -> Value {
    match data {
        Nbt::Byte(value) => json!(value),
        Nbt::Int(value) => json!(value),
        Nbt::String(text) => json!(text),
        Nbt::List(list) => list.iter().map(readable).collect(),
        Nbt::Compound(entries) => {
            let entries = entries
                .iter()
                .map(|(key, value)| (key.clone(), readable(value)));
            Value::Object(entries.collect())
        }
        other => json!(format!("{other:?}")),
    }
}

/// Everything a player sees of the world from where it stands: each block of the chunks around it
/// (`land`), the texts of signs, itself, and what is in `windows`. And the names of some `blocks`, also far away.
pub fn look(
    server: &LocalServer,
    uuid: u128,
    blocks: &[Pos],
    windows: &[Pos],
    (registry, items): (&BlockRegistry, &ItemRegistry),
) -> Value {
    let client = Client::join(server, uuid);
    let mut world = World::new(Dimension::OVERWORLD);
    let mut chunks = BTreeMap::new();
    for chunk in client.all::<ChunkData>() {
        world.load_chunk(&chunk).unwrap();
        chunks.insert((chunk.x, chunk.z), chunk.block_entities);
    }
    let (names, mut land) = (name_hashes(registry), HASH_START);
    let mut texts = Map::new();
    for (&(cx, cz), written) in &chunks {
        for cell in 0..384 * 256 {
            let (x, y, z) = (cell & 15, cell >> 8, cell >> 4 & 15);
            let state = world.block(cx * 16 + x, y - 64, cz * 16 + z).unwrap();
            land = hash(land, &names[state as usize].to_le_bytes());
        }
        for block in written {
            if let Some(data) = block.data.as_ref().map(readable)
                && data.as_object().is_some_and(|data| !data.is_empty())
            {
                let (x, z) = (cx * 16 + i32::from(block.x), cz * 16 + i32::from(block.z));
                texts.insert(key([x, block.y.into(), z]), data);
            }
        }
    }
    let name_at = |&at: &Pos| {
        let state = server.block(at[0], at[1], at[2]).unwrap().unwrap();
        (key(at), registry.state_name(state).unwrap().into())
    };
    let named: Map<String, Value> = blocks.iter().map(name_at).collect();
    let opened = windows
        .iter()
        .map(|&at| (key(at), client.window(at, items)));
    let opened: Map<String, Value> = opened.collect();
    let health: Option<play_cb::SetHealth> = client.last();
    let health = health.as_ref();
    let login: play_cb::Login = client.last().unwrap();
    let time: play_cb::UpdateTime = client.last().unwrap();
    let position: play_cb::SyncPosition = client.last().unwrap();
    let events = client.all::<play_cb::GameEvent>();
    let inventory = client.all::<ContainerSetContent>();
    let inventory = inventory.iter().rfind(|content| content.container_id == 0);
    let mut player = json!({
        "health": health.map(|told| told.health),
        "food": health.map(|told| told.food),
        "saturation": health.map(|told| told.saturation),
        "experience": client.last::<play_cb::SetExperience>().map(|told| told.total),
        "held": client.last::<play_cb::SetHeldSlot>().map(|told| told.slot),
        "position": position.position,
        "mode": login.spawn.game_mode,
        "hardcore": login.hardcore,
        "inventory": stacks(&inventory.unwrap().items, items),
    });
    // Not every version says everything, nor in every game mode.
    let told = player.as_object_mut().unwrap();
    told.retain(|_, value| !value.is_null());
    json!({
        "land": format!("{land:016x}"),
        "blocks": named,
        "texts": texts,
        "windows": opened,
        "time_of_day": time.time_of_day,
        "raining": events.iter().any(|event| event.reason == BEGIN_RAIN),
        "player": player,
    })
}

pub fn program(at: Pos, command: &str) -> ProgramCommandBlock {
    ProgramCommandBlock {
        pos: block_pos(at),
        command: command.into(),
        mode: CommandBlockMode::Impulse,
        track_output: true,
        conditional: false,
        always_active: true,
    }
}

/// What a command block holds. Its screen is closed with Done, so the server saves all texts again.
pub fn read_command(server: &LocalServer, uuid: u128, at: Pos) -> Value {
    let mut client = Client::join(server, uuid);
    let mode = |mode: &str| play_sb::ChatCommand {
        command: format!("gamemode {mode}"),
    };
    client.send(&mode("creative"));
    client.click(at);
    let data = loop {
        let payload = client.next();
        if packet_id(&payload).unwrap() == play_cb::BlockEntityData::ID {
            break play_cb::BlockEntityData::decode(&payload).unwrap().data;
        }
    };
    let data = readable(&data.unwrap());
    client.send(&program(at, data["Command"].as_str().unwrap()));
    client.send(&mode("survival"));
    client.rest();
    data
}
