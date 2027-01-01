//! Clicks of `tools/server-probe/hands.py` on the real server, played in an own world: the same
//! block, the same stack, the same packet.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::sync::{Arc, OnceLock};

use mako_integrated_server::GameMode;
use mako_integrated_server::v774::{
    FlatBlocks, Output, PlayerMode, ServerConfig, ServerWorld, Session, item_blocks,
};
use mako_physics_v774::Direction;
use mako_protocol::Packet;
use mako_protocol::packet::{Handshake, NextState, packet_id};
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::entities::clientbound::{AcknowledgeBlockChange, OpenScreen};
use mako_protocol::v774::entities::serverbound::{PlayerAction, UseItem, UseItemOn};
use mako_protocol::v774::hud::SoundHolder;
use mako_protocol::v774::hud::clientbound::{BlockEvent, LevelEvent, Sound, SoundEntity};
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart};
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_protocol::v774::slot::clientbound::{ContainerSetContent, ContainerSetSlot};
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_world_v774::{AIR, BlockRegistry, BlockState, Dimension, ItemRegistry, placed_block_name};
use serde_json::{Map, Value, json};

use super::game_blocks::game;

pub type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

/// The clicked block of the probe, two and a half blocks in front of the player.
pub const AT: [i32; 3] = [0, 100, 2];
const FEET: [f64; 3] = [0.5, 100.0, -0.5];
/// Every item by its number, the empty hand in the place of air.
const CLICKS: &str = include_str!("../../../mako-physics-v774/data/clicks.txt");
/// The sound events by their number (`1.21.11-sound`).
const SOUNDS: &str = include_str!("../../traces/1.21.11-sound/sound-events.json");
const SNEAK: u8 = 0x20;
/// Slots of the player's own window.
const FIRST_CARRIED: usize = 9;
const MAIN_HAND: usize = 36;
const OFF_HAND: usize = 45;
/// The upper face is clicked when the record does not say.
const UP: i64 = 1;
/// Where a face is hit when the record does not say.
const CURSOR: [[f32; 3]; 6] = [
    [0.5, 0.0, 0.5],
    [0.5, 1.0, 0.5],
    [0.5, 0.75, 0.0],
    [0.5, 0.75, 1.0],
    [0.0, 0.75, 0.5],
    [1.0, 0.75, 0.5],
];
/// Looks at the middle of the floor below the clicked block, standing and sneaking.
const PITCH: f64 = 28.37;
const SNEAK_PITCH: f64 = 22.95;
/// The probe laid bedrock under everything.
const FLOOR: i32 = -1;

fn items(blocks: &BlockRegistry) -> ItemRegistry {
    let names = CLICKS.lines().next().unwrap_or_default().split(' ');
    ItemRegistry::from_listing(names.map(|name| {
        let name = if name == "-" { "air" } else { name };
        let mut components = Map::new();
        let places = blocks.default_state(placed_block_name(name));
        if places.is_some_and(|state| state != AIR) {
            let key = format!("block.minecraft.{name}");
            components.insert("minecraft:item_name".into(), json!({ "translate": key }));
        }
        // How long tools last was asked too (`damage=` in the cases); stack sizes are from the
        // Minecraft Wiki.
        let wears = match name {
            "shears" => Some(238),
            "flint_and_steel" => Some(64),
            // The iron ones. The others are not worn out here.
            _ if ["_axe", "_hoe", "_shovel"]
                .iter()
                .any(|kind| name.ends_with(kind)) =>
            {
                Some(250)
            }
            _ => None,
        };
        if let Some(durability) = wears {
            components.insert("minecraft:max_damage".into(), durability.into());
        }
        if matches!(
            name,
            "cod_bucket" | "salmon_bucket" | "pufferfish_bucket" | "tropical_fish_bucket"
        ) {
            components.insert(
                "minecraft:food".into(),
                json!({"nutrition": 2, "saturation": 0.4}),
            );
        }
        let single = wears.is_some()
            || name.ends_with("_bucket")
            || name == "potion"
            || name.starts_with("music_disc");
        let most = match name {
            _ if single => 1,
            "bucket" | "honey_bottle" => 16,
            _ => 64,
        };
        (format!("minecraft:{name}"), most, components)
    }))
}

fn clicked_cell(case: &Value) -> [i32; 3] {
    case["at"].as_array().map_or([0, 0, 0], |at| {
        std::array::from_fn(|i| at[i].as_i64().unwrap_or(0) as i32)
    })
}

/// A cell counted from the clicked block.
pub fn cell(text: &str) -> Result<[i32; 3]> {
    let numbers: Vec<i32> = text
        .split(' ')
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()?;
    Ok(numbers.try_into().map_err(|_| text)?)
}

/// A stack that was thrown into the world: where from, counted from the clicked cell, and how fast.
#[derive(Debug, PartialEq)]
pub struct Thrown {
    pub item: String,
    pub count: i32,
    pub place: [f64; 3],
    pub speed: [f64; 3],
    pub delay: u32,
}

/// What a click did.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// The blocks that are another one after the click, by their cell.
    pub changes: BTreeMap<[i32; 3], String>,
    /// Sounds, events and windows for the one who clicked and for everybody else, in order.
    pub own: Vec<Value>,
    pub others: Vec<Value>,
    /// The stacks in both hands and, by name, what else is carried.
    pub hands: [Value; 2],
    pub carried: BTreeMap<String, i32>,
    pub drops: Vec<Thrown>,
    /// The cells of which the one who clicked was told, with the state told last.
    pub told: BTreeMap<[i32; 3], String>,
    /// The clicked cell or the one beside it, when the one who clicked was not told what is there.
    /// The real server tells both after every Use Item On, whatever happened.
    pub untold: Vec<[i32; 3]>,
    /// The answer to the click came, and nothing after it.
    pub answered_last: bool,
    /// What the one who clicked was sent came in the order of the real server.
    pub in_order: bool,
}

pub struct OwnWorld {
    pub session: Session,
    pub world: ServerWorld,
    pub blocks: Arc<BlockRegistry>,
    pub items: Arc<ItemRegistry>,
    sequence: i32,
    filled: Vec<[i32; 3]>,
    in_order: bool,
}

impl OwnWorld {
    pub fn new() -> Result<Self> {
        let blocks = Arc::new(game()?.registry);
        let items = Arc::new(items(&blocks));
        let air = FlatBlocks {
            bedrock: AIR,
            dirt: AIR,
            grass: AIR,
            stone: AIR,
        };
        let mut world = ServerWorld::flat(Dimension::OVERWORLD, air);
        world.set_registry(blocks.clone());
        let mut own = Self {
            session: Session::new(ServerConfig {
                game_mode: GameMode::Creative,
                view_distance: 2,
                item_blocks: item_blocks(&items, &blocks),
                items: items.clone(),
                blocks: blocks.clone(),
                ..Default::default()
            }),
            world,
            blocks,
            items,
            sequence: 0,
            filled: Vec::new(),
            in_order: true,
        };
        own.send(&Handshake {
            protocol_version: 774,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        })?;
        own.send(&LoginStart {
            name: "Alice".into(),
            uuid: 1,
        })?;
        own.send(&LoginAcknowledged)?;
        own.send(&cfg_sb::ClientInformation::default())?;
        own.send(&cfg_sb::KnownPacks { packs: Vec::new() })?;
        own.send(&cfg_sb::AcknowledgeFinishConfiguration)?;
        for x in -6..=6 {
            for z in -8..=8 {
                let at = [x, FLOOR, z];
                let floor = own.empty(at)?;
                own.set(at, floor);
            }
        }
        own.look(FEET, 0.0, 0.0)?;
        Ok(own)
    }

    pub fn send(&mut self, packet: &impl Packet) -> Result<Output> {
        let mut out = Output::default();
        self.session
            .handle(&packet.encode()?, &mut self.world, None, &mut out)?;
        Ok(out)
    }

    fn look(&mut self, [x, y, z]: [f64; 3], yaw: f32, pitch: f32) -> Result {
        self.send(&play_sb::MovePlayerPosRot {
            x,
            y,
            z,
            yaw,
            pitch,
            flags: 1,
        })?;
        Ok(())
    }

    /// What stands in a cell of which the case says nothing.
    fn empty(&self, [_, y, _]: [i32; 3]) -> Result<BlockState> {
        if y == FLOOR {
            self.state("bedrock")
        } else {
            Ok(AIR)
        }
    }

    pub fn state(&self, name: &str) -> Result<BlockState> {
        let id = format!("minecraft:{name}");
        let (short, given) = id.split_once('[').unwrap_or((&id, ""));
        let mut state = self
            .blocks
            .default_state(short)
            .ok_or_else(|| name.to_string())?;
        for pair in given
            .trim_end_matches(']')
            .split(',')
            .filter(|pair| !pair.is_empty())
        {
            let (key, value) = pair.split_once('=').ok_or("property")?;
            state = self
                .blocks
                .with_property(state, key, value)
                .ok_or_else(|| name.to_string())?;
        }
        Ok(state)
    }

    fn name_of(&self, state: BlockState) -> String {
        let name = self.blocks.state_name(state).unwrap_or_default();
        name.trim_start_matches("minecraft:").to_string()
    }

    fn block(&mut self, [x, y, z]: [i32; 3]) -> BlockState {
        self.world
            .block(AT[0] + x, AT[1] + y, AT[2] + z)
            .unwrap_or(AIR)
    }

    fn set(&mut self, [x, y, z]: [i32; 3], state: BlockState) {
        self.world.set_block(AT[0] + x, AT[1] + y, AT[2] + z, state);
    }

    /// A stack as a command names it: `bucket 3`, `shears[damage=236]`.
    fn stack(&self, text: &str) -> Result<Slot> {
        let (text, count) = text.rsplit_once(' ').unwrap_or((text, "1"));
        let (name, added) = text.split_once('[').unwrap_or((text, ""));
        let damage = added.strip_prefix("damage=");
        let damage = damage.map(|rest| rest.trim_end_matches(']'));
        let item = self
            .items
            .index(&format!("minecraft:{name}"))
            .ok_or_else(|| text.to_string())?;
        let damage: Option<i32> = damage.map(str::parse).transpose()?;
        Ok(Slot {
            count: count.parse()?,
            item_id: i32::from(item),
            added: damage.map(DataComponent::Damage).into_iter().collect(),
            removed: Vec::new(),
        })
    }

    fn change_mode(&mut self, mode: PlayerMode) -> Result {
        if self.session.mode() != mode {
            self.session.change_mode(mode, &mut Output::default())?;
        }
        Ok(())
    }

    /// Both hands hold these stacks. The other slots have room or, for a `full` pack, none.
    fn hold(&mut self, main: Option<&str>, off: Option<&str>, full: bool) -> Result {
        self.change_mode(PlayerMode::Creative)?;
        for menu in FIRST_CARRIED..=OFF_HAND {
            let stack = match menu {
                MAIN_HAND => main,
                OFF_HAND => off,
                _ => full.then_some("dirt 64"),
            };
            let item = stack.map_or(Ok(Slot::empty()), |text| self.stack(text))?;
            if self.session.inventory().player_slots[menu] != item {
                let slot = i16::try_from(menu)?;
                self.send(&SetCreativeModeSlot { slot, item })?;
            }
        }
        Ok(())
    }

    pub fn held_item(&self) -> String {
        self.item_name(&self.session.inventory().player_slots[MAIN_HAND])
    }

    /// Sends the click of `case` to the world and hands back the answer.
    pub fn answer(&mut self, case: &Value) -> Result<Output> {
        for at in std::mem::take(&mut self.filled) {
            let empty = self.empty(at)?;
            self.set(at, empty);
        }
        for (at, state) in self.field(case)? {
            self.set(at, state);
            self.filled.push(at);
        }
        self.hold(
            case["item"].as_str(),
            case["off"].as_str(),
            case["pack"] == "full",
        )?;
        let mode = case["mode"].as_str().unwrap_or("survival");
        self.change_mode(PlayerMode::from_name(mode).ok_or("mode")?)?;
        let sneaks = case["sneak"] == true;
        let pitch = if sneaks { SNEAK_PITCH } else { PITCH };
        let pitch = case["pitch"].as_f64().unwrap_or(pitch) as f32;
        let yaw = case["yaw"].as_f64().unwrap_or(0.0) as f32;
        let feet = case["feet"].as_array().map_or(FEET, |given| {
            std::array::from_fn(|i| given[i].as_f64().unwrap_or(FEET[i]))
        });
        self.look(feet, yaw, pitch)?;
        self.send(&play_sb::PlayerInput {
            inputs: if sneaks { SNEAK } else { 0 },
        })?;
        let hand = case["hand"].as_i64().unwrap_or(0) as i32;
        let [x, y, z] = clicked_cell(case);
        let face = case["face"].as_i64().unwrap_or(UP) as i32;
        let how = case["how"].as_str().unwrap_or("on");
        let mut out = Output::default();
        let at = BlockPos {
            x: AT[0] + x,
            y: AT[1] + y,
            z: AT[2] + z,
        };
        self.in_order = true;
        if how == "hit" {
            self.sequence += 1;
            return self.send(&PlayerAction {
                status: 0,
                location: at,
                face: i8::try_from(face)?,
                sequence: self.sequence,
            });
        }
        if how != "item" {
            let cursor = case["cursor"]
                .as_array()
                .map_or(CURSOR[usize::try_from(face)?], |given| {
                    std::array::from_fn(|i| given[i].as_f64().unwrap_or(0.0) as f32)
                });
            self.sequence += 1;
            out = self.send(&UseItemOn {
                hand,
                location: at,
                direction: face,
                cursor,
                inside_block: false,
                world_border_hit: false,
                sequence: self.sequence,
            })?;
            self.in_order &= in_order(&out.own)?;
        }
        if how != "on" {
            self.sequence += 1;
            let then = self.send(&UseItem {
                hand,
                sequence: self.sequence,
                yaw,
                pitch,
            })?;
            self.in_order &= in_order(&then.own)?;
            out.own.extend(then.own);
            out.broadcast.extend(then.broadcast);
            out.others.extend(then.others);
            out.drops.extend(then.drops);
        }
        Ok(out)
    }

    /// The blocks that stand there before the click.
    fn field(&self, case: &Value) -> Result<BTreeMap<[i32; 3], BlockState>> {
        let mut field = BTreeMap::from([([0, -1, 0], self.state("grass_block")?)]);
        for (at, name) in case["blocks"].as_object().ok_or("blocks")? {
            field.insert(cell(at)?, self.state(name.as_str().ok_or("state")?)?);
        }
        Ok(field)
    }

    /// Plays a click as the probe wrote it down.
    pub fn click(&mut self, case: &Value) -> Result<Outcome> {
        let out = self.answer(case)?;
        let mut found = self.outcome(&self.field(case)?, &out, self.sequence)?;
        if !matches!(case["how"].as_str(), Some("item" | "hit")) {
            let [x, y, z] = clicked_cell(case);
            let face = case["face"].as_i64().unwrap_or(UP) as i32;
            let (dx, dy, dz) = Direction::from_id(face).ok_or("face")?.offset();
            for at in [[x, y, z], [x + dx, y + dy, z + dz]] {
                let now = self.block(at);
                if found.told.get(&at) != Some(&self.name_of(now)) {
                    found.untold.push(at);
                }
            }
        }
        // The next click starts with an empty field.
        self.filled.extend(found.changes.keys());
        Ok(found)
    }

    fn outcome(
        &mut self,
        before: &BTreeMap<[i32; 3], BlockState>,
        out: &Output,
        sequence: i32,
    ) -> Result<Outcome> {
        let mut found = Outcome {
            in_order: self.in_order,
            ..Outcome::default()
        };
        for x in -2..=2 {
            for y in -2..=3 {
                for z in -4..=4 {
                    let at = [x, y, z];
                    let now = self.block(at);
                    let was = match before.get(&at) {
                        Some(state) => *state,
                        None => self.empty(at)?,
                    };
                    if now != was {
                        found.changes.insert(at, self.name_of(now));
                    }
                }
            }
        }
        for payload in out.broadcast.iter().chain(&out.others) {
            found.others.extend(heard(payload)?);
        }
        for payload in out.broadcast.iter().chain(&out.own) {
            found.own.extend(heard(payload)?);
            if packet_id(payload)? == play_cb::BlockUpdate::ID {
                let update = play_cb::BlockUpdate::decode(payload)?;
                let at = update.location;
                let state = BlockState::try_from(update.block_state)?;
                let at = [at.x - AT[0], at.y - AT[1], at.z - AT[2]];
                found.told.insert(at, self.name_of(state));
            }
        }
        if let Some(last) = out.own.last()
            && packet_id(last)? == AcknowledgeBlockChange::ID
        {
            found.answered_last = AcknowledgeBlockChange::decode(last)?.sequence == sequence;
        }
        for drop in &out.drops {
            found.drops.push(Thrown {
                item: self.item_name(&drop.stack),
                count: drop.stack.count,
                place: std::array::from_fn(|i| drop.position[i] - f64::from(AT[i])),
                speed: drop.velocity,
                delay: drop.pickup_delay,
            });
        }
        let slots = self.session.inventory().player_slots.clone();
        for (menu, stack) in slots.iter().enumerate() {
            let hand = match menu {
                MAIN_HAND => 0,
                OFF_HAND => 1,
                _ if stack.is_empty() => continue,
                _ => {
                    *found.carried.entry(self.item_name(stack)).or_default() += stack.count;
                    continue;
                }
            };
            if !stack.is_empty() {
                let worn = stack.added.iter().find_map(|component| match component {
                    DataComponent::Damage(damage) => Some(*damage),
                    _ => None,
                });
                found.hands[hand] = json!([self.item_name(stack), stack.count, worn.unwrap_or(0)]);
            }
        }
        Ok(found)
    }

    fn item_name(&self, stack: &Slot) -> String {
        let id = u16::try_from(stack.item_id).unwrap_or(0);
        let name = self.items.name(id).unwrap_or_default();
        name.trim_start_matches("minecraft:").to_string()
    }
}

/// A window and what is in it, then the cells, then changed slots, then the answer.
fn in_order(own: &[Vec<u8>]) -> Result<bool> {
    let mut steps = Vec::new();
    for payload in own {
        steps.extend(match packet_id(payload)? {
            OpenScreen::ID | ContainerSetContent::ID => Some(0),
            play_cb::BlockUpdate::ID => Some(1),
            ContainerSetSlot::ID => Some(2),
            AcknowledgeBlockChange::ID => Some(3),
            _ => None,
        });
    }
    Ok(steps.is_sorted())
}

fn event_name(sound: &SoundHolder) -> String {
    static NAMES: OnceLock<HashMap<i64, String>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        let report: Value = serde_json::from_str(SOUNDS).unwrap_or_default();
        let entries = report["minecraft:sound_event"]["entries"].as_object();
        entries
            .into_iter()
            .flatten()
            .filter_map(|(name, entry)| Some((entry["protocol_id"].as_i64()?, name.clone())))
            .collect()
    });
    let name = match sound {
        SoundHolder::Direct(own) => &own.name,
        SoundHolder::Registry(id) => match names.get(&i64::from(*id)) {
            Some(name) => name,
            None => return id.to_string(),
        },
    };
    name.trim_start_matches("minecraft:").to_string()
}

/// A sound, an event or a window as the probe writes it, `None` for other packets.
fn heard(payload: &[u8]) -> Result<Option<Value>> {
    let place = |at: BlockPos| json!([at.x - AT[0], at.y - AT[1], at.z - AT[2]]);
    Ok(match packet_id(payload)? {
        Sound::ID => {
            let sound = Sound::decode(payload)?;
            // What placed blocks sound like for the others is not asked here.
            if event_name(&sound.sound).ends_with(".place") {
                return Ok(None);
            }
            let at = [sound.x, sound.y, sound.z].map(|v| f64::from(v) / 8.0);
            let at: [f64; 3] = std::array::from_fn(|i| at[i] - f64::from(AT[i]));
            Some(json!([
                "sound",
                event_name(&sound.sound),
                sound.source,
                at,
                sound.volume,
                sound.pitch
            ]))
        }
        SoundEntity::ID => {
            let sound = SoundEntity::decode(payload)?;
            Some(json!([
                "entity_sound",
                event_name(&sound.sound),
                sound.source,
                sound.volume,
                sound.pitch
            ]))
        }
        LevelEvent::ID => {
            let event = LevelEvent::decode(payload)?;
            Some(json!([
                "event",
                event.event,
                place(event.location),
                event.data
            ]))
        }
        BlockEvent::ID => {
            let event = BlockEvent::decode(payload)?;
            Some(json!([
                "block_event",
                place(event.location),
                event.b0,
                event.b1
            ]))
        }
        OpenScreen::ID => Some(json!(["window"])),
        _ => None,
    })
}

/// Whether a sound, an event or a stack is the recorded one. A number left to chance is written as its range.
fn same_entry(ours: &Value, theirs: &Value) -> bool {
    let (Some(ours), Some(theirs)) = (ours.as_array(), theirs.as_array()) else {
        return false;
    };
    ours.len() == theirs.len()
        && ours.iter().zip(theirs).all(|(ours, theirs)| {
            if theirs == "block" {
                return ours.is_number();
            }
            match (ours.as_f64(), theirs.as_f64(), theirs.as_array()) {
                (Some(ours), Some(theirs), _) => (ours - theirs).abs() < 1e-3,
                (Some(ours), None, Some(range)) => {
                    let end = |i: usize| range[i].as_f64().unwrap_or(f64::NAN);
                    ours >= end(0) - 1e-3 && ours <= end(1) + 1e-3
                }
                _ => ours == theirs || same_entry(ours, theirs),
            }
        })
}

fn same_lists(ours: &[Value], theirs: &Value) -> bool {
    let theirs = theirs.as_array().map_or(&[][..], Vec::as_slice);
    ours.len() == theirs.len() && ours.iter().zip(theirs).all(|(a, b)| same_entry(a, b))
}

/// Plays every recorded click of `text` and lists what an own world does in another way.
pub fn differences(own: &mut OwnWorld, text: &str) -> Result<(usize, Vec<String>)> {
    let mut wrong = Vec::new();
    let mut clicks = 0;
    for line in text.lines() {
        let record: Value = serde_json::from_str(line)?;
        let mut cases = Vec::new();
        for pair in record["pairs"].as_array().into_iter().flatten() {
            let (from, to) = pair
                .as_str()
                .and_then(|p| p.split_once('>'))
                .ok_or("pair")?;
            let mut case = record["case"].clone();
            case["blocks"]["0 0 0"] = from.into();
            let mut changes = record["changes"].as_object().cloned().unwrap_or_default();
            if !to.is_empty() {
                changes.insert("0 0 0".into(), to.into());
            }
            cases.push((case, Value::Object(changes)));
        }
        if cases.is_empty() {
            cases.push((record["case"].clone(), record["changes"].clone()));
        }
        for (case, changes) in cases {
            clicks += 1;
            let found = own.click(&case)?;
            let missed = missed(&found, &changes, &record)?;
            if !missed.is_empty() {
                wrong.push(format!("{case}: {}", missed.join("; ")));
            }
        }
    }
    Ok((clicks, wrong))
}

fn missed(found: &Outcome, changes: &Value, record: &Value) -> Result<Vec<String>> {
    let mut missed = Vec::new();
    let mut theirs = BTreeMap::new();
    for (at, state) in changes.as_object().ok_or("changes")? {
        theirs.insert(cell(at)?, state.as_str().ok_or("state")?.to_string());
    }
    if found.changes != theirs {
        missed.push(format!("blocks {:?}, really {theirs:?}", found.changes));
    }
    for (who, ours) in [("own", &found.own), ("others", &found.others)] {
        if !same_lists(ours, &record[who]) {
            missed.push(format!("{who} {ours:?}, really {}", record[who]));
        }
    }
    let hands = json!(found.hands);
    if hands != record["hands"] {
        missed.push(format!("hands {hands}, really {}", record["hands"]));
    }
    let carried = json!(found.carried);
    if !(found.carried.is_empty() && record["carried"].is_null()) && carried != record["carried"] {
        missed.push(format!("carried {carried}, really {}", record["carried"]));
    }
    let mut drops: Vec<_> = found
        .drops
        .iter()
        .map(|drop| (&drop.item, drop.count))
        .collect();
    drops.sort();
    let drops: Vec<Value> = drops.iter().map(|drop| json!(drop)).collect();
    // What falls out of some blocks is up to the loot tables.
    if record["drops"] != "loot" && !same_lists(&drops, &record["drops"]) {
        missed.push(format!("drops {drops:?}, really {}", record["drops"]));
    }
    for (at, state) in &theirs {
        if found.told.get(at) != Some(state) {
            missed.push(format!("told {:?} about {at:?}", found.told.get(at)));
        }
    }
    missed.extend(
        found
            .untold
            .iter()
            .map(|at| format!("not told about {at:?}")),
    );
    if !found.answered_last {
        missed.push("the answer is not the last packet".into());
    }
    if !found.in_order {
        missed.push("the packets come in another order".into());
    }
    Ok(missed)
}

pub fn report(clicks: usize, wrong: &[String]) -> String {
    let shown = wrong[..wrong.len().min(40)].join("\n");
    format!("{} of {clicks} clicks differ:\n{shown}", wrong.len())
}
