use std::collections::{HashMap, HashSet};

use mako_protocol::Error as ProtocolError;
use mako_protocol::codec::{read_string, write_string};
use mako_protocol::packet::{
    Handshake, NextState, Packet, Ping, Pong, StatusRequest, StatusResponse, packet_id,
};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::chunk::UnloadChunk;
use mako_protocol::v774::configuration::KnownPack;
use mako_protocol::v774::configuration::clientbound as cfg_cb;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::entities::clientbound::AcknowledgeBlockChange;
use mako_protocol::v774::entities::serverbound::{PlayerAction, UseItemOn};
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess};
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_protocol::v774::play::{BlockPos, GlobalPos, SpawnInfo};
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_world_v774::{AIR, Dimension};
use thiserror::Error;

use super::registries;
use super::world::FlatWorld;

const BRAND_CHANNEL: &str = "minecraft:brand";
const MAX_BRAND_CHARS: usize = 256;
const FEATURE_VANILLA: &str = "minecraft:vanilla";
const CORE_PACK_NAMESPACE: &str = "minecraft";
const CORE_PACK_ID: &str = "core";
const GAME_VERSION: &str = "1.21.11";
const GAME_MODE_CREATIVE: i8 = 1;
const PREVIOUS_GAME_MODE_NONE: u8 = 255;
const ABILITIES_CREATIVE: i8 = 0x0d;
const GAME_EVENT_WAIT_FOR_CHUNKS: u8 = 13;
const MAX_COORDINATE: f64 = 3.0e7;
const ACTION_START_DESTROY: i32 = 0;
const HOTBAR_FIRST_SLOT: i16 = 36;
const MAIN_HAND: i32 = 0;
const EYE_HEIGHT: f64 = 1.62;
const MAX_EDIT_DISTANCE_SQ: f64 = 8.0 * 8.0;

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("client protocol {0} is not 774")]
    UnsupportedProtocol(i32),
    #[error("unexpected packet {id:#04x} in {phase}")]
    Unexpected { id: i32, phase: &'static str },
    #[error("the connection is closed")]
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    pub brand: String,
    pub dimension: Dimension,
    pub view_distance: i32,
    pub place_state: u32,
    pub item_blocks: HashMap<i32, u32>,
    pub motd: String,
    pub max_players: u32,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            brand: "mako".into(),
            dimension: Dimension::OVERWORLD,
            view_distance: 8,
            place_state: 1,
            item_blocks: HashMap::new(),
            motd: "Mako Client".into(),
            max_players: 8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Handshake,
    Status,
    Login,
    AwaitLoginAcknowledged,
    Configuration,
    Play,
    Closed,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Phase::Handshake => "handshake",
            Phase::Status => "status",
            Phase::Login => "login",
            Phase::AwaitLoginAcknowledged => "login (waiting for acknowledgement)",
            Phase::Configuration => "configuration",
            Phase::Play => "play",
            Phase::Closed => "closed",
        }
    }
}

#[derive(Debug, Default)]
pub struct Output {
    pub own: Vec<Vec<u8>>,
    pub broadcast: Vec<Vec<u8>>,
}

impl Output {
    pub fn send<P: Packet>(&mut self, packet: &P) -> Result<(), SessionError> {
        self.own.push(packet.encode()?);
        Ok(())
    }

    pub fn send_all<P: Packet>(&mut self, packet: &P) -> Result<(), SessionError> {
        self.broadcast.push(packet.encode()?);
        Ok(())
    }
}

#[derive(Debug)]
pub struct Session {
    config: ServerConfig,
    phase: Phase,
    uuid: u128,
    name: String,
    client_view_distance: i8,
    client_brand: Option<String>,
    entity_id: i32,
    position: [f64; 3],
    center: (i32, i32),
    radius: i32,
    loaded: HashSet<(i32, i32)>,
    next_teleport: i32,
    hotbar: [i32; 9],
    held: usize,
    online: usize,
}

impl Session {
    pub fn new(config: ServerConfig) -> Self {
        Self {
            config,
            phase: Phase::Handshake,
            uuid: 0,
            name: String::new(),
            client_view_distance: 8,
            client_brand: None,
            entity_id: 1,
            position: [0.0; 3],
            center: (0, 0),
            radius: 0,
            loaded: HashSet::new(),
            next_teleport: 1,
            hotbar: [0; 9],
            held: 0,
            online: 0,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn uuid(&self) -> u128 {
        self.uuid
    }

    pub fn client_brand(&self) -> Option<&str> {
        self.client_brand.as_deref()
    }

    fn unexpected(&self, id: i32) -> SessionError {
        SessionError::Unexpected {
            id,
            phase: self.phase.name(),
        }
    }

    pub fn set_online(&mut self, online: usize) {
        self.online = online;
    }

    pub fn position(&self) -> [f64; 3] {
        self.position
    }

    pub fn loaded_chunks(&self) -> usize {
        self.loaded.len()
    }

    pub fn handle(
        &mut self,
        payload: &[u8],
        world: &mut FlatWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let id = packet_id(payload)?;
        match self.phase {
            Phase::Handshake => self.handshake(id, payload),
            Phase::Status => self.status(id, payload, out),
            Phase::Login => self.login(id, payload, out),
            Phase::AwaitLoginAcknowledged => self.login_acknowledged(id, payload, out),
            Phase::Configuration => self.configuration(id, payload, world, out),
            Phase::Play => self.play(id, payload, world, out),
            Phase::Closed => Err(SessionError::Closed),
        }
    }

    fn handshake(&mut self, id: i32, payload: &[u8]) -> Result<(), SessionError> {
        if id != Handshake::ID {
            return Err(self.unexpected(id));
        }
        let handshake = Handshake::decode(payload)?;
        match handshake.next_state {
            NextState::Status => {
                self.phase = Phase::Status;
                Ok(())
            }
            NextState::Login => {
                if handshake.protocol_version != PROTOCOL {
                    return Err(SessionError::UnsupportedProtocol(
                        handshake.protocol_version,
                    ));
                }
                self.phase = Phase::Login;
                Ok(())
            }
        }
    }

    fn status(&mut self, id: i32, payload: &[u8], out: &mut Output) -> Result<(), SessionError> {
        match id {
            StatusRequest::ID => {
                StatusRequest::decode(payload)?;
                let json = serde_json::json!({
                    "version": {"name": GAME_VERSION, "protocol": PROTOCOL},
                    "players": {"max": self.config.max_players, "online": self.online},
                    "description": {"text": self.config.motd},
                });
                out.send(&StatusResponse {
                    json: json.to_string(),
                })
            }
            Ping::ID => {
                let ping = Ping::decode(payload)?;
                out.send(&Pong {
                    payload: ping.payload,
                })?;
                self.phase = Phase::Closed;
                Ok(())
            }
            _ => Err(self.unexpected(id)),
        }
    }
    fn login(&mut self, id: i32, payload: &[u8], out: &mut Output) -> Result<(), SessionError> {
        if id != LoginStart::ID {
            return Err(self.unexpected(id));
        }
        let start = LoginStart::decode(payload)?;
        out.send(&LoginSuccess {
            uuid: start.uuid,
            name: start.name.clone(),
            properties: Vec::new(),
        })?;
        self.uuid = start.uuid;
        self.name = start.name;
        self.phase = Phase::AwaitLoginAcknowledged;
        Ok(())
    }

    fn login_acknowledged(
        &mut self,
        id: i32,
        payload: &[u8],
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if id != LoginAcknowledged::ID {
            return Err(self.unexpected(id));
        }
        LoginAcknowledged::decode(payload)?;
        self.phase = Phase::Configuration;
        let mut brand = Vec::new();
        write_string(&mut brand, &self.config.brand, MAX_BRAND_CHARS)?;
        out.send(&cfg_cb::PluginMessage {
            channel: BRAND_CHANNEL.into(),
            data: brand,
        })?;
        out.send(&cfg_cb::FeatureFlags {
            features: vec![FEATURE_VANILLA.into()],
        })?;
        out.send(&cfg_cb::KnownPacks {
            packs: vec![KnownPack {
                namespace: CORE_PACK_NAMESPACE.into(),
                id: CORE_PACK_ID.into(),
                version: GAME_VERSION.into(),
            }],
        })
    }

    fn configuration(
        &mut self,
        id: i32,
        payload: &[u8],
        world: &mut FlatWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        match id {
            cfg_sb::ClientInformation::ID => {
                let info = cfg_sb::ClientInformation::decode(payload)?;
                self.client_view_distance = info.view_distance;
                Ok(())
            }
            cfg_sb::PluginMessage::ID => {
                let message = cfg_sb::PluginMessage::decode(payload)?;
                if message.channel == BRAND_CHANNEL {
                    let mut data = message.data.as_slice();
                    self.client_brand = read_string(&mut data, MAX_BRAND_CHARS).ok();
                }
                Ok(())
            }
            cfg_sb::KnownPacks::ID => {
                cfg_sb::KnownPacks::decode(payload)?;
                for registry in registries::registries(self.config.dimension) {
                    out.send(&cfg_cb::RegistryData { registry })?;
                }
                out.send(&cfg_cb::UpdateTags {
                    registries: registries::tags(),
                })?;
                out.send(&cfg_cb::FinishConfiguration)
            }
            cfg_sb::AcknowledgeFinishConfiguration::ID => {
                cfg_sb::AcknowledgeFinishConfiguration::decode(payload)?;
                self.phase = Phase::Play;
                self.enter_play(world, out)
            }
            cfg_sb::KeepAlive::ID | cfg_sb::Pong::ID | cfg_sb::ResourcePackResponse::ID => Ok(()),
            _ => Err(self.unexpected(id)),
        }
    }

    fn enter_play(&mut self, world: &mut FlatWorld, out: &mut Output) -> Result<(), SessionError> {
        let dimension = self.config.dimension;
        let client = i32::from(self.client_view_distance).max(2);
        self.radius = self.config.view_distance.clamp(2, 32).min(client);
        let surface = world.surface_y();
        self.position = [0.5, f64::from(surface), 0.5];
        self.center = (0, 0);
        out.send(&play_cb::Login {
            entity_id: self.entity_id,
            hardcore: false,
            world_names: vec![registries::OVERWORLD.into()],
            max_players: 20,
            view_distance: self.radius,
            simulation_distance: self.radius,
            reduced_debug_info: false,
            respawn_screen: true,
            limited_crafting: false,
            spawn: SpawnInfo {
                dimension_type: 0,
                dimension: registries::OVERWORLD.into(),
                hashed_seed: 0,
                game_mode: GAME_MODE_CREATIVE,
                previous_game_mode: PREVIOUS_GAME_MODE_NONE,
                debug: false,
                flat: true,
                death: None,
                portal_cooldown: 0,
                sea_level: dimension.min_y + 63,
            },
            enforces_secure_chat: false,
        })?;
        out.send(&play_cb::PlayerAbilities {
            flags: ABILITIES_CREATIVE,
            flying_speed: 0.05,
            walking_speed: 0.1,
        })?;
        out.send(&play_cb::SetDefaultSpawnPosition {
            global_pos: GlobalPos {
                dimension: registries::OVERWORLD.into(),
                position: BlockPos {
                    x: 0,
                    y: surface,
                    z: 0,
                }
                .to_packed(),
            },
            yaw: 0.0,
            pitch: 0.0,
        })?;
        out.send(&play_cb::UpdateTime {
            world_age: 0,
            time_of_day: 6000,
            tick_day_time: false,
        })?;
        self.send_position(out)?;
        out.send(&play_cb::GameEvent {
            reason: GAME_EVENT_WAIT_FOR_CHUNKS,
            value: 0.0,
        })?;
        out.send(&play_cb::SetChunkCacheCenter {
            chunk_x: self.center.0,
            chunk_z: self.center.1,
        })?;
        out.send(&play_cb::SetChunkCacheRadius {
            view_distance: self.radius,
        })?;
        self.stream_chunks(world, out)
    }

    fn send_position(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let teleport_id = self.next_teleport;
        self.next_teleport += 1;
        out.send(&play_cb::SyncPosition {
            teleport_id,
            position: self.position,
            motion: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            relative: 0,
        })
    }

    fn stream_chunks(
        &mut self,
        world: &mut FlatWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let (cx, cz) = self.center;
        let r = self.radius;
        let mut wanted = Vec::new();
        for dx in -r..=r {
            for dz in -r..=r {
                wanted.push((cx + dx, cz + dz));
            }
        }
        wanted.sort_by_key(|&(x, z)| (x - cx).pow(2) + (z - cz).pow(2));
        let wanted_set: HashSet<(i32, i32)> = wanted.iter().copied().collect();
        let mut stale: Vec<(i32, i32)> = self
            .loaded
            .iter()
            .copied()
            .filter(|c| !wanted_set.contains(c))
            .collect();
        stale.sort_unstable();
        for (x, z) in stale {
            self.loaded.remove(&(x, z));
            out.send(&UnloadChunk { x, z })?;
        }
        let fresh: Vec<(i32, i32)> = wanted
            .into_iter()
            .filter(|c| !self.loaded.contains(c))
            .collect();
        if fresh.is_empty() {
            return Ok(());
        }
        out.send(&play_cb::ChunkBatchStart)?;
        for &(x, z) in &fresh {
            out.send(&world.chunk_packet(x, z))?;
            self.loaded.insert((x, z));
        }
        out.send(&play_cb::ChunkBatchFinished {
            size: fresh.len() as i32,
        })
    }

    fn moved(
        &mut self,
        position: [f64; 3],
        world: &mut FlatWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if !position
            .iter()
            .all(|v| v.is_finite() && v.abs() < MAX_COORDINATE)
        {
            return Ok(());
        }
        self.position = position;
        let center = (
            (position[0].floor() as i32) >> 4,
            (position[2].floor() as i32) >> 4,
        );
        if center != self.center {
            self.center = center;
            out.send(&play_cb::SetChunkCacheCenter {
                chunk_x: center.0,
                chunk_z: center.1,
            })?;
            self.stream_chunks(world, out)?;
        }
        Ok(())
    }

    fn play(
        &mut self,
        id: i32,
        payload: &[u8],
        world: &mut FlatWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        match id {
            play_sb::MovePlayerPos::ID => {
                let m = play_sb::MovePlayerPos::decode(payload)?;
                self.moved([m.x, m.y, m.z], world, out)
            }
            play_sb::MovePlayerPosRot::ID => {
                let m = play_sb::MovePlayerPosRot::decode(payload)?;
                self.moved([m.x, m.y, m.z], world, out)
            }
            PlayerAction::ID => {
                let action = PlayerAction::decode(payload)?;
                if action.status == ACTION_START_DESTROY {
                    self.break_block(action.location, action.sequence, world, out)?;
                }
                Ok(())
            }
            SetCreativeModeSlot::ID => {
                let set = SetCreativeModeSlot::decode(payload)?;
                if let Some(index) = set.slot.checked_sub(HOTBAR_FIRST_SLOT)
                    && let Some(cell) = usize::try_from(index)
                        .ok()
                        .and_then(|i| self.hotbar.get_mut(i))
                {
                    *cell = if set.item.is_empty() {
                        0
                    } else {
                        set.item.item_id
                    };
                }
                Ok(())
            }
            play_sb::SetHeldSlot::ID => {
                let held = play_sb::SetHeldSlot::decode(payload)?;
                if let Some(slot) = usize::try_from(held.slot).ok().filter(|&s| s < 9) {
                    self.held = slot;
                }
                Ok(())
            }
            UseItemOn::ID => {
                let action = UseItemOn::decode(payload)?;
                self.place_block(&action, world, out)
            }
            play_sb::ConfirmTeleport::ID => {
                play_sb::ConfirmTeleport::decode(payload)?;
                Ok(())
            }
            play_sb::ChunkBatchReceived::ID => {
                play_sb::ChunkBatchReceived::decode(payload)?;
                Ok(())
            }
            play_sb::KeepAlive::ID => {
                play_sb::KeepAlive::decode(payload)?;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn within_reach(&self, pos: BlockPos) -> bool {
        let dx = f64::from(pos.x) + 0.5 - self.position[0];
        let dy = f64::from(pos.y) + 0.5 - (self.position[1] + EYE_HEIGHT);
        let dz = f64::from(pos.z) + 0.5 - self.position[2];
        dx * dx + dy * dy + dz * dz <= MAX_EDIT_DISTANCE_SQ
    }

    fn change_block(
        &mut self,
        pos: BlockPos,
        state: u32,
        world: &mut FlatWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if world.set_block(pos.x, pos.y, pos.z, state) {
            out.send_all(&play_cb::BlockUpdate {
                location: pos,
                block_state: state as i32,
            })?;
        }
        Ok(())
    }

    fn resend_block(
        &mut self,
        pos: BlockPos,
        world: &mut FlatWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if let Some(state) = world.block(pos.x, pos.y, pos.z) {
            out.send(&play_cb::BlockUpdate {
                location: pos,
                block_state: state as i32,
            })?;
        }
        Ok(())
    }

    fn break_block(
        &mut self,
        pos: BlockPos,
        sequence: i32,
        world: &mut FlatWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        match world.block(pos.x, pos.y, pos.z) {
            Some(state) if state != AIR && self.within_reach(pos) => {
                self.change_block(pos, AIR, world, out)?;
            }
            _ => self.resend_block(pos, world, out)?,
        }
        out.send(&AcknowledgeBlockChange { sequence })
    }

    fn held_state(&self, hand: i32) -> Option<u32> {
        if self.config.item_blocks.is_empty() {
            return Some(self.config.place_state);
        }
        if hand != MAIN_HAND {
            return None;
        }
        self.config
            .item_blocks
            .get(&self.hotbar[self.held])
            .copied()
    }

    fn place_block(
        &mut self,
        action: &UseItemOn,
        world: &mut FlatWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let (dx, dy, dz) = match action.direction {
            0 => (0, -1, 0),
            1 => (0, 1, 0),
            2 => (0, 0, -1),
            3 => (0, 0, 1),
            4 => (-1, 0, 0),
            5 => (1, 0, 0),
            _ => return Ok(()),
        };
        let target = BlockPos {
            x: action.location.x + dx,
            y: action.location.y + dy,
            z: action.location.z + dz,
        };
        let free = world.block(target.x, target.y, target.z) == Some(AIR);
        let state = self.held_state(action.hand);
        if let Some(state) = state
            && free
            && self.within_reach(target)
        {
            self.change_block(target, state, world, out)?;
        } else {
            self.resend_block(target, world, out)?;
        }
        out.send(&AcknowledgeBlockChange {
            sequence: action.sequence,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_protocol::v774::chunk::ChunkData;
    use mako_world_v774::World;

    use crate::v774::world::FlatBlocks;

    const UUID: u128 = 0x1111_2222_3333_4444_5555_6666_7777_8888;

    fn world() -> FlatWorld {
        FlatWorld::classic(FlatBlocks::default())
    }

    fn handshake(protocol: i32, next: NextState) -> Vec<u8> {
        Handshake {
            protocol_version: protocol,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: next,
        }
        .encode()
        .unwrap()
    }

    fn feed(session: &mut Session, world: &mut FlatWorld, packet: &impl Packet) -> Output {
        let mut out = Output::default();
        session
            .handle(&packet.encode().unwrap(), world, &mut out)
            .unwrap();
        out
    }

    fn ids(out: &Output) -> Vec<i32> {
        out.own.iter().map(|p| packet_id(p).unwrap()).collect()
    }

    fn start(session: &mut Session, world: &mut FlatWorld) -> Output {
        let mut out = Output::default();
        session
            .handle(&handshake(774, NextState::Login), world, &mut out)
            .unwrap();
        feed(
            session,
            world,
            &LoginStart {
                name: "Tester".into(),
                uuid: UUID,
            },
        )
    }

    fn join(session: &mut Session, world: &mut FlatWorld) -> Output {
        start(session, world);
        feed(session, world, &LoginAcknowledged);
        feed(session, world, &cfg_sb::ClientInformation::default());
        feed(session, world, &cfg_sb::KnownPacks { packs: Vec::new() });
        feed(session, world, &cfg_sb::AcknowledgeFinishConfiguration)
    }

    #[test]
    fn rejects_other_protocols() {
        let mut session = Session::new(ServerConfig::default());
        let err = session
            .handle(
                &handshake(47, NextState::Login),
                &mut world(),
                &mut Output::default(),
            )
            .unwrap_err();
        assert!(matches!(err, SessionError::UnsupportedProtocol(47)));
    }

    #[test]
    fn status_replies_with_version_motd_and_pong() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        let mut out = Output::default();
        session
            .handle(&handshake(47, NextState::Status), &mut world, &mut out)
            .unwrap();
        session.set_online(3);
        let out = feed(&mut session, &mut world, &StatusRequest);
        let response = StatusResponse::decode(&out.own[0]).unwrap();
        let json: serde_json::Value = serde_json::from_str(&response.json).unwrap();
        assert_eq!(json["version"]["protocol"], 774);
        assert_eq!(json["version"]["name"], "1.21.11");
        assert_eq!(json["players"]["online"], 3);
        assert_eq!(json["players"]["max"], 8);
        assert_eq!(json["description"]["text"], "Mako Client");
        let out = feed(&mut session, &mut world, &Ping { payload: 99 });
        assert_eq!(Pong::decode(&out.own[0]).unwrap().payload, 99);
        assert_eq!(session.phase(), Phase::Closed);
    }
    #[test]
    fn login_answers_with_success() {
        let mut session = Session::new(ServerConfig::default());
        let out = start(&mut session, &mut world());
        assert_eq!(out.own.len(), 1);
        let success = LoginSuccess::decode(&out.own[0]).unwrap();
        assert_eq!(success.uuid, UUID);
        assert_eq!(success.name, "Tester");
        assert_eq!(session.phase(), Phase::AwaitLoginAcknowledged);
    }

    #[test]
    fn packets_out_of_order_are_errors() {
        let mut session = Session::new(ServerConfig::default());
        let err = session
            .handle(
                &LoginAcknowledged.encode().unwrap(),
                &mut world(),
                &mut Output::default(),
            )
            .unwrap_err();
        assert!(matches!(err, SessionError::Unexpected { .. }));
    }

    #[test]
    fn configuration_runs_in_order() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        start(&mut session, &mut world);
        let out = feed(&mut session, &mut world, &LoginAcknowledged);
        assert_eq!(session.phase(), Phase::Configuration);
        assert_eq!(
            ids(&out),
            [
                cfg_cb::PluginMessage::ID,
                cfg_cb::FeatureFlags::ID,
                cfg_cb::KnownPacks::ID
            ]
        );

        let mut brand = Vec::new();
        write_string(&mut brand, "mako", 256).unwrap();
        feed(
            &mut session,
            &mut world,
            &cfg_sb::PluginMessage {
                channel: BRAND_CHANNEL.into(),
                data: brand,
            },
        );
        feed(
            &mut session,
            &mut world,
            &cfg_sb::ClientInformation::default(),
        );
        assert_eq!(session.client_brand(), Some("mako"));

        let out = feed(
            &mut session,
            &mut world,
            &cfg_sb::KnownPacks { packs: Vec::new() },
        );
        assert_eq!(
            ids(&out),
            [
                cfg_cb::RegistryData::ID,
                cfg_cb::RegistryData::ID,
                cfg_cb::UpdateTags::ID,
                cfg_cb::FinishConfiguration::ID
            ]
        );
        let dimension = cfg_cb::RegistryData::decode(&out.own[0]).unwrap();
        assert_eq!(dimension.registry.id, registries::REGISTRY_DIMENSION_TYPE);

        feed(
            &mut session,
            &mut world,
            &cfg_sb::AcknowledgeFinishConfiguration,
        );
        assert_eq!(session.phase(), Phase::Play);
    }

    #[test]
    fn play_entry_sends_login_position_and_a_chunk_batch() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        let out = join(&mut session, &mut world);
        let ids = ids(&out);
        assert_eq!(ids[0], play_cb::Login::ID);
        let position = ids
            .iter()
            .position(|&i| i == play_cb::SyncPosition::ID)
            .unwrap();
        let batch_start = ids
            .iter()
            .position(|&i| i == play_cb::ChunkBatchStart::ID)
            .unwrap();
        assert!(position < batch_start);
        assert_eq!(*ids.last().unwrap(), play_cb::ChunkBatchFinished::ID);

        let login = play_cb::Login::decode(&out.own[0]).unwrap();
        assert_eq!(login.view_distance, 8);
        assert_eq!(login.spawn.game_mode, 1);
        assert!(login.spawn.flat);

        let chunks = ids.iter().filter(|&&i| i == ChunkData::ID).count();
        assert_eq!(chunks, 17 * 17);
        let finished = play_cb::ChunkBatchFinished::decode(out.own.last().unwrap()).unwrap();
        assert_eq!(finished.size, 17 * 17);
        assert_eq!(session.loaded_chunks(), 17 * 17);

        let sync = play_cb::SyncPosition::decode(&out.own[position]).unwrap();
        assert_eq!(sync.position, [0.5, -60.0, 0.5]);
    }

    #[test]
    fn the_first_chunks_are_the_closest() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        let out = join(&mut session, &mut world);
        let first = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == ChunkData::ID)
            .unwrap();
        let chunk = ChunkData::decode(first).unwrap();
        assert_eq!((chunk.x, chunk.z), (0, 0));
    }

    #[test]
    fn client_view_distance_limits_the_radius() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        start(&mut session, &mut world);
        feed(&mut session, &mut world, &LoginAcknowledged);
        feed(
            &mut session,
            &mut world,
            &cfg_sb::ClientInformation {
                view_distance: 3,
                ..Default::default()
            },
        );
        feed(
            &mut session,
            &mut world,
            &cfg_sb::KnownPacks { packs: Vec::new() },
        );
        let out = feed(
            &mut session,
            &mut world,
            &cfg_sb::AcknowledgeFinishConfiguration,
        );
        assert_eq!(
            play_cb::Login::decode(&out.own[0]).unwrap().view_distance,
            3
        );
        assert_eq!(session.loaded_chunks(), 7 * 7);
    }

    #[test]
    fn the_sent_chunks_load_in_the_client_world() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        let out = join(&mut session, &mut world);
        let mut client = World::new(Dimension::OVERWORLD);
        for payload in &out.own {
            if packet_id(payload).unwrap() == ChunkData::ID {
                client
                    .load_chunk(&ChunkData::decode(payload).unwrap())
                    .unwrap();
            }
        }
        let blocks = FlatBlocks::default();
        assert_eq!(client.len(), 17 * 17);
        assert_eq!(client.block(0, -61, 0), Some(blocks.grass));
        assert_eq!(client.block(100, -64, -100), Some(blocks.bedrock));
    }

    #[test]
    fn moving_to_a_new_chunk_streams_the_edge() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let out = feed(
            &mut session,
            &mut world,
            &play_sb::MovePlayerPos {
                x: 20.5,
                y: -60.0,
                z: 0.5,
                flags: 1,
            },
        );
        let ids = ids(&out);
        assert_eq!(ids[0], play_cb::SetChunkCacheCenter::ID);
        let loaded = ids.iter().filter(|&&i| i == ChunkData::ID).count();
        let unloaded = ids.iter().filter(|&&i| i == UnloadChunk::ID).count();
        assert_eq!(loaded, 17);
        assert_eq!(unloaded, 17);
        assert_eq!(session.loaded_chunks(), 17 * 17);
        assert_eq!(session.position(), [20.5, -60.0, 0.5]);
    }

    #[test]
    fn moving_inside_a_chunk_sends_nothing() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let out = feed(
            &mut session,
            &mut world,
            &play_sb::MovePlayerPosRot {
                x: 5.0,
                y: -60.0,
                z: 5.0,
                yaw: 10.0,
                pitch: 5.0,
                flags: 1,
            },
        );
        assert!(out.own.is_empty());
    }

    #[test]
    fn broken_positions_are_ignored() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let out = feed(
            &mut session,
            &mut world,
            &play_sb::MovePlayerPos {
                x: f64::NAN,
                y: 0.0,
                z: 0.0,
                flags: 0,
            },
        );
        assert!(out.own.is_empty());
        assert_eq!(session.position(), [0.5, -60.0, 0.5]);
    }

    #[test]
    fn unknown_play_packets_are_skipped() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let mut out = Output::default();
        session
            .handle(&[0x7e, 1, 2, 3], &mut world, &mut out)
            .unwrap();
        assert!(out.own.is_empty());
    }

    fn pos(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos { x, y, z }
    }

    fn dig(session: &mut Session, world: &mut FlatWorld, at: BlockPos, sequence: i32) -> Output {
        feed(
            session,
            world,
            &PlayerAction {
                status: 0,
                location: at,
                face: 1,
                sequence,
            },
        )
    }

    fn place(
        session: &mut Session,
        world: &mut FlatWorld,
        on: BlockPos,
        direction: i32,
        sequence: i32,
    ) -> Output {
        feed(
            session,
            world,
            &UseItemOn {
                hand: 0,
                location: on,
                direction,
                cursor: [0.5, 1.0, 0.5],
                inside_block: false,
                world_border_hit: false,
                sequence,
            },
        )
    }

    #[test]
    fn breaking_a_block_updates_everyone_and_acknowledges() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let out = dig(&mut session, &mut world, pos(1, -61, 0), 7);
        assert_eq!(world.block(1, -61, 0), Some(AIR));
        assert_eq!(out.broadcast.len(), 1);
        let update = play_cb::BlockUpdate::decode(&out.broadcast[0]).unwrap();
        assert_eq!(update.location, pos(1, -61, 0));
        assert_eq!(update.block_state, 0);
        assert_eq!(out.own.len(), 1);
        assert_eq!(
            AcknowledgeBlockChange::decode(&out.own[0])
                .unwrap()
                .sequence,
            7
        );
    }

    #[test]
    fn breaking_air_resends_the_real_block() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let out = dig(&mut session, &mut world, pos(1, -59, 0), 3);
        assert!(out.broadcast.is_empty());
        assert_eq!(
            ids(&out),
            [play_cb::BlockUpdate::ID, AcknowledgeBlockChange::ID]
        );
        let update = play_cb::BlockUpdate::decode(&out.own[0]).unwrap();
        assert_eq!(update.block_state, 0);
    }

    #[test]
    fn far_blocks_are_not_broken() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let out = dig(&mut session, &mut world, pos(40, -61, 0), 4);
        assert!(out.broadcast.is_empty());
        assert_eq!(world.block(40, -61, 0), Some(FlatBlocks::default().grass));
        let update = play_cb::BlockUpdate::decode(&out.own[0]).unwrap();
        assert_eq!(update.block_state, FlatBlocks::default().grass as i32);
    }

    #[test]
    fn placing_fills_the_block_next_to_the_clicked_face() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let out = place(&mut session, &mut world, pos(2, -61, 0), 1, 9);
        assert_eq!(world.block(2, -60, 0), Some(1));
        let update = play_cb::BlockUpdate::decode(&out.broadcast[0]).unwrap();
        assert_eq!(update.location, pos(2, -60, 0));
        assert_eq!(update.block_state, 1);
        assert_eq!(
            AcknowledgeBlockChange::decode(&out.own[0])
                .unwrap()
                .sequence,
            9
        );

        let out = place(&mut session, &mut world, pos(2, -60, 0), 5, 10);
        assert_eq!(world.block(3, -60, 0), Some(1));
        assert_eq!(out.broadcast.len(), 1);
    }

    #[test]
    fn placing_into_a_solid_block_is_refused() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let out = place(&mut session, &mut world, pos(2, -61, 0), 0, 11);
        assert!(out.broadcast.is_empty());
        assert_eq!(world.block(2, -62, 0), Some(FlatBlocks::default().dirt));
        assert_eq!(
            ids(&out),
            [play_cb::BlockUpdate::ID, AcknowledgeBlockChange::ID]
        );
    }

    #[test]
    fn edits_reach_chunks_streamed_later() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        dig(&mut session, &mut world, pos(1, -61, 0), 1);
        let packet = world.chunk_packet(0, 0);
        let mut client = World::new(Dimension::OVERWORLD);
        client.load_chunk(&packet).unwrap();
        assert_eq!(client.block(1, -61, 0), Some(AIR));
    }

    fn with_items() -> (Session, FlatWorld) {
        let mut config = ServerConfig::default();
        config.item_blocks.insert(77, 1234);
        let mut session = Session::new(config);
        let mut world = world();
        join(&mut session, &mut world);
        (session, world)
    }

    fn give(session: &mut Session, world: &mut FlatWorld, slot: i16, item_id: i32) {
        feed(
            session,
            world,
            &SetCreativeModeSlot {
                slot,
                item: mako_protocol::v774::slot::Slot {
                    count: 1,
                    item_id,
                    ..Default::default()
                },
            },
        );
    }

    #[test]
    fn placing_uses_the_held_item() {
        let (mut session, mut world) = with_items();
        give(&mut session, &mut world, 38, 77);
        feed(&mut session, &mut world, &play_sb::SetHeldSlot { slot: 2 });
        let out = place(&mut session, &mut world, pos(2, -61, 0), 1, 1);
        assert_eq!(world.block(2, -60, 0), Some(1234));
        assert_eq!(
            play_cb::BlockUpdate::decode(&out.broadcast[0])
                .unwrap()
                .block_state,
            1234
        );
    }

    #[test]
    fn placing_with_an_empty_or_unknown_item_is_refused() {
        let (mut session, mut world) = with_items();
        let out = place(&mut session, &mut world, pos(2, -61, 0), 1, 1);
        assert!(out.broadcast.is_empty());
        assert_eq!(world.block(2, -60, 0), Some(AIR));
        give(&mut session, &mut world, 36, 5);
        let out = place(&mut session, &mut world, pos(2, -61, 0), 1, 2);
        assert!(out.broadcast.is_empty());
        give(&mut session, &mut world, 36, 77);
        let out = feed(
            &mut session,
            &mut world,
            &UseItemOn {
                hand: 1,
                location: pos(2, -61, 0),
                direction: 1,
                cursor: [0.5; 3],
                inside_block: false,
                world_border_hit: false,
                sequence: 3,
            },
        );
        assert!(out.broadcast.is_empty());
    }
}
