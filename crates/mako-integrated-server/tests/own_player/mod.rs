//! A player in a saved world of our own who sends what the recorded one sent, and hears the answers.
//! Items have the numbers of the game, so recorded stacks can be put into the hand as they are.
#![allow(dead_code, clippy::unwrap_used)]

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use mako_integrated_server::v774::{
    FlatBlocks, LocalConnection, LocalServer, PlayerDataV774, SavesV774, ServerConfig,
    WorldTypeV774, read_player,
};
use mako_integrated_server::{GameMode, now_ms};
use mako_protocol::packet::{Handshake, NextState, Packet, packet_id};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::configuration::clientbound as cfg_cb;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::entities::clientbound::OpenScreen;
use mako_protocol::v774::entities::serverbound::{
    CloseContainer, ContainerClick, PlayerAction, UseItemOn,
};
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart};
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound::SystemChat;
use mako_protocol::v774::play::serverbound::{ChatCommand, MovePlayerStatusOnly, SetHeldSlot};
use mako_protocol::v774::slot::clientbound::{ContainerSetContent, ContainerSetSlot};
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_world_v774::{BlockRegistry, ItemRegistry};
use serde_json::{Value, json};

pub const WAIT: Duration = Duration::from_secs(10);
/// The floor of a flat world, and the cell the player looks at from `HOME`.
pub const FLOOR: BlockPos = BlockPos { x: 0, y: -61, z: 2 };
pub const AT: BlockPos = BlockPos { x: 0, y: -60, z: 2 };
pub const HOME: &str = "tp 0.5 -60 0.5";
pub const HOTBAR: i16 = 36;
pub const OFF_HAND: i16 = 45;
/// Longer than a bare hand needs for a shulker box.
const DIG: Duration = Duration::from_millis(3400);
const ITEM_STACK: u8 = 8;

pub type Came = Vec<Vec<u8>>;

pub fn recorded(file: &str) -> Value {
    let path = format!(
        "{}/../mako-difftest/traces/{file}",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

pub fn unhex(text: &str) -> Vec<u8> {
    let digits = text.as_bytes().chunks(2);
    digits
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

/// A stack as it stood in a recorded packet.
pub fn stack(wire: &str) -> Slot {
    let bytes = unhex(wire);
    let mut rest = bytes.as_slice();
    let slot = Slot::read(&mut rest).unwrap();
    assert!(rest.is_empty(), "{wire}");
    slot
}

/// The recorded body of a packet.
pub fn packet<P: Packet>(body: &str) -> P {
    let mut bytes = Vec::new();
    let mut id = P::ID as u32;
    while id > 0x7f {
        bytes.push((id & 0x7f) as u8 | 0x80);
        id >>= 7;
    }
    bytes.push(id as u8);
    bytes.extend(unhex(body));
    P::decode(&bytes).unwrap()
}

/// The data of a stack has no order, and a container may end with any number of empty places.
pub fn sorted(slot: &Slot) -> Slot {
    let mut slot = slot.clone();
    slot.removed.sort_unstable();
    for component in &mut slot.added {
        if let DataComponent::Container(held) = component {
            while held.last().is_some_and(Slot::is_empty) {
                held.pop();
            }
            *held = held.iter().map(sorted).collect();
        }
    }
    slot.added.sort_by_key(DataComponent::id);
    slot
}

pub fn all<P: Packet>(came: &[Vec<u8>]) -> Vec<P> {
    let wanted = came.iter().filter(|p| packet_id(p).unwrap() == P::ID);
    wanted.map(|p| P::decode(p).unwrap()).collect()
}

/// The stacks that came to lie on the ground.
pub fn ground(came: &[Vec<u8>]) -> Vec<Slot> {
    let mut stacks = BTreeMap::new();
    for data in all::<SetEntityData>(came) {
        for entry in data.entries {
            if let (ITEM_STACK, EntityDataValue::ItemStack(stack)) = (entry.index, entry.value) {
                stacks.insert(data.entity_id, sorted(&stack));
            }
        }
    }
    stacks.into_values().collect()
}

/// The blocks of a test world, as `snow[layers=2]`; the first of a name is its default.
fn blocks(states: &[&str]) -> BlockRegistry {
    let ground = ["air", "stone", "grass_block", "dirt", "bedrock"];
    let mut names: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for (id, text) in ground.iter().chain(states).enumerate() {
        let (name, properties) = text.split_once('[').unwrap_or((text, ""));
        let pairs = properties.trim_end_matches(']').split(',');
        let pairs = pairs.filter_map(|pair| pair.split_once('='));
        let properties: BTreeMap<&str, &str> = pairs.collect();
        let of = names.entry(format!("minecraft:{name}")).or_default();
        let first = of.is_empty();
        of.push(json!({"id": id, "default": first, "properties": properties}));
    }
    let report: BTreeMap<String, Value> = names
        .into_iter()
        .map(|(name, states)| (name, json!({ "states": states })))
        .collect();
    BlockRegistry::from_blocks_report(&serde_json::to_vec(&report).unwrap()).unwrap()
}

/// Every item of the game with its number; those that place a block here say so.
pub fn items(blocks: &BlockRegistry) -> ItemRegistry {
    let listing = recorded("1.21.11-creative-clicks/items.json");
    let entry = |item: &Value| {
        let name = item["name"].as_str().unwrap().to_owned();
        let max = item["max"].as_i64().unwrap() as i32;
        let mut components = serde_json::Map::new();
        if blocks.default_state(&name).is_some() {
            let key = format!("block.{}", name.replace(':', "."));
            components.insert("minecraft:item_name".into(), json!({"translate": key}));
        }
        (name, max, components)
    };
    ItemRegistry::from_listing(listing.as_array().unwrap().iter().map(entry))
}

pub struct Place {
    _temp: tempfile::TempDir,
    root: std::path::PathBuf,
    folder: String,
    blocks: Arc<BlockRegistry>,
    pub items: Arc<ItemRegistry>,
}

impl Place {
    pub fn new(states: &[&str]) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("saves");
        let saves = SavesV774::new(Some(root.clone()));
        let (folder, _) = saves
            .create("Test", 0, GameMode::Creative, WorldTypeV774::Flat, now_ms())
            .unwrap();
        saves.set_commands(&folder, true).unwrap();
        let blocks = Arc::new(blocks(states));
        let items = Arc::new(items(&blocks));
        Self {
            _temp: temp,
            root,
            folder,
            blocks,
            items,
        }
    }

    pub fn dir(&self) -> std::path::PathBuf {
        let saves = SavesV774::new(Some(self.root.clone()));
        saves.dir(&self.folder).unwrap()
    }

    pub fn open(&self) -> LocalServer {
        let saves = SavesV774::new(Some(self.root.clone()));
        let flat = FlatBlocks::from_registry(&self.blocks);
        let target = saves
            .open_locked(&self.folder, self.blocks.clone(), self.items.clone())
            .unwrap();
        let config = ServerConfig {
            one_player: true,
            ..ServerConfig::default()
        };
        LocalServer::spawn_saved(config, flat, target).unwrap()
    }

    pub fn player_file(&self, number: u128) -> PlayerDataV774 {
        read_player(&self.dir(), number).unwrap().unwrap()
    }

    pub fn item(&self, name: &str, count: i32) -> Slot {
        let index = self.items.index(&format!("minecraft:{name}")).unwrap();
        Slot {
            count,
            item_id: i32::from(index),
            ..Slot::empty()
        }
    }

    pub fn block_name(&self, server: &LocalServer, at: BlockPos) -> String {
        let state = server.block(at.x, at.y, at.z).unwrap().unwrap();
        self.blocks.short_name(state).unwrap().to_owned()
    }
}

pub struct Player {
    link: LocalConnection,
    /// The window that is open, 0 for the own one, and the last state the server told of it.
    window: Cell<(i32, i32)>,
    own_state: Cell<i32>,
    slots: RefCell<BTreeMap<(i32, usize), Slot>>,
    sequence: Cell<i32>,
}

impl Player {
    pub fn join(server: &LocalServer, number: u128) -> Self {
        let player = Self {
            link: server.connect().unwrap(),
            window: Cell::default(),
            own_state: Cell::default(),
            slots: RefCell::default(),
            sequence: Cell::default(),
        };
        player.send(&Handshake {
            protocol_version: PROTOCOL,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        });
        player.send(&LoginStart {
            name: format!("Player{number}"),
            uuid: number,
        });
        player.link.recv_timeout(WAIT).unwrap();
        player.send(&LoginAcknowledged);
        loop {
            let payload = player.link.recv_timeout(WAIT).unwrap();
            match packet_id(&payload).unwrap() {
                cfg_cb::KnownPacks::ID => {
                    player.send(&cfg_sb::ClientInformation::default());
                    player.send(&cfg_sb::KnownPacks { packs: Vec::new() });
                }
                cfg_cb::FinishConfiguration::ID => break,
                _ => {}
            }
        }
        player.send(&cfg_sb::AcknowledgeFinishConfiguration);
        player.run(HOME);
        player.send(&MovePlayerStatusOnly { flags: 1 });
        player
    }

    pub fn send(&self, packet: &impl Packet) {
        self.link.send(packet.encode().unwrap()).unwrap();
    }

    /// Everything up to the answer to `seed`.
    pub fn rest(&self) -> Came {
        self.send(&ChatCommand {
            command: "seed".into(),
        });
        let mut came = Vec::new();
        loop {
            let payload = self.link.recv_timeout(WAIT).unwrap();
            if packet_id(&payload).unwrap() == SystemChat::ID {
                let line = SystemChat::decode(&payload).unwrap().content;
                if line.get("translate").and_then(Nbt::as_str) == Some("commands.seed.success") {
                    return came;
                }
            }
            self.follow(&payload);
            came.push(payload);
        }
    }

    fn follow(&self, payload: &[u8]) {
        if let Ok(open) = OpenScreen::decode(payload) {
            self.window.set((open.container_id, 0));
        } else if let Ok(content) = ContainerSetContent::decode(payload) {
            self.told(content.container_id, content.state_id);
            for (slot, item) in content.items.into_iter().enumerate() {
                let key = (content.container_id, slot);
                self.slots.borrow_mut().insert(key, item);
            }
        } else if let Ok(set) = ContainerSetSlot::decode(payload) {
            self.told(set.container_id, set.state_id);
            let key = (set.container_id, set.slot as usize);
            self.slots.borrow_mut().insert(key, set.item);
        }
    }

    fn told(&self, window: i32, state: i32) {
        if window == 0 {
            self.own_state.set(state);
        }
        if window == self.window.get().0 {
            self.window.set((window, state));
        }
    }

    /// What the server last said lies in a slot of the player's own menu.
    pub fn own(&self, slot: usize) -> Slot {
        let slots = self.slots.borrow();
        slots.get(&(0, slot)).cloned().unwrap_or_else(Slot::empty)
    }

    pub fn run(&self, typed: &str) -> Came {
        self.send(&ChatCommand {
            command: typed.into(),
        });
        self.rest()
    }

    /// Waits until the server has done `count` more ticks. A busy machine needs longer for them than
    /// 50 ms each.
    pub fn wait_ticks(&self, count: i32) -> Came {
        let mut came = Vec::new();
        let until = self.game_time(&mut came) + count;
        while self.game_time(&mut came) < until {
            std::thread::sleep(Duration::from_millis(25));
        }
        came
    }

    fn game_time(&self, came: &mut Came) -> i32 {
        let heard = self.run("time query gametime");
        let time = heard.iter().find_map(|payload| {
            let line = SystemChat::decode(payload).ok()?.content;
            let asked = line.get("translate")?.as_str()? == "commands.time.query";
            match line.get("with")? {
                Nbt::List(with) if asked => Some(with.first()?.get("")?.as_f64()? as i32),
                _ => None,
            }
        });
        came.extend(heard);
        time.unwrap()
    }

    /// Puts a stack into a slot of the own menu; the player has to be in Creative.
    pub fn put(&self, slot: i16, item: &Slot) {
        self.send(&SetCreativeModeSlot {
            slot,
            item: item.clone(),
        });
        self.rest();
    }

    pub fn select(&self, slot: i16) {
        self.send(&SetHeldSlot { slot });
    }

    pub fn use_on(&self, hand: i32, location: BlockPos, direction: i32) -> Came {
        self.sequence.set(self.sequence.get() + 1);
        self.send(&UseItemOn {
            hand,
            location,
            direction,
            cursor: [0.5, if direction == 1 { 1.0 } else { 0.5 }, 0.5],
            inside_block: false,
            world_border_hit: false,
            sequence: self.sequence.get(),
        });
        self.rest()
    }

    /// Places what is in the main hand on the floor at `AT`.
    pub fn place(&self) -> Came {
        self.use_on(0, FLOOR, 1)
    }

    pub fn click_block(&self, at: BlockPos) -> Came {
        self.use_on(0, at, 2)
    }

    pub fn click(&self, slot: i16, button: i8, mode: i32) -> Came {
        let (container_id, state_id) = self.window.get();
        self.send(&ContainerClick {
            container_id,
            state_id,
            slot,
            button,
            mode,
            changed_slots: Vec::new(),
            cursor: None,
        });
        self.rest()
    }

    pub fn close(&self) -> Came {
        self.send(&CloseContainer {
            container_id: self.window.get().0,
        });
        let came = self.rest();
        self.window.set((0, self.own_state.get()));
        came
    }

    fn dig(&self, status: i32, location: BlockPos) {
        self.sequence.set(self.sequence.get() + 1);
        self.send(&PlayerAction {
            status,
            location,
            face: 2,
            sequence: self.sequence.get(),
        });
    }

    /// Breaks a block at once in Creative.
    pub fn break_block(&self, at: BlockPos) -> Came {
        self.dig(0, at);
        self.rest()
    }

    /// Digs a block with the bare hand, as long as it takes.
    pub fn dig_out(&self, at: BlockPos) -> Came {
        self.dig(0, at);
        std::thread::sleep(DIG);
        self.dig(2, at);
        self.rest()
    }
}
