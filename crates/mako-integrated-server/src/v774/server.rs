use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound as ent_cb;
use mako_protocol::v774::hud::clientbound::TakeItemEntity;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound::{self as play_cb, BlockUpdate, KeepAlive};
use mako_world_v774::{BlockState, menu_index_to_player_inventory_slot};

use super::items::{ItemDrop, ItemEntities};
use super::melee;
use super::mobs::{MobKind, Mobs, PlayerHit, PlayerTarget, SOURCE_PLAYERS, sound_payload};
use super::registries::{self, item_blocks};
use super::save::{ItemPatch, PlayerDataV774, SaveTarget, SavedItemV774, SavedSlotV774};
use super::save::{SavedChunkV774, WorldTypeV774, write_player};
use super::session::{Attack, Output, Phase, ServerConfig, Session};
use super::terrain::TerrainBlocks;
use super::vitals::fall_reset_states;
use super::world::{FlatBlocks, ServerWorld};
use crate::error::ServerError;
use crate::save::{GameMode, PlayerState, SaveError, now_ms};

const TICK: Duration = Duration::from_millis(50);
const KEEP_ALIVE_TICKS: u64 = 300;
const AUTOSAVE_TICKS: u64 = 900;
const TIME_SYNC_TICKS: u64 = 20;
// New worlds start at sunrise + 1000 ticks, like vanilla's first morning.
const START_TIME_OF_DAY: i64 = 1000;
const MAX_ATTACK_REACH: f64 = 6.0;
const POSITION_QUANTUM: f64 = 4096.0;
pub(super) const MAX_QUANTIZED_DELTA: i64 = 32_767;

pub(super) fn angle_byte(degrees: f32) -> i8 {
    // Wrap first: a float-to-int cast saturates, so 200 degrees would stick at 127.
    (degrees.rem_euclid(360.0) * (256.0 / 360.0)) as u8 as i8
}

pub(super) fn quantized(position: [f64; 3]) -> [i64; 3] {
    position.map(|v| (v * POSITION_QUANTUM).floor() as i64)
}

fn info_payload(session: &Session) -> Option<Vec<u8>> {
    (ent_cb::PlayerInfoUpdate {
        actions: ent_cb::ACTION_ADD_PLAYER,
        entries: vec![ent_cb::PlayerInfoEntry {
            uuid: session.uuid(),
            name: Some(session.name().to_string()),
            properties: Vec::new(),
            chat_session: None,
            game_mode: None,
            listed: None,
            latency: None,
            display_name: None,
            list_order: None,
            show_hat: None,
        }],
    })
    .encode()
    .ok()
}

fn spawn_payload(session: &Session) -> Option<Vec<u8>> {
    (ent_cb::SpawnEntity {
        entity_id: session.entity_id(),
        uuid: session.uuid(),
        kind: registries::PLAYER_KIND,
        position: session.position(),
        velocity: LpVec3([0.0; 3]),
        pitch: angle_byte(session.pitch()),
        yaw: angle_byte(session.yaw()),
        head_yaw: angle_byte(session.yaw()),
        data: 0,
    })
    .encode()
    .ok()
}

enum Inbound {
    Open(u64, Sender<Vec<u8>>),
    Packet(u64, Vec<u8>),
    Close(u64),
    SetBlock(BlockPos, u32),
    SpawnMob(MobKind, [f64; 3]),
    GetBlock(i32, i32, i32, Sender<Option<BlockState>>),
    Shutdown,
}

pub struct LocalConnection {
    peer: u64,
    to_server: Sender<Inbound>,
    from_server: Receiver<Vec<u8>>,
}

impl LocalConnection {
    pub fn send(&self, payload: Vec<u8>) -> Result<(), ServerError> {
        self.to_server
            .send(Inbound::Packet(self.peer, payload))
            .map_err(|_| ServerError::Disconnected)
    }

    pub fn try_recv(&self) -> Result<Option<Vec<u8>>, ServerError> {
        match self.from_server.try_recv() {
            Ok(payload) => Ok(Some(payload)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(ServerError::Disconnected),
        }
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<Vec<u8>, ServerError> {
        match self.from_server.recv_timeout(timeout) {
            Ok(payload) => Ok(payload),
            Err(RecvTimeoutError::Timeout) => Err(ServerError::Timeout),
            Err(RecvTimeoutError::Disconnected) => Err(ServerError::Disconnected),
        }
    }
}

impl Drop for LocalConnection {
    fn drop(&mut self) {
        let _ = self.to_server.send(Inbound::Close(self.peer));
    }
}

pub struct LocalServer {
    inbox: Sender<Inbound>,
    next_peer: Arc<AtomicU64>,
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
        target: SaveTarget,
    ) -> Result<Self, ServerError> {
        config.game_mode = target.meta.game_mode;
        config.fall_reset_states = fall_reset_states(&target.blocks).into();
        config.item_blocks = item_blocks(&target.items, &target.blocks);
        config.items = target.items.clone();
        config.blocks = target.blocks.clone();
        let mut world = match target.meta.world_type {
            WorldTypeV774::Flat => ServerWorld::flat(config.dimension, blocks),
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
        Self::spawn_inner(config, world, Some(target))
    }

    fn spawn_inner(
        config: ServerConfig,
        mut world: ServerWorld,
        save: Option<SaveTarget>,
    ) -> Result<Self, ServerError> {
        if config.blocks.state_count() > 0 {
            world.set_light_opacity(super::world::light_opacity(&config.blocks));
        }
        let (inbox, rx) = crossbeam_channel::unbounded();
        let thread = std::thread::Builder::new()
            .name("mako-integrated-server-v774".into())
            .spawn(move || thread_main(rx, config, world, save))
            .map_err(ServerError::Spawn)?;
        Ok(Self {
            inbox,
            next_peer: Arc::new(AtomicU64::new(1)),
            thread: Some(thread),
        })
    }

    pub fn connect(&self) -> Result<LocalConnection, ServerError> {
        let peer = self.next_peer.fetch_add(1, Ordering::Relaxed);
        let (tx, from_server) = crossbeam_channel::unbounded();
        self.inbox
            .send(Inbound::Open(peer, tx))
            .map_err(|_| ServerError::Disconnected)?;
        Ok(LocalConnection {
            peer,
            to_server: self.inbox.clone(),
            from_server,
        })
    }

    pub fn set_block(&self, pos: BlockPos, state: u32) -> Result<(), ServerError> {
        self.inbox
            .send(Inbound::SetBlock(pos, state))
            .map_err(|_| ServerError::Disconnected)
    }

    /// Puts a mob into the world, the way the natural spawner does.
    pub fn spawn_mob(&self, kind: MobKind, position: [f64; 3]) -> Result<(), ServerError> {
        self.inbox
            .send(Inbound::SpawnMob(kind, position))
            .map_err(|_| ServerError::Disconnected)
    }

    pub fn block(&self, x: i32, y: i32, z: i32) -> Result<Option<BlockState>, ServerError> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.inbox
            .send(Inbound::GetBlock(x, y, z, tx))
            .map_err(|_| ServerError::Disconnected)?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| ServerError::Timeout)
    }

    pub fn shutdown(mut self) -> Result<(), ServerError> {
        self.inbox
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
        let _ = self.inbox.send(Inbound::Shutdown);
        if let Some(thread) = self.thread.take()
            && let Ok(Some(error)) = thread.join()
        {
            log::error!("the 1.21.11 world was not fully saved: {error}");
        }
    }
}

struct Peer {
    session: Session,
    tx: Sender<Vec<u8>>,
    announced: bool,
    last_pos: [f64; 3],
    last_yaw: i8,
    last_pitch: i8,
}

fn player_data(game_mode: GameMode, target: &SaveTarget, session: &Session) -> PlayerDataV774 {
    let mut data = PlayerDataV774::new();
    let vitals = session.vitals();
    data.dead = vitals.dead;
    if game_mode == GameMode::Survival {
        data.vitals = Some(vitals.to_saved());
    }
    let position = session.position();
    data.position = Some(PlayerState {
        x: position[0],
        y: position[1],
        z: position[2],
        yaw: session.yaw(),
        pitch: session.pitch(),
    });
    data.selected = i64::from(session.inventory().held_slot);
    for (menu, slot) in session.inventory().player_slots.iter().enumerate() {
        if slot.is_empty() {
            continue;
        }
        let Some(player_slot) = menu_index_to_player_inventory_slot(menu) else {
            continue;
        };
        let Ok(item_index) = u16::try_from(slot.item_id) else {
            continue;
        };
        let Some(name) = target.items.name(item_index) else {
            continue;
        };
        data.inventory.push(SavedSlotV774 {
            slot: i64::from(player_slot),
            stack: SavedItemV774 {
                item: name.to_string(),
                count: i64::from(slot.count),
                patch: ItemPatch::default(),
            },
        });
    }
    data
}

struct State {
    config: ServerConfig,
    world: ServerWorld,
    peers: HashMap<u64, Peer>,
    save: Option<SaveTarget>,
    save_error: Option<SaveError>,
    tick: u64,
    world_age: i64,
    time_of_day: i64,
    items: ItemEntities,
    mobs: Mobs,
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

    fn announce_join(&mut self, id: u64) {
        let mut own: Vec<Vec<u8>> = Vec::new();
        for (other, peer) in &self.peers {
            if *other == id || peer.session.phase() != Phase::Play {
                continue;
            }
            own.extend(info_payload(&peer.session));
            own.extend(spawn_payload(&peer.session));
        }
        own.extend(self.items.announce());
        own.extend(self.mobs.announce());
        let mut about: Vec<Vec<u8>> = Vec::new();
        if let Some(joiner) = self.peers.get_mut(&id) {
            about.extend(info_payload(&joiner.session));
            about.extend(spawn_payload(&joiner.session));
            for payload in own {
                let _ = joiner.tx.send(payload);
            }
            joiner.announced = true;
            joiner.last_pos = joiner.session.position();
            joiner.last_yaw = angle_byte(joiner.session.yaw());
            joiner.last_pitch = angle_byte(joiner.session.pitch());
        }
        self.broadcast_except(id, &about);
    }

    fn tick_entities(&mut self) {
        let mut moves: Vec<(u64, Vec<Vec<u8>>)> = Vec::new();
        for (id, peer) in &mut self.peers {
            if !peer.announced || peer.session.phase() != Phase::Play {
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
        let mut payloads = Vec::new();
        for drop in drops {
            payloads.extend(self.items.spawn(drop));
        }
        if !payloads.is_empty() {
            self.broadcast(&payloads);
        }
    }

    fn tick_items(&mut self) {
        let reach = f64::from(self.config.view_distance.max(2) + 1) * 16.0;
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

    fn send_to(&self, id: u64, payloads: Vec<Vec<u8>>) {
        if let Some(peer) = self.peers.get(&id) {
            for payload in payloads {
                let _ = peer.tx.send(payload);
            }
        }
    }

    fn tick_mobs(&mut self) {
        let targets: Vec<PlayerTarget> = self
            .peers
            .iter()
            .filter(|(_, peer)| peer.session.phase() == Phase::Play)
            .map(|(id, peer)| PlayerTarget {
                peer: *id,
                position: peer.session.position(),
                vulnerable: self.config.game_mode == GameMode::Survival
                    && !peer.session.vitals().dead,
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        let reach = f64::from(self.config.view_distance.max(2) + 1) * 16.0;
        let result = self.mobs.tick(
            &mut self.world,
            &self.config.blocks,
            &targets,
            self.time_of_day,
            reach,
            self.config.mob_spawning,
        );
        self.broadcast(&result.payloads);
        for hit in result.hits {
            self.hurt_player(hit);
        }
    }

    fn hurt_player(&mut self, hit: PlayerHit) {
        let Some(peer) = self.peers.get_mut(&hit.peer) else {
            return;
        };
        let mut out = Output::default();
        if peer
            .session
            .hurt(hit.damage, hit.source, hit.knockback, &mut out)
            .is_err()
        {
            return;
        }
        self.send_to(hit.peer, out.own);
        self.broadcast(&out.broadcast);
        self.spawn_drops(out.drops);
    }

    fn attack_mobs(&mut self, attacks: Vec<Attack>) {
        for attack in attacks {
            let Some(mob) = self.mobs.get(attack.target) else {
                continue;
            };
            if mob.reach_from(attack.eye) > MAX_ATTACK_REACH {
                continue;
            }
            let position = mob.position;
            let Some(strike) = self.mobs.attack(
                attack.target,
                attack.yaw,
                attack.damage,
                attack.knockback,
                attack.critical,
                &self.config.items,
            ) else {
                continue;
            };
            let mut payloads = strike.payloads;
            if !attack.critical {
                let name = if attack.charged {
                    melee::STRONG_SOUND
                } else {
                    melee::WEAK_SOUND
                };
                payloads.extend(sound_payload(name, SOURCE_PLAYERS, position, 1.0, 1.0));
            }
            self.broadcast(&payloads);
            self.spawn_drops(strike.drops);
        }
    }

    fn packet(&mut self, id: u64, payload: &[u8]) {
        let online = self
            .peers
            .values()
            .filter(|p| p.session.phase() == Phase::Play)
            .count();
        let Some(peer) = self.peers.get_mut(&id) else {
            return;
        };
        peer.session.set_online(online);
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
                self.broadcast(&out.broadcast);
                self.spawn_drops(std::mem::take(&mut out.drops));
                self.attack_mobs(std::mem::take(&mut out.attacks));
                if let Some(peer) = self.peers.get(&id) {
                    for payload in out.own {
                        if peer.tx.send(payload).is_err() {
                            self.peers.remove(&id);
                            return;
                        }
                    }
                }
                if entered {
                    self.announce_join(id);
                }
            }
            Err(_) => {
                self.peers.remove(&id);
            }
        }
    }

    fn set_block(&mut self, pos: BlockPos, state: u32) {
        if self.world.set_block(pos.x, pos.y, pos.z, state)
            && let Ok(payload) = (BlockUpdate {
                location: pos,
                block_state: state as i32,
            })
            .encode()
        {
            self.broadcast(&[payload]);
        }
    }

    fn record_save_result(&mut self, result: Result<(), SaveError>) {
        if let Err(error) = result
            && self.save_error.is_none()
        {
            self.save_error = Some(error);
        }
    }

    fn save_player(&self, session: &Session) -> Result<(), SaveError> {
        let Some(target) = &self.save else {
            return Ok(());
        };
        if session.phase() != Phase::Play {
            return Ok(());
        }
        let data = player_data(self.config.game_mode, target, session);
        write_player(target.dir(), session.uuid(), &data)
    }

    fn save_world(&mut self) -> Result<(), SaveError> {
        let Some(target) = &mut self.save else {
            return Ok(());
        };
        let mut dirty = false;
        for (cx, cz) in self.world.chunk_positions() {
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
        if dirty && let Err(error) = target.write_chunks() {
            first_error.get_or_insert(error);
        }
        if let Err(error) = target.write_item_entities(&self.items.to_saved(&self.config.items)) {
            first_error.get_or_insert(error);
        }
        if let Err(error) = target.write_mobs(&self.mobs.to_saved()) {
            first_error.get_or_insert(error);
        }
        target.meta.time_of_day = self.time_of_day;
        if let Err(error) = target.write_meta_now(now_ms()) {
            first_error.get_or_insert(error);
        }
        let game_mode = self.config.game_mode;
        for peer in self.peers.values() {
            if peer.session.phase() == Phase::Play {
                let data = player_data(game_mode, target, &peer.session);
                if let Err(error) = write_player(target.dir(), peer.session.uuid(), &data) {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    fn leave(&mut self, id: u64) {
        let Some(peer) = self.peers.remove(&id) else {
            return;
        };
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
            self.broadcast(&payloads);
        }
        if self.save.is_some() {
            let result = self
                .save_player(&peer.session)
                .and_then(|()| self.save_world());
            self.record_save_result(result);
        }
    }

    fn tick(&mut self) {
        self.tick += 1;
        self.world_age += 1;
        self.time_of_day += 1;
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
        self.tick_items();
        self.tick_mobs();
        if self.tick.is_multiple_of(KEEP_ALIVE_TICKS)
            && let Ok(payload) = (KeepAlive {
                id: self.tick as i64,
            })
            .encode()
        {
            self.broadcast(&[payload]);
        }
        let mut sends: Vec<(u64, Vec<Vec<u8>>)> = Vec::new();
        let mut broadcasts = Vec::new();
        let mut drops = Vec::new();
        for (id, peer) in &mut self.peers {
            let mut out = Output::default();
            if peer.session.tick(&mut out).is_err() {
                continue;
            }
            if !out.own.is_empty() {
                sends.push((*id, out.own));
            }
            broadcasts.extend(out.broadcast);
            drops.extend(out.drops);
        }
        for (id, payloads) in sends {
            if let Some(peer) = self.peers.get(&id) {
                for payload in payloads {
                    let _ = peer.tx.send(payload);
                }
            }
        }
        self.broadcast(&broadcasts);
        self.spawn_drops(drops);
        if self.tick.is_multiple_of(AUTOSAVE_TICKS) && self.save.is_some() {
            let result = self.save_world();
            self.record_save_result(result);
        }
    }

    fn handle(&mut self, message: Inbound) -> bool {
        match message {
            Inbound::Open(id, tx) => {
                let mut session = Session::new(self.config.clone());
                session.set_entity_id(id as i32);
                session.set_time(self.world_age, self.time_of_day);
                self.peers.insert(
                    id,
                    Peer {
                        session,
                        tx,
                        announced: false,
                        last_pos: [0.0; 3],
                        last_yaw: 0,
                        last_pitch: 0,
                    },
                );
            }
            Inbound::Packet(id, payload) => self.packet(id, &payload),
            Inbound::Close(id) => self.leave(id),
            Inbound::SetBlock(pos, state) => self.set_block(pos, state),
            Inbound::SpawnMob(kind, position) => {
                let payloads = self.mobs.spawn(kind, position, 0.0);
                self.broadcast(&payloads);
            }
            Inbound::GetBlock(x, y, z, reply) => {
                let _ = reply.send(self.world.block(x, y, z));
            }
            Inbound::Shutdown => {
                if self.save.is_some() {
                    let result = self.save_world();
                    self.record_save_result(result);
                }
                return false;
            }
        }
        true
    }
}

fn thread_main(
    rx: Receiver<Inbound>,
    config: ServerConfig,
    world: ServerWorld,
    save: Option<SaveTarget>,
) -> Option<SaveError> {
    let items = save.as_ref().map_or_else(ItemEntities::new, |target| {
        ItemEntities::restore(&target.item_entities, &config.items)
    });
    let seed = now_ms() as u64;
    let mobs = save.as_ref().map_or_else(
        || Mobs::new(seed),
        |target| Mobs::restore(seed, &target.mobs),
    );
    let mut state = State {
        config,
        world,
        peers: HashMap::new(),
        items,
        mobs,
        save,
        save_error: None,
        tick: 0,
        world_age: 0,
        time_of_day: 0,
    };
    state.time_of_day = state
        .save
        .as_ref()
        .map_or(START_TIME_OF_DAY, |save| save.meta.time_of_day);
    let mut next = Instant::now() + TICK;
    loop {
        let now = Instant::now();
        if now >= next {
            state.tick();
            next = if now.saturating_duration_since(next) > Duration::from_millis(250) {
                now + TICK
            } else {
                next + TICK
            };
            continue;
        }
        match rx.recv_timeout(next.saturating_duration_since(now)) {
            Ok(message) => {
                if !state.handle(message) {
                    return state.save_error;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return state.save_error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::angle_byte;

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
