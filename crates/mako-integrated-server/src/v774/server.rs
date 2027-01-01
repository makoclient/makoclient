mod chat;
pub(super) mod commands;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use mako_protocol::packet::{Packet, packet_id};
use mako_protocol::v774::entities::clientbound as ent_cb;
use mako_protocol::v774::entities::serverbound::{Interact, InteractKind};
use mako_protocol::v774::hud::clientbound::{DamageEvent, TakeItemEntity};
use mako_protocol::v774::login::ProfileProperty;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound::{self as play_cb, BlockUpdate};
use mako_protocol::v774::slot::Slot;
use mako_world_v774::block_sounds::use_event;
use mako_world_v774::{BlockState, menu_index_to_player_inventory_slot};

#[cfg(test)]
mod chat_tests;
mod farm;
#[cfg(test)]
mod hostile_tests;
mod lids;
mod line;
#[cfg(test)]
mod looks_tests;
#[cfg(test)]
mod pause_tests;
mod players;
mod stoves;
#[cfg(test)]
mod window_tests;

use self::line::{Entrance, Outlet, Queue};
use super::chests::ChestStore;
use super::doubled;
use super::experience::whole_points;
use super::falling::{Around, FallingBlocks, MAX_FALLING};
use super::guests::{DUPLICATE_LOGIN, Guest, NAME_TAKEN, goodbye};
use super::item_data::{Budget, to_saved};
use super::items::{ItemDrop, ItemEntities, Rng};
use super::maps::MapStore;
use super::mob_sounds::SOUND_CATEGORY_BLOCKS;
use super::mobs::named_sound_payload;
use super::mobs::{Attacker, MobOutput, Mobs, PlayerRef, World as MobWorld, weapon};
use super::registries::item_blocks;
use super::save::{PlayerDataV774, SaveTarget, SavedSlotV774, VANILLA_GENERATOR};
use super::save::{SavedChunkV774, WorldTypeV774, write_player};
use super::session::{Output, Phase, PlayerMode, ServerConfig, Session, SleepConditions};
use super::terrain::TerrainBlocks;
use super::vitals::fall_reset_states;
use super::weather::Weather;
use super::world::{FlatBlocks, ServerWorld};
use crate::error::ServerError;
use crate::overworld::GENERATOR_VERSION;
use crate::save::{PlayerState, SaveError, now_ms};

const TICK: Duration = Duration::from_millis(50);
const AUTOSAVE_TICKS: u64 = 900;
const TIME_SYNC_TICKS: u64 = 20;
/// How often columns nobody is near are dropped, and how far past the view distance they stay
/// (mobs and lamp searches reach a little beyond it).
const EVICT_TICKS: u64 = 200;
const EVICT_MARGIN: i32 = 4;
/// How long blocks may go on falling while the world closes, so that a mountain of sand does not
/// hold it open. The deepest fall takes about 330 ticks.
const MAX_FALL_TICKS: u32 = 10_000;
// New worlds start at sunrise + 1000 ticks, like vanilla's first morning.
const START_TIME_OF_DAY: i64 = 1000;
/// How much of a tick the chunks for all guests together may take, give or take one chunk.
const GUEST_CHUNKS_TIME: Duration = Duration::from_millis(10);
/// How long the messages are read after every tick, however late the next one is.
const INBOX_TIME: Duration = Duration::from_millis(10);
const POSITION_QUANTUM: f64 = 4096.0;
pub(super) const MAX_QUANTIZED_DELTA: i64 = 32_767;

pub(super) fn angle_byte(degrees: f32) -> i8 {
    // Wrap first: a float-to-int cast saturates, so 200 degrees would stick at 127.
    (degrees.rem_euclid(360.0) * (256.0 / 360.0)) as u8 as i8
}

pub(super) fn quantized(position: [f64; 3]) -> [i64; 3] {
    position.map(|v| (v * POSITION_QUANTUM).floor() as i64)
}

/// What the owner of an open world chose for the others who join it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guests {
    pub mode: PlayerMode,
    pub commands: bool,
}

enum Inbound {
    Open(u64, Outlet, Option<(Guests, Queue, Option<Guest>)>),
    Packet(u64, Vec<u8>),
    Close(u64),
    SetBlock(BlockPos, u32),
    GetBlock(i32, i32, i32, Sender<Option<BlockState>>),
    /// What the guests see of the player whose world it is.
    OwnerSkin(Vec<ProfileProperty>),
    Shutdown,
}

pub struct LocalConnection {
    peer: u64,
    to_server: Sender<Inbound>,
    from_server: Receiver<Vec<u8>>,
    guest: Option<GuestSide>,
}

struct GuestSide {
    entrance: Entrance,
    unread: Arc<AtomicUsize>,
}

impl LocalConnection {
    /// Hands a packet to the server. A guest waits here while the server has too many of its own.
    pub fn send(&self, payload: Vec<u8>) -> Result<(), ServerError> {
        if let Some(guest) = &self.guest {
            guest.entrance.wait(payload.len())?;
        }
        self.to_server
            .send(Inbound::Packet(self.peer, payload))
            .map_err(|_| ServerError::Disconnected)
    }

    pub fn try_recv(&self) -> Result<Option<Vec<u8>>, ServerError> {
        match self.from_server.try_recv() {
            Ok(payload) => Ok(Some(self.taken(payload))),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(ServerError::Disconnected),
        }
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<Vec<u8>, ServerError> {
        match self.from_server.recv_timeout(timeout) {
            Ok(payload) => Ok(self.taken(payload)),
            Err(RecvTimeoutError::Timeout) => Err(ServerError::Timeout),
            Err(RecvTimeoutError::Disconnected) => Err(ServerError::Disconnected),
        }
    }

    fn taken(&self, payload: Vec<u8>) -> Vec<u8> {
        if let Some(guest) = &self.guest {
            line::taken(&guest.unread, &payload);
        }
        payload
    }
}

impl Drop for LocalConnection {
    fn drop(&mut self) {
        let _ = self.to_server.send(Inbound::Close(self.peer));
    }
}

/// The averaged time one server tick took, in microseconds, of the last integrated server that ran
/// (the debug screen's `Integrated server @ x/50.0 ms`).
static TICK_MICROS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How long a tick of the integrated server takes, averaged over the last 50 or so, in ms.
pub fn tick_millis() -> f32 {
    TICK_MICROS.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0
}

/// How many ticks the last integrated server ran and how long the newest took, in microseconds.
static LAST_TICK: AtomicU64 = AtomicU64::new(0);

/// The number of the integrated server's newest tick, which wraps around, and its time in ms.
pub fn last_tick() -> (u32, f32) {
    let packed = LAST_TICK.load(std::sync::atomic::Ordering::Relaxed);
    ((packed >> 32) as u32, packed as u32 as f32 / 1000.0)
}

fn note_tick(took: Duration) {
    let took = took.as_micros().min(u128::from(u32::MAX)) as f32;
    let number = ((last_tick().0).wrapping_add(1) as u64) << 32;
    LAST_TICK.store(number | u64::from(took as u32), Ordering::Relaxed);
    let average = TICK_MICROS.load(Ordering::Relaxed) as f32;
    TICK_MICROS.store(
        (average + (took - average) * 0.02) as u32,
        Ordering::Relaxed,
    );
}

/// The way into a running world. It does not keep the world open.
#[derive(Clone)]
pub(super) struct Entry {
    inbox: Sender<Inbound>,
    next_peer: Arc<AtomicU64>,
}

impl Entry {
    pub(super) fn dress_owner(&self, skin: Vec<ProfileProperty>) {
        let _ = self.inbox.send(Inbound::OwnerSkin(skin));
    }

    /// `guests` is what a guest may do and, once it has logged in, who it is.
    pub(super) fn connect(
        &self,
        guests: Option<(Guests, Option<Guest>)>,
    ) -> Result<LocalConnection, ServerError> {
        let peer = self.next_peer.fetch_add(1, Ordering::Relaxed);
        let (tx, from_server) = crossbeam_channel::unbounded();
        let (guests, side) = match guests {
            Some((guests, guest)) => {
                let (entrance, queue) = line::queue();
                let unread = Arc::new(AtomicUsize::new(0));
                (
                    Some((guests, queue, guest)),
                    Some(GuestSide { entrance, unread }),
                )
            }
            None => (None, None),
        };
        let outlet = Outlet::new(tx, side.as_ref().map(|side| side.unread.clone()));
        self.inbox
            .send(Inbound::Open(peer, outlet, guests))
            .map_err(|_| ServerError::Disconnected)?;
        Ok(LocalConnection {
            peer,
            to_server: self.inbox.clone(),
            from_server,
            guest: side,
        })
    }
}

pub struct LocalServer {
    entry: Entry,
    thread: Option<JoinHandle<Option<SaveError>>>,
}

impl LocalServer {
    pub fn spawn(config: ServerConfig, blocks: FlatBlocks) -> Result<Self, ServerError> {
        let world = ServerWorld::flat(config.dimension, blocks);
        Self::spawn_inner(config, world, None)
    }

    pub fn spawn_generated(
        config: ServerConfig,
        blocks: TerrainBlocks,
        seed: i64,
    ) -> Result<Self, ServerError> {
        let world = ServerWorld::generated(config.dimension, blocks, seed);
        Self::spawn_inner(config, world, None)
    }

    pub fn spawn_saved(
        mut config: ServerConfig,
        blocks: FlatBlocks,
        mut target: SaveTarget,
    ) -> Result<Self, ServerError> {
        config.game_mode = target.meta.game_mode;
        config.hardcore = target.meta.hardcore;
        // Kept on its own from now on: the game mode of the world can change.
        target.meta.commands = Some(target.meta.allows_commands());
        config.commands = config.one_player && target.meta.allows_commands();
        config.fall_reset_states = fall_reset_states(&target.blocks).into();
        config.item_blocks = item_blocks(&target.items, &target.blocks);
        config.items = target.items.clone();
        config.blocks = target.blocks.clone();
        let mut world = match target.meta.world_type {
            WorldTypeV774::Flat => ServerWorld::flat(config.dimension, blocks),
            WorldTypeV774::Generated if target.meta.generator >= VANILLA_GENERATOR => {
                let files = target.vanilla.as_ref().ok_or_else(|| {
                    ServerError::Worldgen("the player's game files were not found".into())
                })?;
                ServerWorld::generated_vanilla(
                    config.dimension,
                    files,
                    &target.blocks,
                    target.meta.seed,
                )
                .map_err(ServerError::Worldgen)?
            }
            WorldTypeV774::Generated if target.meta.generator >= GENERATOR_VERSION => {
                ServerWorld::generated_current(config.dimension, &target.blocks, target.meta.seed)
            }
            WorldTypeV774::Generated => ServerWorld::generated(
                config.dimension,
                TerrainBlocks::from_registry(&target.blocks),
                target.meta.seed,
            ),
        };
        for (cx, cz) in target.chunks.positions() {
            let Some(chunk) = target.chunks.get(cx, cz) else {
                continue;
            };
            if !world.apply_chunk(cx, cz, &chunk.sections) {
                return Err(ServerError::Save(SaveError::damaged(
                    "chunk file",
                    "a section is outside the world",
                )));
            }
        }
        world.set_registry(target.blocks.clone());
        world.load_block_data(target.dir());
        Self::spawn_inner(config, world, Some(target))
    }

    fn spawn_inner(
        config: ServerConfig,
        mut world: ServerWorld,
        save: Option<SaveTarget>,
    ) -> Result<Self, ServerError> {
        if config.blocks.state_count() > 0 {
            world.set_light_opacity(super::world::light_opacity(&config.blocks));
            world.set_registry(config.blocks.clone());
        }
        let (inbox, rx) = crossbeam_channel::unbounded();
        let thread = std::thread::Builder::new()
            .name("mako-integrated-server-v774".into())
            .spawn(move || thread_main(rx, config, world, save))
            .map_err(ServerError::Spawn)?;
        Ok(Self {
            entry: Entry {
                inbox,
                next_peer: Arc::new(AtomicU64::new(1)),
            },
            thread: Some(thread),
        })
    }

    pub fn connect(&self) -> Result<LocalConnection, ServerError> {
        self.entry.connect(None)
    }

    pub(super) fn entry(&self) -> Entry {
        self.entry.clone()
    }

    pub fn set_block(&self, pos: BlockPos, state: u32) -> Result<(), ServerError> {
        self.entry
            .inbox
            .send(Inbound::SetBlock(pos, state))
            .map_err(|_| ServerError::Disconnected)
    }

    pub fn block(&self, x: i32, y: i32, z: i32) -> Result<Option<BlockState>, ServerError> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.entry
            .inbox
            .send(Inbound::GetBlock(x, y, z, tx))
            .map_err(|_| ServerError::Disconnected)?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| ServerError::Timeout)
    }

    pub fn shutdown(mut self) -> Result<(), ServerError> {
        self.entry
            .inbox
            .send(Inbound::Shutdown)
            .map_err(|_| ServerError::Disconnected)?;
        if let Some(thread) = self.thread.take() {
            match thread.join() {
                Ok(Some(error)) => return Err(ServerError::Save(error)),
                Ok(None) => {}
                Err(_) => return Err(ServerError::Join),
            }
        }
        Ok(())
    }
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        let _ = self.entry.inbox.send(Inbound::Shutdown);
        if let Some(thread) = self.thread.take()
            && let Ok(Some(error)) = thread.join()
        {
            log::error!("the 1.21.11 world was not fully saved: {error}");
        }
    }
}

struct Peer {
    session: Session,
    tx: Outlet,
    /// The packets of a guest that wait for their turn.
    queue: Option<Queue>,
    announced: bool,
    /// What the others were told about both hands and the armour.
    told_equipment: [Slot; 6],
    /// How many ticks the player has been dead for.
    lain: u32,
    last_pos: [f64; 3],
    last_yaw: i8,
    last_pitch: i8,
    last_attack: u64,
    /// How many player messages this one got; each carries its number.
    lines_told: i32,
    /// Falls by one with every tick (`chat.rs`).
    haste: u32,
}

impl Peer {
    /// The one life of a hardcore world is over. A guest's death ends the world for nobody else.
    fn lost(&self) -> bool {
        !self.session.is_guest() && (self.session.vitals().dead || self.session.is_spectator())
    }
}

fn player_data(target: &SaveTarget, session: &Session) -> PlayerDataV774 {
    let mut data = PlayerDataV774::new();
    let vitals = session.vitals();
    data.dead = vitals.dead;
    data.spectator = session.is_spectator();
    data.mode = Some(session.mode().id());
    data.vitals = Some(vitals.to_saved());
    data.score = session.score();
    data.bed = session.bed_spawn();
    let position = session.position();
    data.position = Some(PlayerState {
        x: position[0],
        y: position[1],
        z: position[2],
        yaw: session.yaw(),
        pitch: session.pitch(),
    });
    data.experience = session.experience_total();
    data.selected = i64::from(session.inventory().held_slot);
    data.recipes = session.unlocked_recipe_names();
    let mut budget = Budget::player();
    for (menu, slot) in session.inventory().player_slots.iter().enumerate() {
        let Some(player_slot) = menu_index_to_player_inventory_slot(menu) else {
            continue;
        };
        if let Some(stack) = to_saved(slot, &target.items, &mut budget) {
            data.inventory.push(SavedSlotV774 {
                slot: i64::from(player_slot),
                stack,
            });
        }
    }
    data
}

struct State {
    config: ServerConfig,
    world: ServerWorld,
    /// By number, so in the order they came.
    peers: BTreeMap<u64, Peer>,
    save: Option<SaveTarget>,
    /// What the last save could not write.
    save_error: Option<SaveError>,
    /// Why the file of a player who left is not up to date. No later save makes up for it.
    lost_player: Option<SaveError>,
    tick: u64,
    /// Counts the ticks as well, and goes on while the world stands still.
    beats: u64,
    world_age: i64,
    time_of_day: i64,
    items: ItemEntities,
    mobs: Mobs,
    physics: mako_physics_v774::BlockPhysicsTable,
    weather: Weather,
    lids: lids::Lids,
    pressed: BTreeMap<(i32, i32, i32), u64>,
    falling: FallingBlocks,
}

impl State {
    fn broadcast(&mut self, payloads: &[Vec<u8>]) {
        self.broadcast_except(0, payloads);
    }

    fn broadcast_except(&mut self, exclude: u64, payloads: &[Vec<u8>]) {
        for (id, peer) in &self.peers {
            if *id == exclude || peer.session.phase() != Phase::Play {
                continue;
            }
            for payload in payloads {
                let _ = peer.tx.send(payload.clone());
            }
        }
    }

    /// A player used a bed: the time, the weather and the monsters around it decide.
    fn use_bed(&mut self, id: u64, clicked: BlockPos, out: &mut Output) {
        let monsters_near = self.mobs.iter().any(|mob| {
            mob.kind.hostile()
                && (mob.position[0] - f64::from(clicked.x) - 0.5).abs() <= 8.0
                && (mob.position[1] - f64::from(clicked.y)).abs() <= 5.0
                && (mob.position[2] - f64::from(clicked.z) - 0.5).abs() <= 8.0
        });
        let conditions = SleepConditions {
            time_of_day: self.time_of_day,
            raining: self.weather.raining(),
            thundering: self.weather.thundering(),
            monsters_near,
        };
        if let Some(peer) = self.peers.get_mut(&id)
            && let Err(error) = peer
                .session
                .use_bed(&mut self.world, clicked, conditions, out)
        {
            log::warn!("cannot use a bed: {error}");
        }
    }

    fn tick_entities(&mut self) {
        let mut moves: Vec<(u64, Vec<Vec<u8>>)> = Vec::new();
        for (id, peer) in &mut self.peers {
            if !peer.announced || peer.session.phase() != Phase::Play || peer.gone() {
                continue;
            }
            let entity_id = peer.session.entity_id();
            let position = peer.session.position();
            let yaw = angle_byte(peer.session.yaw());
            let pitch = angle_byte(peer.session.pitch());
            let on_ground = peer.session.on_ground();
            let before = quantized(peer.last_pos);
            let after = quantized(position);
            let moved = before != after;
            let rotated = yaw != peer.last_yaw || pitch != peer.last_pitch;
            let overflow = moved
                && after
                    .iter()
                    .zip(before)
                    .any(|(a, b)| (a - b).abs() > MAX_QUANTIZED_DELTA);
            let mut payloads = Vec::new();
            if overflow {
                if let Ok(payload) = (ent_cb::TeleportEntity {
                    entity_id,
                    position,
                    motion: [0.0; 3],
                    yaw: peer.session.yaw(),
                    pitch: peer.session.pitch(),
                    relative: 0,
                    on_ground,
                })
                .encode()
                {
                    payloads.push(payload);
                }
            } else {
                let delta: Vec<i16> = after
                    .iter()
                    .zip(before)
                    .map(|(a, b)| (a - b) as i16)
                    .collect();
                let packet = match (moved, rotated) {
                    (true, true) => (ent_cb::MoveEntityPosRot {
                        entity_id,
                        dx: delta[0],
                        dy: delta[1],
                        dz: delta[2],
                        yaw,
                        pitch,
                        on_ground,
                    })
                    .encode()
                    .ok(),
                    (true, false) => (ent_cb::MoveEntityPos {
                        entity_id,
                        dx: delta[0],
                        dy: delta[1],
                        dz: delta[2],
                        on_ground,
                    })
                    .encode()
                    .ok(),
                    (false, true) => (ent_cb::MoveEntityRot {
                        entity_id,
                        yaw,
                        pitch,
                        on_ground,
                    })
                    .encode()
                    .ok(),
                    (false, false) => None,
                };
                payloads.extend(packet);
            }
            if yaw != peer.last_yaw
                && let Ok(payload) = (ent_cb::RotateHead {
                    entity_id,
                    head_yaw: yaw,
                })
                .encode()
            {
                payloads.push(payload);
            }
            peer.last_pos = position;
            peer.last_yaw = yaw;
            peer.last_pitch = pitch;
            if !payloads.is_empty() {
                moves.push((*id, payloads));
            }
        }
        for (mover, payloads) in moves {
            self.broadcast_except(mover, &payloads);
        }
    }

    fn spawn_drops(&mut self, drops: Vec<ItemDrop>) {
        let payloads = self.items.spawn_all(drops, &self.config.items);
        if !payloads.is_empty() {
            self.broadcast(&payloads);
        }
    }

    fn tick_falling(&mut self) {
        let drops = self.fall(MAX_FALLING);
        self.spawn_drops(drops);
    }

    /// Lets blocks fall for a tick, `most` of them at once, and hands back what became items.
    fn fall(&mut self, most: usize) -> Vec<ItemDrop> {
        let mut around = Around {
            world: &mut self.world,
            blocks: &self.config.blocks,
            items: &self.config.items,
            physics: &self.physics,
            kind: self.config.entity_ids().falling_block,
        };
        let fallen = self.falling.tick(&mut around, most);
        self.broadcast(&fallen.payloads);
        fallen.drops
    }

    /// Lets everything come down that would fall if the world stayed open.
    fn settle(&mut self) {
        let mut drops = Vec::new();
        for _ in 0..MAX_FALL_TICKS {
            let rested = self.falling.at_rest();
            drops.extend(self.fall(MAX_FALLING));
            // What landed last can have taken the hold of something else.
            if rested && self.falling.at_rest() {
                break;
            }
        }
        self.spawn_drops(drops);
    }

    fn tick_items(&mut self) {
        let reach = f64::from(self.config.simulation().max(2) + 1) * 16.0;
        let centres: Vec<[f64; 3]> = self
            .peers
            .values()
            .filter(|peer| peer.session.phase() == Phase::Play)
            .map(|peer| peer.session.position())
            .collect();
        let active = |position: [f64; 3]| {
            centres.iter().any(|centre| {
                (centre[0] - position[0]).abs() <= reach && (centre[2] - position[2]).abs() <= reach
            })
        };
        let payloads = self.items.tick(
            &mut self.world,
            &self.config.blocks,
            &self.config.items,
            &active,
        );
        if !payloads.is_empty() {
            self.broadcast(&payloads);
        }
        self.pick_up_items();
    }

    /// Players next to an item with no pickup delay take as much of it as
    /// fits; the rest stays on the ground.
    fn pick_up_items(&mut self) {
        let mut sends: Vec<(u64, Vec<Vec<u8>>)> = Vec::new();
        let mut broadcasts: Vec<Vec<u8>> = Vec::new();
        for (id, peer) in &mut self.peers {
            if !peer.session.can_collect() {
                continue;
            }
            let mut own = Vec::new();
            for item_id in self.items.reachable(peer.session.position()) {
                let Some(stack) = self.items.get(item_id).map(|item| item.stack.clone()) else {
                    continue;
                };
                let mut out = Output::default();
                let Ok(taken) = peer.session.collect(&stack, &mut out) else {
                    continue;
                };
                if taken <= 0 {
                    continue;
                }
                own.extend(out.own);
                broadcasts.extend(
                    (TakeItemEntity {
                        item_entity_id: item_id,
                        collector_id: peer.session.entity_id(),
                        amount: taken,
                    })
                    .encode()
                    .ok(),
                );
                broadcasts.extend(self.items.take(item_id, taken));
            }
            if !own.is_empty() {
                sends.push((*id, own));
            }
        }
        for (id, payloads) in sends {
            if let Some(peer) = self.peers.get(&id) {
                for payload in payloads {
                    let _ = peer.tx.send(payload);
                }
            }
        }
        self.broadcast(&broadcasts);
    }

    fn drop_death_experience(&mut self) {
        let sessions = self.peers.values_mut().map(|peer| &mut peer.session);
        let left = sessions.filter_map(Session::take_death_experience);
        let left = left.collect();
        self.drop_experience(left);
    }

    fn drop_experience(&mut self, left: Vec<([f64; 3], i32)>) {
        for (position, points) in left {
            let payloads = self.mobs.drop_experience(position, points);
            self.broadcast(&payloads);
        }
    }

    /// What was smelted in a furnace that somebody else than a player breaks.
    fn drop_smelted(&mut self, pos: BlockPos) {
        let key = (pos.x, pos.y, pos.z);
        let chests = self.config.chests.lock();
        let smelted = chests
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take_experience(key);
        let at = [pos.x, pos.y, pos.z];
        let mix = |seed: u64, v: &i32| seed.rotate_left(21) ^ *v as u64;
        let mut rng = Rng::new(at.iter().fold(self.tick, mix));
        let points = whole_points(smelted, &mut rng);
        let middle = at.map(|v| f64::from(v) + 0.5);
        self.drop_experience(vec![(middle, points)]);
    }

    /// The mobs' tick: spawning, movement, fights. Applies what comes out of it.
    fn tick_mobs(&mut self) {
        self.drop_death_experience();
        let radius = self.config.simulation();
        let players: Vec<PlayerRef> = self
            .peers
            .iter()
            .filter(|(_, peer)| peer.session.phase() == Phase::Play)
            .map(|(id, peer)| PlayerRef {
                peer: *id,
                entity_id: peer.session.entity_id(),
                position: peer.session.position(),
                targetable: peer.session.vulnerable(),
                held: peer.session.held_ids(),
                radius,
            })
            .collect();
        let mut out = MobOutput::default();
        let mut ctx = MobWorld {
            world: &mut self.world,
            blocks: &self.config.blocks,
            items: &self.config.items,
            physics: &self.physics,
        };
        let storm = self.weather.thundering();
        self.mobs.set_sky(match (self.weather.raining(), storm) {
            (_, true) => super::commands::Sky::Thunder,
            (true, false) => super::commands::Sky::Rain,
            (false, false) => super::commands::Sky::Clear,
        });
        self.mobs
            .tick(&mut ctx, &players, self.time_of_day, &mut out);
        self.mobs
            .tick_lightning(&mut ctx, &players, storm, &mut out);
        self.apply_mob_output(out);
    }

    fn apply_mob_output(&mut self, out: MobOutput) {
        if !out.broadcast.is_empty() {
            self.broadcast(&out.broadcast);
        }
        self.spawn_drops(out.drops);
        for (cell, state) in out.blocks {
            let pos = BlockPos {
                x: cell[0],
                y: cell[1],
                z: cell[2],
            };
            self.drop_smelted(pos);
            let held = self.set_block(pos, state).into_iter();
            let drops = held.map(|stack| ItemDrop {
                stack,
                position: [
                    f64::from(cell[0]) + 0.5,
                    f64::from(cell[1]) + 0.25,
                    f64::from(cell[2]) + 0.5,
                ],
                velocity: [0.0, 0.2, 0.0],
                pickup_delay: super::items::BLOCK_PICKUP_DELAY,
            });
            self.spawn_drops(drops.collect());
        }
        let blast_hits: Vec<(i32, [f64; 3], f64)> = out
            .hits
            .iter()
            .filter(|hit| hit.damage_type == super::mobs::DAMAGE_EXPLOSION)
            .map(|hit| (hit.entity_id, hit.from, hit.knockback))
            .collect();
        for blast in &out.blasts {
            self.send_blast(blast, &blast_hits);
        }
        for hit in out.hits {
            let target = self
                .peers
                .iter()
                .find(|(_, peer)| peer.session.entity_id() == hit.entity_id)
                .map(|(id, _)| *id);
            let Some(target) = target else { continue };
            let Some(peer) = self.peers.get_mut(&target) else {
                continue;
            };
            let position = peer.session.position();
            let dx = position[0] - hit.from[0];
            let dz = position[2] - hit.from[2];
            let length = (dx * dx + dz * dz).sqrt().max(1.0e-4);
            // A blast pushes through the Explosion packet, not a motion packet.
            let knockback = (hit.knockback > 0.0
                && hit.damage_type != super::mobs::DAMAGE_EXPLOSION)
                .then(|| {
                    super::mobs::hit_knockback(
                        [dx / length, dz / length],
                        hit.knockback,
                        peer.session.on_ground(),
                    )
                });
            let attacker = hit.attacker.map(|(id, _)| id);
            let event = DamageEvent {
                entity_id: hit.entity_id,
                source_type_id: hit.damage_type,
                source_cause_id: attacker,
                source_direct_id: attacker,
                source_position: None,
            };
            let mut reply = Output::default();
            peer.session.set_killer(
                hit.attacker
                    .map(|(_, kind)| kind.name().trim_start_matches("minecraft:")),
            );
            let amount = if super::mobs::armour_applies(hit.damage_type) {
                let (points, toughness) = peer.session.armour();
                super::mobs::armour_reduction(hit.amount, points, toughness)
            } else {
                hit.amount
            };
            if peer
                .session
                .take_damage(amount, Some(event), knockback, &mut reply)
                .is_err()
            {
                continue;
            }
            if reply.woken && peer.session.wake(&mut self.world, &mut reply).is_err() {
                continue;
            }
            for payload in reply.own {
                let _ = peer.tx.send(payload);
            }
            self.broadcast(&reply.broadcast);
            self.spawn_drops(reply.drops);
        }
        for (target, points) in out.experience {
            let Some(peer) = self.peers.get_mut(&target) else {
                continue;
            };
            let mut reply = Output::default();
            if peer.session.add_experience(points, &mut reply).is_ok() {
                for payload in reply.own {
                    let _ = peer.tx.send(payload);
                }
                self.broadcast(&reply.broadcast);
            }
        }
    }

    /// Sends the Explosion packet to every player; one that was hit gets its knockback inside it
    /// (the real server: the direction from the blast to the eyes, scaled by the impact).
    fn send_blast(&mut self, blast: &super::mobs::Blast, hits: &[(i32, [f64; 3], f64)]) {
        use mako_protocol::v774::metadata::{Particle, ParticleData};
        use mako_protocol::v774::play::clientbound::{Explosion, ExplosionParticle};
        let particle = |id| Particle {
            id,
            data: ParticleData::None,
        };
        for peer in self.peers.values() {
            if peer.session.phase() != Phase::Play {
                continue;
            }
            let player_knockback = hits
                .iter()
                .find(|(entity, _, _)| *entity == peer.session.entity_id())
                .map(|(_, from, impact)| {
                    let position = peer.session.position();
                    let eye = [position[0], position[1] + 1.62, position[2]];
                    super::mobs::blast_knockback(eye, *from, *impact)
                });
            // The packet as recorded (traces/1.21.11-mobs-ai2/05_sounds_creeper): the explosion
            // particle, the generic explode sound and two block particle kinds.
            let packet = Explosion {
                center: blast.center,
                radius: blast.radius,
                block_count: blast.block_count,
                player_knockback,
                particle: particle(22),
                sound: mako_protocol::v774::hud::SoundHolder::Registry(
                    super::mob_sounds::GENERIC_EXPLODE,
                ),
                block_particles: vec![
                    ExplosionParticle {
                        particle: particle(57),
                        scaling: 0.5,
                        speed: 1.0,
                        weight: 1,
                    },
                    ExplosionParticle {
                        particle: particle(60),
                        scaling: 1.0,
                        speed: 1.0,
                        weight: 1,
                    },
                ],
            };
            if let Ok(payload) = packet.encode() {
                let _ = peer.tx.send(payload);
            }
        }
    }

    /// A player's attack on a mob. Returns true when the packet was about a mob.
    fn attack_mob(&mut self, id: u64, interact: &Interact) -> bool {
        if interact.kind != InteractKind::Attack || self.mobs.get(interact.target).is_none() {
            return false;
        }
        let tick = self.tick;
        let Some(peer) = self.peers.get_mut(&id) else {
            return true;
        };
        if peer.session.phase() != Phase::Play
            || peer.session.vitals().dead
            || peer.session.is_spectator()
        {
            return true;
        }
        let near = self
            .mobs
            .get(interact.target)
            .is_some_and(|mob| farm::within_reach(peer.session.position(), mob.position));
        if !near {
            return true;
        }
        let held = peer.session.held_item_name();
        let (base, speed) = weapon(held.as_deref());
        let attacker = Attacker {
            entity_id: peer.session.entity_id(),
            position: peer.session.position(),
            yaw: peer.session.yaw(),
            sprinting: peer.session.is_sprinting(),
            falling: peer.session.is_falling(),
            since_last_attack: tick.saturating_sub(peer.last_attack),
            looting: peer.session.held_enchantment(super::mobs::LOOTING),
        };
        peer.last_attack = tick;
        peer.session.attacked();
        let (_, out) =
            self.mobs
                .player_attack(interact.target, attacker, base, speed, &self.config.items);
        self.apply_mob_output(out);
        true
    }

    /// The player file for a guest that logs in. Nobody gets in as the player whose world it is;
    /// the real host is thrown out of its own world by a guest with its account (run 52754128808).
    /// Whoever is in with the same id already has to go, as in the real game.
    fn guest_file(&mut self, guest: &Guest) -> Result<u128, &'static str> {
        for peer in self.peers.values().filter(|peer| !peer.session.is_guest()) {
            if peer.session.name().eq_ignore_ascii_case(&guest.name) {
                return Err(NAME_TAKEN);
            }
            if peer.session.uuid() == guest.uuid {
                return Err(DUPLICATE_LOGIN);
            }
        }
        let is_twin = |other: &Guest| other.uuid == guest.uuid;
        let twins: Vec<u64> = self
            .peers
            .iter()
            .filter(|(_, peer)| peer.session.identity().is_some_and(is_twin))
            .map(|(id, _)| *id)
            .collect();
        for id in twins {
            if let Some(peer) = self.peers.get(&id)
                && let Some(payload) = goodbye(peer.session.phase(), DUPLICATE_LOGIN)
            {
                let _ = peer.tx.send(payload);
            }
            self.leave(id);
        }
        let owner = self.save.as_ref().and_then(SaveTarget::owner);
        let file = guest.file(owner);
        if let Some(save) = &self.save
            && let Some(old) = guest.unchecked_file()
            && save.has_player(old)
            && owner != Some(old)
        {
            log::info!(
                "items saved for a guest named {} before guests were checked stay in players/{old:032x}.json",
                guest.name
            );
        }
        Ok(file)
    }

    /// Reads what a guest sent, as far as its share of the tick goes.
    fn read_guest(&mut self, id: u64) {
        loop {
            let begun = Instant::now();
            let queue = self.peers.get_mut(&id).and_then(|peer| peer.queue.as_mut());
            let Some(payload) = queue.and_then(Queue::take_next) else {
                return;
            };
            self.packet(id, &payload);
            if let Some(queue) = self.peers.get_mut(&id).and_then(|peer| peer.queue.as_mut()) {
                queue.spend(begun.elapsed());
            }
        }
    }

    /// Gives a guest a new share of time and reads on with it.
    fn next_turn(&mut self, id: u64) {
        if let Some(queue) = self.peers.get_mut(&id).and_then(|peer| peer.queue.as_mut()) {
            queue.next_tick();
            self.read_guest(id);
        }
    }

    /// The guests' part of a tick: who reads nothing goes, the others are read on.
    fn tick_guests(&mut self) {
        let guests: Vec<(u64, bool)> = self
            .peers
            .iter()
            .filter(|(_, peer)| peer.queue.is_some())
            .map(|(id, peer)| (*id, peer.tx.overrun()))
            .collect();
        for (id, overrun) in guests {
            if overrun {
                self.leave(id);
            } else {
                self.next_turn(id);
            }
        }
    }

    fn packet(&mut self, id: u64, payload: &[u8]) {
        if packet_id(payload).is_ok_and(|packet| packet == Interact::ID)
            && self
                .peers
                .get(&id)
                .is_some_and(|peer| peer.session.phase() == Phase::Play)
            && let Ok(interact) = Interact::decode(payload)
            && (self.attack_mob(id, &interact) || self.use_on_mob(id, &interact))
        {
            return;
        }
        let online = self
            .peers
            .values()
            .filter(|p| p.session.phase() == Phase::Play)
            .count();
        let Some(peer) = self.peers.get_mut(&id) else {
            return;
        };
        peer.session.set_online(online);
        if peer.session.one_player()
            && peer.session.phase() == Phase::Configuration
            && let Some(target) = &mut self.save
        {
            let player = target.choose_player(peer.session.uuid());
            peer.session.set_file(player);
        }
        let entering = peer.session.phase() != Phase::Play;
        let mut out = Output::default();
        match peer
            .session
            .handle(payload, &mut self.world, self.save.as_ref(), &mut out)
        {
            Ok(()) => {
                let entered = entering
                    && self
                        .peers
                        .get(&id)
                        .is_some_and(|p| p.session.phase() == Phase::Play);
                if let Some((button, ticks)) = out.pressed.take() {
                    let due = self.tick + ticks;
                    let key = (button.x, button.y, button.z);
                    self.pressed.entry(key).or_insert(due);
                }
                if let Some(broken) = out.broken.take() {
                    self.close_windows(broken);
                }
                if let Some(clicked) = out.bed.take() {
                    self.use_bed(id, clicked, &mut out);
                }
                if let Some(difficulty) = out.difficulty.take()
                    && !self.config.hardcore
                {
                    self.set_difficulty(difficulty);
                }
                let mut typed_something = false;
                if let Some(line) = out.line.take() {
                    self.say(id, &line);
                    typed_something = true;
                }
                if let Some(typed) = out.command.take() {
                    typed_something = true;
                    if self.turned_away(id, &typed) {
                        return;
                    }
                    if self.run_command(id, &typed, &mut out).is_err() {
                        self.leave(id);
                        return;
                    }
                }
                if entered {
                    for event in self.weather.joining() {
                        if let Ok(payload) = event.encode() {
                            out.own.push(payload);
                        }
                    }
                }
                self.broadcast(&out.broadcast);
                self.broadcast_except(id, &out.others);
                self.spawn_drops(std::mem::take(&mut out.drops));
                self.drop_experience(std::mem::take(&mut out.orbs));
                if let Some(peer) = self.peers.get(&id) {
                    for payload in out.own {
                        if peer.tx.send(payload).is_err() {
                            self.leave(id);
                            return;
                        }
                    }
                }
                if entered {
                    self.announce_join(id);
                }
                if typed_something {
                    self.hurry(id);
                }
            }
            Err(_) => self.leave(id),
        }
    }

    /// Puts a block into the world. What the one before held is handed back when another kind of
    /// block takes its place; a chest that only turns keeps it (`1.21.11-setblock-contents`).
    fn set_block(&mut self, pos: BlockPos, state: u32) -> Vec<Slot> {
        let before = self.world.block(pos.x, pos.y, pos.z);
        if self.world.set_block(pos.x, pos.y, pos.z, state)
            && let Ok(payload) = (BlockUpdate {
                location: pos,
                block_state: state as i32,
            })
            .encode()
        {
            self.broadcast(&[payload]);
        }
        self.block_changed(pos, before, state)
    }

    /// What follows from a new block at `pos` for what was there.
    fn block_changed(&mut self, pos: BlockPos, before: Option<u32>, state: u32) -> Vec<Slot> {
        // Half a chest without the other is a whole one again, whoever took the other away.
        for (at, single) in doubled::left_alone(&self.config.blocks, &mut self.world, pos) {
            self.set_block(at, single);
        }
        let kind =
            |state: Option<u32>| state.and_then(|state| self.config.blocks.short_name(state));
        if kind(before) == kind(Some(state)) {
            return Vec::new();
        }
        self.empty(pos)
    }

    fn release_buttons(&mut self, all: bool) {
        let tick = self.tick;
        let due: Vec<(i32, i32, i32)> = self
            .pressed
            .iter()
            .filter(|&(_, &at)| all || at <= tick)
            .map(|(&key, _)| key)
            .collect();
        for key in due {
            self.pressed.remove(&key);
            let (x, y, z) = key;
            let blocks = self.config.blocks.clone();
            let Some(state) = self.world.block(x, y, z) else {
                continue;
            };
            let Some(name) = blocks.short_name(state) else {
                continue;
            };
            if !name.ends_with("_button") || blocks.property(state, "powered") != Some("true") {
                continue;
            }
            let Some(off) = blocks.with_property(state, "powered", "false") else {
                continue;
            };
            drop(self.set_block(BlockPos { x, y, z }, off));
            let event = use_event(name, "button", false).replace("click_on", "click_off");
            let sound = named_sound_payload(
                &event,
                SOUND_CATEGORY_BLOCKS,
                [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5],
                1.0,
                1.0,
                tick as i64,
            );
            self.broadcast(&sound.into_iter().collect::<Vec<_>>());
        }
    }

    /// Closes the windows of a block that goes away and hands back what it held.
    fn empty(&mut self, pos: BlockPos) -> Vec<Slot> {
        self.close_windows(pos);
        self.config
            .chests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take((pos.x, pos.y, pos.z))
    }

    /// Closes the window of everyone who looks into the block. A stack on the cursor goes into the
    /// inventory, or to the ground when that is full (`1.21.11-chest-gone`).
    fn close_windows(&mut self, pos: BlockPos) {
        let (mut broadcast, mut drops) = (Vec::new(), Vec::new());
        for peer in self.peers.values_mut() {
            let mut out = Output::default();
            if let Err(error) = peer.session.chest_gone((pos.x, pos.y, pos.z), &mut out) {
                log::warn!("cannot close the window of a chest: {error}");
            }
            for payload in out.own {
                let _ = peer.tx.send(payload);
            }
            broadcast.extend(out.broadcast);
            drops.extend(out.drops);
        }
        if !broadcast.is_empty() {
            self.broadcast(&broadcast);
        }
        self.spawn_drops(drops);
    }

    /// Saves everything. What fails is tried again by the next save.
    fn save_all(&mut self) {
        self.drop_death_experience();
        // The files know no falling blocks, so these come down before. The ones that still wait to
        // fall are part of the world.
        let mut drops = Vec::new();
        while self.falling.in_the_air() {
            drops.extend(self.fall(0));
        }
        self.spawn_drops(drops);
        self.save_error = self.save_world().err();
        if let Some(error) = &self.save_error {
            log::error!("the 1.21.11 world is not fully saved: {error}");
        }
    }

    fn save_player(&self, session: &Session) -> Result<(), SaveError> {
        let Some(target) = &self.save else {
            return Ok(());
        };
        if session.phase() != Phase::Play {
            return Ok(());
        }
        let data = player_data(target, session);
        write_player(target.dir(), session.file(), &data)
    }

    fn save_world(&mut self) -> Result<(), SaveError> {
        let Some(target) = &mut self.save else {
            return Ok(());
        };
        let mut dirty = false;
        for (cx, cz) in self.world.take_unsaved() {
            let Some(diff) = self.world.chunk_diff(cx, cz) else {
                continue;
            };
            if diff.is_empty() {
                dirty |= target.chunks.remove(cx, cz);
            } else {
                dirty |= target
                    .chunks
                    .insert(cx, cz, SavedChunkV774 { sections: diff });
            }
        }
        // Every part is written even when an earlier one fails, so one bad
        // file does not cost the players or the world metadata.
        let mut first_error = None;
        if let Err(error) = target.save_chunks(dirty) {
            first_error.get_or_insert(error);
        }
        if let Err(error) = target.write_item_entities(&self.items.to_saved(&self.config.items)) {
            first_error.get_or_insert(error);
        }
        if let Err(error) = target.write_mobs(&self.mobs.to_saved(&self.config.items)) {
            first_error.get_or_insert(error);
        }
        let containers = self
            .config
            .chests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .to_saved(&self.config.items);
        if let Err(error) = target.write_containers(&containers) {
            first_error.get_or_insert(error);
        }
        if let Err(error) = self.world.save_block_data(target.dir()) {
            first_error.get_or_insert(error);
        }
        let maps = self
            .config
            .maps
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Err(error) = maps.save(target.dir()) {
            log::error!("cannot save the map ids: {error}");
        }
        target.meta.over |= self.config.hardcore && self.peers.values().any(Peer::lost);
        target.meta.time_of_day = self.time_of_day;
        target.meta.weather = self.weather.saved;
        target.meta.difficulty = self.mobs.difficulty().index();
        if let Err(error) = target.write_meta_now(now_ms()) {
            first_error.get_or_insert(error);
        }
        for peer in self.peers.values() {
            if peer.session.phase() == Phase::Play {
                let data = player_data(target, &peer.session);
                if let Err(error) = write_player(target.dir(), peer.session.file(), &data) {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    fn leave(&mut self, id: u64) {
        let Some(mut peer) = self.peers.remove(&id) else {
            return;
        };
        if self.config.hardcore
            && peer.lost()
            && let Some(target) = &mut self.save
        {
            target.meta.over = true;
        }
        let mut out = Output::default();
        if peer.session.wake(&mut self.world, &mut out).is_ok() {
            self.broadcast(&out.broadcast);
        }
        peer.session.put_away(&mut out);
        self.spawn_drops(out.drops);
        self.drop_experience(peer.session.take_death_experience().into_iter().collect());
        if peer.announced {
            let mut payloads = Vec::new();
            if let Ok(payload) = (ent_cb::RemoveEntities {
                entity_ids: vec![peer.session.entity_id()],
            })
            .encode()
            {
                payloads.push(payload);
            }
            if let Ok(payload) = (ent_cb::PlayerInfoRemove {
                players: vec![peer.session.uuid()],
            })
            .encode()
            {
                payloads.push(payload);
            }
            payloads.extend(players::line("multiplayer.player.left", &peer.session));
            self.broadcast(&payloads);
        }
        if self.save.is_some() && peer.session.phase() == Phase::Play {
            if let Err(error) = self.save_player(&peer.session) {
                log::error!("a player who left is not saved: {error}");
                self.lost_player.get_or_insert(error);
            }
            self.save_all();
        }
    }

    /// Whether the pause menu holds the world: only while nobody but its owner plays in it.
    fn is_paused(&self) -> bool {
        let playing = |peer: &&Peer| peer.session.phase() == Phase::Play;
        let mut playing = self.peers.values().filter(playing).peekable();
        self.config.pause.is_wanted()
            && playing.peek().is_some()
            && playing.all(|peer| !peer.session.is_guest())
    }

    /// Takes the place of a tick while the world stands still: nothing in it goes on, but the
    /// connections live, chunks still come and somebody can join. False when the world goes on.
    fn rest(&mut self) -> bool {
        let paused = self.is_paused();
        let before = self.config.pause.set_standing(paused);
        if !paused {
            return false;
        }
        if !before && self.save.is_some() {
            self.save_all();
        }
        self.tick_guests();
        self.tell_pings();
        for peer in self.peers.values_mut() {
            let mut out = Output::default();
            if !peer.session.is_guest()
                && peer
                    .session
                    .follow_distances(&mut self.world, &mut out)
                    .is_ok()
            {
                for payload in out.own {
                    let _ = peer.tx.send(payload);
                }
            }
        }
        true
    }

    fn tick(&mut self) {
        self.tick += 1;
        for peer in self.peers.values_mut() {
            peer.haste = peer.haste.saturating_sub(1);
        }
        self.tick_guests();
        self.update_lids(true);
        self.release_buttons(false);
        self.tick_stoves();
        self.world_age += 1;
        self.time_of_day += 1;
        let events: Vec<Vec<u8>> = self
            .weather
            .tick()
            .iter()
            .filter_map(|event| event.encode().ok())
            .collect();
        self.broadcast(&events);
        for peer in self.peers.values_mut() {
            peer.session.set_time(self.world_age, self.time_of_day);
        }
        // Vanilla sends the time to every player once a second.
        if self.tick.is_multiple_of(TIME_SYNC_TICKS)
            && let Ok(payload) = (play_cb::UpdateTime {
                world_age: self.world_age,
                time_of_day: self.time_of_day,
                tick_day_time: true,
            })
            .encode()
        {
            let playing: Vec<u64> = self
                .peers
                .iter()
                .filter(|(_, peer)| peer.session.phase() == Phase::Play)
                .map(|(id, _)| *id)
                .collect();
            for id in playing {
                if let Some(peer) = self.peers.get(&id) {
                    let _ = peer.tx.send(payload.clone());
                }
            }
        }
        self.tick_entities();
        self.tell_bodies();
        self.tick_falling();
        self.tick_items();
        self.tick_mobs();
        self.tell_pings();
        let mut sends: Vec<(u64, Vec<Vec<u8>>)> = Vec::new();
        let mut broadcasts = Vec::new();
        let mut others: Vec<(u64, Vec<Vec<u8>>)> = Vec::new();
        let mut drops = Vec::new();
        let raining = self.weather.raining();
        let slept = self.sleep_tick();
        for (id, peer) in &mut self.peers {
            let mut out = Output::default();
            let done = slept && peer.session.is_sleeping();
            let day =
                SleepConditions::day_again(self.time_of_day, self.weather.dark_enough_to_sleep());
            if (done
                || (day && peer.session.is_sleeping())
                || peer.session.bed_broken(&mut self.world))
                && peer.session.wake(&mut self.world, &mut out).is_err()
            {
                continue;
            }
            if peer.session.tick(&mut out).is_err()
                || peer
                    .session
                    .tick_freezing(&mut self.world, &mut out)
                    .is_err()
                || peer
                    .session
                    .environment_tick(&mut self.world, raining, &mut out)
                    .is_err()
                || (!peer.session.is_guest()
                    && peer
                        .session
                        .follow_distances(&mut self.world, &mut out)
                        .is_err())
            {
                continue;
            }
            if !out.own.is_empty() {
                sends.push((*id, out.own));
            }
            broadcasts.extend(out.broadcast);
            if !out.others.is_empty() {
                others.push((*id, out.others));
            }
            drops.extend(out.drops);
        }
        for (id, payloads) in sends {
            if let Some(peer) = self.peers.get(&id) {
                for payload in payloads {
                    let _ = peer.tx.send(payload);
                }
            }
        }
        self.stream_to_guests();
        self.broadcast(&broadcasts);
        for (id, payloads) in others {
            self.broadcast_except(id, &payloads);
        }
        self.spawn_drops(drops);
        if slept {
            self.time_of_day = SleepConditions {
                time_of_day: self.time_of_day,
                raining,
                thundering: false,
                monsters_near: false,
            }
            .morning();
            self.weather.clear();
            if let Ok(payload) = (play_cb::UpdateTime {
                world_age: self.world_age,
                time_of_day: self.time_of_day,
                tick_day_time: true,
            })
            .encode()
            {
                self.broadcast(&[payload]);
            }
        }
        if self.tick.is_multiple_of(EVICT_TICKS) {
            self.evict_chunks();
        }
        if self.tick.is_multiple_of(AUTOSAVE_TICKS) && self.save.is_some() {
            self.save_all();
        }
    }

    /// Sends guests some of the chunks they miss. With every tick another guest is first, so each
    /// gets some when the time is not enough for all.
    fn stream_to_guests(&mut self) {
        let mut guests: Vec<u64> = self
            .peers
            .iter()
            .filter(|(_, peer)| peer.session.is_guest() && !peer.tx.is_behind())
            .map(|(id, _)| *id)
            .collect();
        let first = self.tick as usize % guests.len().max(1);
        guests.rotate_left(first);
        let begun = Instant::now();
        for id in guests {
            if begun.elapsed() >= GUEST_CHUNKS_TIME {
                return;
            }
            let mut out = Output::default();
            if let Some(peer) = self.peers.get_mut(&id)
                && peer
                    .session
                    .follow_distances(&mut self.world, &mut out)
                    .is_ok()
            {
                for payload in out.own {
                    let _ = peer.tx.send(payload);
                }
            }
        }
    }

    /// Whether the night ends: everybody who plays has slept long enough.
    fn sleep_tick(&mut self) -> bool {
        let (mut anybody, mut everybody) = (false, true);
        for peer in self.peers.values_mut() {
            if peer.session.phase() != Phase::Play || peer.session.is_spectator() {
                continue;
            }
            let rested = peer.session.sleep_tick();
            anybody |= rested;
            everybody &= rested;
        }
        anybody && everybody
    }

    fn evict_chunks(&mut self) {
        let centres: Vec<(i32, i32)> = self
            .peers
            .values()
            .filter(|peer| peer.session.phase() == Phase::Play)
            .map(|peer| {
                let [x, _, z] = peer.session.position();
                ((x.floor() as i32) >> 4, (z.floor() as i32) >> 4)
            })
            .collect();
        let keep = self.config.view_distance.clamp(2, 32) + EVICT_MARGIN;
        self.world.evict_far(&centres, keep);
    }

    fn handle(&mut self, message: Inbound) -> bool {
        match message {
            Inbound::Open(id, tx, guests) => {
                let (mut session, queue) = match guests {
                    Some((guests, queue, guest)) => {
                        let file = match guest.as_ref().map(|guest| self.guest_file(guest)) {
                            Some(Err(reason)) => {
                                if let Some(payload) = goodbye(Phase::Login, reason) {
                                    let _ = tx.send(payload);
                                }
                                return true;
                            }
                            Some(Ok(file)) => Some(file),
                            None => None,
                        };
                        let mut session = Session::guest(self.config.clone(), guests, guest);
                        if let Some(file) = file {
                            session.set_file(file);
                        }
                        (session, Some(queue))
                    }
                    None => (Session::new(self.config.clone()), None),
                };
                session.set_entity_id(id as i32);
                session.set_difficulty(self.mobs.difficulty().index());
                session.set_time(self.world_age, self.time_of_day);
                self.peers.insert(
                    id,
                    Peer {
                        session,
                        tx,
                        queue,
                        announced: false,
                        told_equipment: Default::default(),
                        lain: 0,
                        last_pos: [0.0; 3],
                        last_yaw: 0,
                        last_pitch: 0,
                        last_attack: 0,
                        lines_told: 0,
                        haste: 0,
                    },
                );
            }
            Inbound::OwnerSkin(skin) => self.dress_owner(skin),
            Inbound::Packet(id, payload) => {
                match self.peers.get_mut(&id).map(|peer| &mut peer.queue) {
                    Some(Some(queue)) => {
                        queue.push(payload);
                        self.read_guest(id);
                    }
                    Some(None) => self.packet(id, &payload),
                    None => {}
                }
                self.update_lids(false);
            }
            Inbound::Close(id) => {
                self.next_turn(id);
                self.leave(id);
                self.update_lids(false);
            }
            Inbound::SetBlock(pos, state) => drop(self.set_block(pos, state)),
            Inbound::GetBlock(x, y, z, reply) => {
                let _ = reply.send(self.world.block(x, y, z));
            }
            Inbound::Shutdown => {
                self.shut_lids();
                self.release_buttons(true);
                // Nobody may stay in bed: the saved bed would count as taken for ever. And only the
                // inventory is saved, not what is in an open window.
                let mut out = Output::default();
                for peer in self.peers.values_mut() {
                    let _ = peer.session.wake(&mut self.world, &mut out);
                    peer.session.put_away(&mut out);
                }
                self.spawn_drops(out.drops);
                if self.save.is_some() {
                    self.settle();
                    self.save_all();
                }
                return false;
            }
        }
        true
    }
}

/// Reads messages for a while. False when the world closes.
fn read_inbox(state: &mut State, rx: &Receiver<Inbound>, time: Duration) -> bool {
    let begun = Instant::now();
    while begun.elapsed() < time {
        match rx.try_recv() {
            Ok(message) => {
                if !state.handle(message) {
                    return false;
                }
            }
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => return false,
        }
    }
    true
}

fn thread_main(
    rx: Receiver<Inbound>,
    mut config: ServerConfig,
    world: ServerWorld,
    save: Option<SaveTarget>,
) -> Option<SaveError> {
    let items = save.as_ref().map_or_else(ItemEntities::new, |target| {
        ItemEntities::restore(&target.item_entities, &config.items)
    });
    if let Some(target) = &save {
        config.chests = Arc::new(Mutex::new(ChestStore::restore(
            &target.containers,
            &config.items,
        )));
        config.maps = Arc::new(Mutex::new(MapStore::load(target.dir())));
    }
    let physics = mako_physics_v774::BlockPhysicsTable::new(&config.blocks);
    let mut state = State {
        config,
        world,
        peers: BTreeMap::new(),
        items,
        mobs: Mobs::new(0x6d6f_6273),
        physics,
        save,
        save_error: None,
        lost_player: None,
        tick: 0,
        beats: 0,
        world_age: 0,
        time_of_day: 0,
        weather: Weather::new(Default::default(), 0),
        lids: lids::Lids::new(),
        pressed: BTreeMap::new(),
        falling: FallingBlocks::default(),
    };
    state.mobs.set_spawn_lists(state.config.spawns.clone());
    state.mobs.set_entity_ids(state.config.entity_ids());
    state.items.set_entity_ids(state.config.entity_ids());
    if let Some(target) = &state.save {
        state.mobs.restore(&target.mobs, &state.config.items);
        // Whoever joins gets to know only the mobs that are not put aside.
        state.mobs.park_far(&[], &mut MobOutput::default());
        state.mobs.set_difficulty(
            super::mobs::Difficulty::from_index(i32::from(target.meta.difficulty))
                .unwrap_or_default(),
        );
    }
    let (weather, seed) = state.save.as_ref().map_or((Default::default(), 0), |save| {
        (save.meta.weather, save.meta.seed as u64)
    });
    state.weather = Weather::new(weather, seed);
    state.time_of_day = state
        .save
        .as_ref()
        .map_or(START_TIME_OF_DAY, |save| save.meta.time_of_day);
    let mut next = Instant::now() + TICK;
    loop {
        let now = Instant::now();
        if now >= next {
            if !state.rest() {
                state.tick();
                note_tick(now.elapsed());
            }
            next = if now.saturating_duration_since(next) > Duration::from_millis(250) {
                now + TICK
            } else {
                next + TICK
            };
            // While every tick is late, this is the only time when anybody is listened to.
            if !read_inbox(&mut state, &rx, INBOX_TIME) {
                return state.lost_player.or(state.save_error);
            }
            continue;
        }
        match rx.recv_timeout(next.saturating_duration_since(now)) {
            Ok(message) => {
                if !state.handle(message) {
                    return state.lost_player.or(state.save_error);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return state.lost_player.or(state.save_error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::save::SavesV774;
    use super::super::session::bed_tests::sleeper;
    use super::*;
    use crate::save::GameMode;

    pub(super) fn state_with(config: ServerConfig, world: ServerWorld) -> State {
        State {
            items: ItemEntities::new(),
            mobs: Mobs::new(1),
            physics: mako_physics_v774::BlockPhysicsTable::new(&config.blocks),
            config,
            world,
            peers: BTreeMap::new(),
            save: None,
            save_error: None,
            lost_player: None,
            tick: 0,
            beats: 0,
            world_age: 0,
            time_of_day: 13_000,
            weather: Weather::new(Default::default(), 0),
            lids: lids::Lids::new(),
            pressed: BTreeMap::new(),
            falling: FallingBlocks::default(),
        }
    }

    #[test]
    fn a_pressed_button_comes_back_out() {
        const BLOCKS: &[u8] = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone_button": {"states": [
                {"id": 5, "default": true, "properties": {"powered": "false"}},
                {"id": 6, "properties": {"powered": "true"}}]}
        }"#;
        let config = ServerConfig {
            blocks: std::sync::Arc::new(
                mako_world_v774::BlockRegistry::from_blocks_report(BLOCKS).unwrap(),
            ),
            ..Default::default()
        };
        let (_, world, _, at) = sleeper();
        let mut state = state_with(config, world);
        state.world.set_block(at.x, at.y, at.z, 6);
        state.pressed.insert((at.x, at.y, at.z), 20);
        state.tick = 19;
        state.release_buttons(false);
        assert_eq!(state.world.block(at.x, at.y, at.z), Some(6));
        state.tick = 20;
        state.release_buttons(false);
        assert_eq!(state.world.block(at.x, at.y, at.z), Some(5));
        assert!(state.pressed.is_empty());
    }

    /// The next chest at the place of a blown up one must not have the same items again.
    #[test]
    fn a_blast_throws_out_what_a_block_held() {
        let (config, world, _, at) = sleeper();
        let mut state = state_with(config, world);
        let key = (at.x, at.y, at.z);
        let mut rows = vec![Slot::empty(); 27];
        rows[4].count = 5;
        rows[4].item_id = 1;
        state.config.chests.lock().unwrap().set(key, &rows);
        state.apply_mob_output(MobOutput {
            blocks: vec![([at.x, at.y, at.z], 0)],
            ..MobOutput::default()
        });
        assert!(state.config.chests.lock().unwrap().is_empty());
        assert_eq!(state.items.len(), 1);
    }

    #[test]
    fn a_blast_throws_out_the_experience_of_a_furnace() {
        use super::super::save::{SavedContainerV774, SavedStoveV774};
        let (config, world, _, at) = sleeper();
        let mut state = state_with(config, world);
        let furnace = SavedStoveV774 {
            lit_left: 0,
            lit_total: 0,
            cook: 0,
            cook_total: 0,
            experience_hundredths: 1000,
        };
        let container = SavedContainerV774 {
            position: [at.x, at.y, at.z],
            items: Vec::new(),
            furnace: Some(furnace),
        };
        *state.config.chests.lock().unwrap() =
            ChestStore::restore(&[container], &state.config.items);
        state.apply_mob_output(MobOutput {
            blocks: vec![([at.x, at.y, at.z], 0)],
            ..MobOutput::default()
        });
        assert_eq!(state.mobs.orb_count(), 2, "7 and 3 points");
    }

    #[test]
    fn a_blast_beside_half_a_chest_leaves_a_single_one() {
        let (mut config, world, _, at) = sleeper();
        let half = |id: u32, half: &str| {
            serde_json::json!({"id": id, "default": id == 10,
                "properties": {"facing": "north", "type": half}})
        };
        let chest = [half(10, "single"), half(11, "right"), half(12, "left")];
        let report = serde_json::json!({
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:chest": {"states": chest},
        });
        let report = serde_json::to_vec(&report).unwrap();
        let blocks = mako_world_v774::BlockRegistry::from_blocks_report(&report).unwrap();
        config.blocks = Arc::new(blocks);
        let mut state = state_with(config, world);
        let left = at.x - 1;
        for (gone, x, other) in [(11, left, 12), (12, at.x, 11)] {
            assert!(state.world.set_block(at.x, at.y, at.z, 11));
            assert!(state.world.set_block(left, at.y, at.z, 12));
            let blown = if gone == 11 { at.x } else { left };
            assert_eq!(state.world.block(x, at.y, at.z), Some(other));
            state.apply_mob_output(MobOutput {
                blocks: vec![([blown, at.y, at.z], 0)],
                ..MobOutput::default()
            });
            assert_eq!(state.world.block(x, at.y, at.z), Some(10));
        }
    }

    /// It is gone from the world before the player it hits dies.
    #[test]
    fn a_creeper_that_blew_up_is_named_in_the_death_message() {
        use super::hostile_tests::{OWNER, Server, config};
        use mako_protocol::v774::hud::clientbound::PlayerCombatKill;
        use mako_protocol::v774::play::serverbound::ChatCommand;
        let mut server = Server::owned_by("Owner", 7, config());
        let summon = ChatCommand {
            command: "summon creeper ~ ~ ~1".into(),
        };
        server.send(OWNER, &summon);
        let died = (0..400).find_map(|_| {
            server.state.tick();
            let mut told = server.owner.try_iter();
            told.find_map(|payload| PlayerCombatKill::decode(&payload).ok())
        });
        let message = format!("{:?}", died.unwrap().message);
        assert!(
            message.contains("death.attack.explosion.player"),
            "{message}"
        );
        assert!(message.contains("entity.minecraft.creeper"), "{message}");
    }

    /// A saved bed that stayed taken would turn everyone away for ever.
    #[test]
    fn a_sleeper_who_leaves_or_closes_the_world_frees_the_bed() {
        for message in [Inbound::Close(1), Inbound::Shutdown] {
            let (config, world, session, bed) = sleeper();
            let empty = config.blocks.default_state("minecraft:red_bed");
            let mut state = state_with(config, world);
            let taken = state.world.block(bed.x, bed.y, bed.z);
            let (tx, _rx) = crossbeam_channel::unbounded();
            let peer = Peer {
                session,
                tx: Outlet::new(tx, None),
                queue: None,
                announced: false,
                told_equipment: Default::default(),
                lain: 0,
                last_pos: [0.0; 3],
                last_yaw: 0,
                last_pitch: 0,
                last_attack: 0,
                lines_told: 0,
                haste: 0,
            };
            state.peers.insert(1, peer);
            state.handle(message);
            assert_ne!(taken, empty);
            assert_eq!(state.world.block(bed.x, bed.y, bed.z), empty);
        }
    }

    /// The disk can be full for a moment. What was built before that needs no other change to get
    /// into the file.
    #[test]
    fn the_next_save_writes_the_chunks_that_a_failed_one_left() {
        let temp = tempfile::tempdir().unwrap();
        let saves = SavesV774::new(Some(temp.path().join("saves")));
        let (folder, _) = saves
            .create("Test", 0, GameMode::Survival, WorldTypeV774::Flat, 0)
            .unwrap();
        let (config, world, _, bed) = sleeper();
        let open = || {
            let (blocks, items) = (config.blocks.clone(), config.items.clone());
            saves.open_locked(&folder, blocks, items)
        };
        let mut state = state_with(config.clone(), world);
        state.save = Some(open().unwrap());
        let file = saves.dir(&folder).unwrap().join("chunks.bin");
        std::fs::create_dir(&file).unwrap();
        state.save_all();
        assert!(state.save_error.is_some());
        std::fs::remove_dir(&file).unwrap();
        state.save_all();
        assert!(state.save_error.is_none(), "{:?}", state.save_error);
        drop(state);
        let chunks = open().unwrap().chunks;
        assert!(chunks.get(bed.x >> 4, bed.z >> 4).is_some());
    }

    /// The files know no block that is in the air, and here more fall than can at once.
    #[test]
    fn no_save_loses_sand_that_falls() {
        const SAND: u32 = 118;
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
            "minecraft:dirt": {"states": [{"id": 10, "default": true}]},
            "minecraft:bedrock": {"states": [{"id": 85, "default": true}]},
            "minecraft:sand": {"states": [{"id": 118, "default": true}]}
        }"#;
        let blocks = mako_world_v774::BlockRegistry::from_blocks_report(report).unwrap();
        let config = ServerConfig {
            blocks: Arc::new(blocks),
            ..Default::default()
        };
        let temp = tempfile::tempdir().unwrap();
        let saves = SavesV774::new(Some(temp.path().join("saves")));
        let (folder, _) = saves
            .create("Test", 0, GameMode::Creative, WorldTypeV774::Flat, 0)
            .unwrap();
        let (blocks, items) = (config.blocks.clone(), config.items.clone());
        let world = ServerWorld::flat(config.dimension, FlatBlocks::from_registry(&blocks));
        let mut state = state_with(config, world);
        state.save = Some(saves.open_locked(&folder, blocks, items).unwrap());
        for i in 0..32 * 32 * 8 {
            let at = [i % 32 - 16, 200 + i / 1024, i / 32 % 32 - 16];
            assert!(state.world.set_block(at[0], at[1], at[2], SAND));
        }
        // How much sand is saved, and the highest section with some.
        let saved = |state: &State| {
            let chunks = &state.save.as_ref().unwrap().chunks;
            let chunks = chunks.positions().filter_map(|(x, z)| chunks.get(x, z));
            let sections: Vec<_> = chunks.flat_map(|chunk| &chunk.sections).collect();
            let states = sections.iter().flat_map(|(_, section)| *section.states());
            (
                states.filter(|state| *state == SAND).count(),
                sections.iter().map(|(y, _)| *y).max(),
            )
        };
        for _ in 0..5 {
            state.tick_falling();
        }
        assert!(state.falling.in_the_air());
        state.save_all();
        assert_eq!(saved(&state).0, 8192, "while the world goes on");
        for _ in 0..5 {
            state.tick_falling();
        }
        state.handle(Inbound::Shutdown);
        assert_eq!(
            saved(&state),
            (8192, Some(0)),
            "all of it lies on the ground"
        );
    }

    /// Experience comes out of the dead with the next tick, and a save can be before it.
    #[test]
    fn no_save_loses_what_a_dead_player_left() {
        use super::hostile_tests::{OWNER, Server, config};
        for leaves in [false, true] {
            let mut server = Server::new(config());
            let temp = tempfile::tempdir().unwrap();
            let saves = SavesV774::new(Some(temp.path().join("saves")));
            let (folder, _) = saves
                .create("Test", 0, GameMode::Survival, WorldTypeV774::Flat, 0)
                .unwrap();
            let config = &server.state.config;
            let (blocks, items) = (config.blocks.clone(), config.items.clone());
            server.state.save = Some(saves.open_locked(&folder, blocks, items).unwrap());
            let session = &mut server.state.peers.get_mut(&OWNER).unwrap().session;
            session.set_level(16, &mut Output::default()).unwrap();
            session.end(&mut Output::default()).unwrap();
            if leaves {
                server.state.handle(Inbound::Close(OWNER));
            } else {
                server.state.save_all();
            }
            let dir = saves.dir(&folder).unwrap();
            let mobs = super::super::save::read_mobs(&dir).unwrap();
            let points: i32 = mobs.orbs.iter().map(|orb| orb.value).sum();
            assert_eq!(points, 100, "leaves: {leaves}");
        }
    }

    /// The item stays in the world, so the connection would end again at every start.
    #[test]
    fn a_packet_that_is_too_large_does_not_end_the_connection() {
        use std::sync::atomic::AtomicBool;
        let (to_player, from_server) = crossbeam_channel::unbounded();
        let (to_server, _inbox) = crossbeam_channel::unbounded();
        let connection = LocalConnection {
            peer: 1,
            to_server,
            from_server,
            guest: None,
        };
        for size in [3, mako_protocol::frame::MAX_FRAME_LEN + 1, 4] {
            to_player.send(vec![7; size]).unwrap();
        }
        drop(to_player);
        let (mut wire, on) = (Vec::new(), AtomicBool::new(false));
        let codec = mako_protocol::frame::FrameCodec::new();
        super::super::tcp::write_all(&mut wire, codec, &connection, &on, &on);
        assert_eq!(wire, [3, 7, 7, 7, 4, 7, 7, 7, 7]);
    }

    #[test]
    fn angles_wrap_into_one_byte() {
        assert_eq!(angle_byte(0.0), 0);
        assert_eq!(angle_byte(90.0), 64);
        assert_eq!(angle_byte(180.0), -128);
        assert_eq!(angle_byte(270.0), -64);
        assert_eq!(angle_byte(450.0), 64, "past a full turn");
        assert_eq!(angle_byte(-90.0), -64);
    }
}
