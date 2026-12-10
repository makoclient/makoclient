use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use mako_physics_v774::dig::{self, DigBlock, DigState};

use super::drops;
use super::items::{BLOCK_PICKUP_DELAY, ItemDrop, Rng, THROWN_PICKUP_DELAY};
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
use mako_protocol::v774::entities::clientbound::{
    AcknowledgeBlockChange, HurtAnimation, OpenScreen,
};
use mako_protocol::v774::entities::serverbound::{
    CloseContainer, ContainerClick, PlayerAction, PlayerCommand, UseItem, UseItemOn,
};
use mako_protocol::v774::hud::clientbound as hud_cb;
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_protocol::v774::play::{BlockPos, GlobalPos, SpawnInfo};
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::clientbound::{
    ContainerSetContent, ContainerSetSlot, SetCursorItem,
};
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_world_v774::inventory::{
    MENU_CRAFTING, MENU_FURNACE, MENU_GENERIC_9X3, PLAYER_MENU_SLOTS,
};
use mako_world_v774::{
    AIR, BlockRegistry, Dimension, InventoryState, ItemRegistry,
    player_inventory_slot_to_menu_index,
};
use thiserror::Error;

use super::containers::{BlockEntity, CHEST, FURNACE, property, with_property};
use super::crafting::{Crafting, Kind};
use super::recipes::RecipeBook;
use super::registries;
use super::save::SaveTarget;
use super::vitals::{Vitals, VitalsChange};
use super::world::ServerWorld;
use crate::save::GameMode;

mod eating;
mod menus;
mod sleeping;

use eating::Eating;
use sleeping::Sleeping;

const BRAND_CHANNEL: &str = "minecraft:brand";
const MAX_BRAND_CHARS: usize = 256;
const FEATURE_VANILLA: &str = "minecraft:vanilla";
const LEVEL_EVENT_BLOCK_BREAK: i32 = 2001;
const CORE_PACK_NAMESPACE: &str = "minecraft";
const CORE_PACK_ID: &str = "core";
const GAME_VERSION: &str = "1.21.11";
const PREVIOUS_GAME_MODE_NONE: u8 = 255;
const ABILITIES_CREATIVE: i8 = 0x0d;
const ABILITIES_SURVIVAL: i8 = 0;
const GAME_EVENT_WAIT_FOR_CHUNKS: u8 = 13;
const MAX_COORDINATE: f64 = 3.0e7;
const ACTION_START_DESTROY: i32 = 0;
const ACTION_ABORT_DESTROY: i32 = 1;
const ACTION_STOP_DESTROY: i32 = 2;
/// Like vanilla, a STOP is accepted once most of the break time has passed,
/// which leaves room for network jitter.
const MIN_DIG_FRACTION: f32 = 0.7;
const ACTION_DROP_STACK: i32 = 3;
const ACTION_DROP_ITEM: i32 = 4;
const ACTION_RELEASE_USE_ITEM: i32 = 5;
const ACTION_PERFORM_RESPAWN: i32 = 0;
const COMMAND_LEAVE_BED: i32 = 0;
const INPUT_SNEAK: u8 = 0x20;
const HOTBAR_MENU_FIRST: usize = 36;
const MAIN_HAND: i32 = 0;
const EYE_HEIGHT: f64 = 1.62;
const ITEM_HALF_HEIGHT: f64 = 0.125;
const THROW_SPEED: f64 = 0.3;
const THROW_SPREAD: f64 = 0.02;
const THROW_DROP: f64 = 0.3;
const DEATH_SCATTER: f64 = 0.5;
/// Menu slots 0 to 4 are the crafting result and grid, 5 to 45 hold armor,
/// the inventory, the hotbar and the off hand.
const FIRST_DROPPED_MENU_SLOT: usize = 5;
const MAX_EDIT_DISTANCE_SQ: f64 = 8.0 * 8.0;
const STARTING_LOADOUT_SLOTS: usize = 4;
const CREATIVE_LOADOUT_SLOTS: usize = 9;
// Building blocks for the starting hotbar, in this order when the server has them.
const LOADOUT_ITEMS: [&str; 9] = [
    "minecraft:dirt",
    "minecraft:grass_block",
    "minecraft:stone",
    "minecraft:cobblestone",
    "minecraft:oak_planks",
    "minecraft:oak_log",
    "minecraft:glass",
    "minecraft:sand",
    "minecraft:oak_leaves",
];
const STARTING_LOADOUT_COUNT: i32 = 64;
const CRAFTING_TABLE: &str = "crafting_table";
const BED_SUFFIX: &str = "_bed";
const CRAFTING_TITLE: &str = "Crafting";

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

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub brand: String,
    pub dimension: Dimension,
    pub view_distance: i32,
    pub place_state: u32,
    pub item_blocks: HashMap<i32, u32>,
    pub motd: String,
    pub max_players: u32,
    pub game_mode: GameMode,
    pub fall_reset_states: Arc<[u32]>,
    pub items: Arc<ItemRegistry>,
    pub blocks: Arc<BlockRegistry>,
    pub recipes: Arc<RecipeBook>,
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
            game_mode: GameMode::Creative,
            fall_reset_states: Arc::from([]),
            items: Arc::new(ItemRegistry::empty()),
            blocks: Arc::new(BlockRegistry::empty()),
            recipes: Arc::new(RecipeBook::empty()),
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
    /// Items the player's actions put into the world.
    pub drops: Vec<ItemDrop>,
    /// A new time of day the server should apply, after a night's sleep.
    pub time_of_day: Option<i64>,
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
    yaw: f32,
    pitch: f32,
    on_ground: bool,
    center: (i32, i32),
    radius: i32,
    loaded: HashSet<(i32, i32)>,
    next_teleport: i32,
    inventory: InventoryState,
    crafting: Crafting,
    vitals: Vitals,
    last_move: Option<[f64; 3]>,
    online: usize,
    world_age: i64,
    time_of_day: i64,
    ticks: u64,
    digging: Option<(BlockPos, u64)>,
    rng: Rng,
    sneaking: bool,
    eating: Option<Eating>,
    sleeping: Option<Sleeping>,
    bed_spawn: Option<BlockPos>,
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
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
            center: (0, 0),
            radius: 0,
            loaded: HashSet::new(),
            next_teleport: 1,
            inventory: InventoryState::default(),
            crafting: Crafting::default(),
            vitals: Vitals::new(),
            last_move: None,
            online: 0,
            world_age: 0,
            time_of_day: 1000,
            ticks: 0,
            digging: None,
            rng: Rng::new(0),
            sneaking: false,
            eating: None,
            sleeping: None,
            bed_spawn: None,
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

    pub fn entity_id(&self) -> i32 {
        self.entity_id
    }

    pub fn set_time(&mut self, world_age: i64, time_of_day: i64) {
        self.world_age = world_age;
        self.time_of_day = time_of_day;
    }

    pub fn set_entity_id(&mut self, entity_id: i32) {
        self.entity_id = entity_id;
    }

    pub fn position(&self) -> [f64; 3] {
        self.position
    }

    pub fn on_ground(&self) -> bool {
        self.on_ground
    }

    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    pub fn pitch(&self) -> f32 {
        self.pitch
    }

    pub fn vitals(&self) -> Vitals {
        self.vitals
    }

    pub fn inventory(&self) -> &InventoryState {
        &self.inventory
    }

    pub fn loaded_chunks(&self) -> usize {
        self.loaded.len()
    }

    pub fn tick(&mut self, out: &mut Output) -> Result<(), SessionError> {
        self.ticks += 1;
        if self.phase != Phase::Play {
            return Ok(());
        }
        self.tick_sleeping(out)?;
        if self.config.game_mode != GameMode::Survival {
            return Ok(());
        }
        self.tick_eating(out)?;
        let change = self.vitals.tick();
        self.send_vitals_change(change, out)
    }

    /// The per-tick work that needs the world: keeping an open chest or
    /// furnace menu in step with the block, and ending sleep in a bed that
    /// is gone.
    pub fn world_tick(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if self.phase != Phase::Play {
            return Ok(());
        }
        self.sync_menu(world, out)?;
        self.check_bed(world, out)
    }

    /// The block the player respawns next to, set by using a bed.
    pub fn bed_spawn(&self) -> Option<BlockPos> {
        self.bed_spawn
    }

    pub fn handle(
        &mut self,
        payload: &[u8],
        world: &mut ServerWorld,
        save: Option<&SaveTarget>,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let id = packet_id(payload)?;
        match self.phase {
            Phase::Handshake => self.handshake(id, payload),
            Phase::Status => self.status(id, payload, out),
            Phase::Login => self.login(id, payload, out),
            Phase::AwaitLoginAcknowledged => self.login_acknowledged(id, payload, out),
            Phase::Configuration => self.configuration(id, payload, world, save, out),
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
        self.rng = Rng::new(start.uuid as u64 ^ (start.uuid >> 64) as u64);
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
        world: &mut ServerWorld,
        save: Option<&SaveTarget>,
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
                self.enter_play(world, save, out)
            }
            cfg_sb::KeepAlive::ID | cfg_sb::Pong::ID | cfg_sb::ResourcePackResponse::ID => Ok(()),
            _ => Err(self.unexpected(id)),
        }
    }

    fn spawn_info(&self, flat: bool) -> SpawnInfo {
        SpawnInfo {
            dimension_type: 0,
            dimension: registries::OVERWORLD.into(),
            hashed_seed: 0,
            game_mode: self.config.game_mode.id() as i8,
            previous_game_mode: PREVIOUS_GAME_MODE_NONE,
            debug: false,
            flat,
            death: None,
            portal_cooldown: 0,
            sea_level: self.config.dimension.min_y + 63,
        }
    }

    fn restore(&mut self, save: &SaveTarget) {
        let Some(data) = save.load_player(self.uuid) else {
            return;
        };
        if let Some(position) = &data.position {
            self.position = [position.x, position.y, position.z];
            self.yaw = position.yaw;
            self.pitch = position.pitch;
        }
        if self.config.game_mode == GameMode::Survival
            && let Some(vitals) = &data.vitals
        {
            self.vitals = Vitals::from_saved(vitals, data.dead);
        }
        for slot in &data.inventory {
            let Ok(slot_index) = i32::try_from(slot.slot) else {
                continue;
            };
            let Some(menu) = player_inventory_slot_to_menu_index(slot_index) else {
                continue;
            };
            let Some(item) = save.items.index(&slot.stack.item) else {
                continue;
            };
            let Ok(count) = i32::try_from(slot.stack.count) else {
                continue;
            };
            self.inventory.player_slots[menu] = Slot {
                count,
                item_id: i32::from(item),
                added: Vec::new(),
                removed: Vec::new(),
            };
        }
        self.inventory.set_held_slot(data.selected as i32);
        self.bed_spawn = data.spawn.map(|[x, y, z]| BlockPos { x, y, z });
    }

    fn starting_loadout(&mut self) {
        let slots = match self.config.game_mode {
            GameMode::Survival => STARTING_LOADOUT_SLOTS,
            GameMode::Creative => CREATIVE_LOADOUT_SLOTS,
        };
        if self.vitals.dead
            || self
                .inventory
                .player_slots
                .iter()
                .any(|slot| !slot.is_empty())
        {
            return;
        }
        let mut placeable: Vec<i32> = LOADOUT_ITEMS
            .iter()
            .filter_map(|name| self.config.items.index(name))
            .map(i32::from)
            .filter(|id| self.config.item_blocks.contains_key(id))
            .collect();
        if placeable.is_empty() {
            placeable = self.config.item_blocks.keys().copied().collect();
            placeable.sort_unstable();
        }
        for (hotbar, item_id) in placeable.iter().take(slots).enumerate() {
            let max = mako_world_v774::max_stack_size(&self.config.items, *item_id);
            self.inventory.player_slots[HOTBAR_MENU_FIRST + hotbar] = Slot {
                count: max.min(STARTING_LOADOUT_COUNT),
                item_id: *item_id,
                added: Vec::new(),
                removed: Vec::new(),
            };
        }
    }

    fn enter_play(
        &mut self,
        world: &mut ServerWorld,
        save: Option<&SaveTarget>,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let client = i32::from(self.client_view_distance).max(2);
        self.radius = self.config.view_distance.clamp(2, 32).min(client);
        self.position = world.spawn_point();
        if let Some(save) = save {
            self.restore(save);
        }
        self.starting_loadout();
        self.center = (
            (self.position[0].floor() as i32) >> 4,
            (self.position[2].floor() as i32) >> 4,
        );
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
            spawn: self.spawn_info(world.is_flat()),
            enforces_secure_chat: false,
        })?;
        self.spawn_tail(world, out)
    }

    fn spawn_tail(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let spawn = world.spawn_point();
        out.send(&play_cb::PlayerAbilities {
            flags: match self.config.game_mode {
                GameMode::Creative => ABILITIES_CREATIVE,
                GameMode::Survival => ABILITIES_SURVIVAL,
            },
            flying_speed: 0.05,
            walking_speed: 0.1,
        })?;
        if self.config.game_mode == GameMode::Survival {
            self.send_health(out)?;
        }
        self.send_inventory(out)?;
        out.send(&play_cb::SetDefaultSpawnPosition {
            global_pos: GlobalPos {
                dimension: registries::OVERWORLD.into(),
                position: BlockPos {
                    x: spawn[0].floor() as i32,
                    y: spawn[1].floor() as i32,
                    z: spawn[2].floor() as i32,
                }
                .to_packed(),
            },
            yaw: 0.0,
            pitch: 0.0,
        })?;
        out.send(&play_cb::UpdateTime {
            world_age: self.world_age,
            time_of_day: self.time_of_day,
            tick_day_time: true,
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

    fn send_health(&mut self, out: &mut Output) -> Result<(), SessionError> {
        out.send(&play_cb::SetHealth {
            health: self.vitals.health,
            food: self.vitals.food,
            saturation: self.vitals.saturation,
        })
    }

    fn send_inventory(&mut self, out: &mut Output) -> Result<(), SessionError> {
        out.send(&ContainerSetContent {
            container_id: 0,
            state_id: self.inventory.player_state_id,
            items: self.inventory.player_slots.clone(),
            carried_item: self.inventory.cursor.clone(),
        })
    }

    fn send_slot_update(&mut self, menu: usize, out: &mut Output) -> Result<(), SessionError> {
        out.send(&ContainerSetSlot {
            container_id: 0,
            state_id: self.inventory.player_state_id,
            slot: menu as i16,
            item: self.inventory.player_slots[menu].clone(),
        })
    }

    fn send_slot_updates(&mut self, menus: &[usize], out: &mut Output) -> Result<(), SessionError> {
        if menus.is_empty() {
            return Ok(());
        }
        self.inventory.bump_state_id();
        for &menu in menus {
            self.send_slot_update(menu, out)?;
        }
        Ok(())
    }

    fn send_vitals_change(
        &mut self,
        change: VitalsChange,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if change.damaged {
            out.send_all(&HurtAnimation {
                entity_id: self.entity_id,
                yaw: self.yaw,
            })?;
        }
        if change.vitals_changed {
            self.send_health(out)?;
        }
        if change.died {
            self.drop_inventory(out)?;
        }
        Ok(())
    }

    fn perform_respawn(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        self.vitals.respawn();
        self.position = self.respawn_position(world, out)?;
        self.yaw = 0.0;
        self.pitch = 0.0;
        self.center = (
            (self.position[0].floor() as i32) >> 4,
            (self.position[2].floor() as i32) >> 4,
        );
        self.loaded.clear();
        self.last_move = None;
        out.send(&play_cb::Respawn {
            spawn: self.spawn_info(world.is_flat()),
            copy_metadata: 0,
        })?;
        self.spawn_tail(world, out)
    }

    fn send_position(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let teleport_id = self.next_teleport;
        self.next_teleport += 1;
        out.send(&play_cb::SyncPosition {
            teleport_id,
            position: self.position,
            motion: [0.0; 3],
            yaw: self.yaw,
            pitch: self.pitch,
            relative: 0,
        })
    }

    fn stream_chunks(
        &mut self,
        world: &mut ServerWorld,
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

    fn resetting_block(&self, world: &mut ServerWorld, position: [f64; 3]) -> bool {
        if self.config.fall_reset_states.is_empty() {
            return false;
        }
        let x = position[0].floor() as i32;
        let y = position[1].floor() as i32;
        let z = position[2].floor() as i32;
        match world.block(x, y, z) {
            Some(state) => self.config.fall_reset_states.contains(&state),
            None => false,
        }
    }

    fn moved(
        &mut self,
        position: [f64; 3],
        rotation: Option<(f32, f32)>,
        on_ground: bool,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if !position
            .iter()
            .all(|v| v.is_finite() && v.abs() < MAX_COORDINATE)
        {
            return Ok(());
        }
        if let Some((yaw, pitch)) = rotation
            && yaw.is_finite()
            && pitch.is_finite()
        {
            self.yaw = yaw;
            self.pitch = pitch;
        }
        if self.vitals.dead || self.sleeping.is_some() {
            return Ok(());
        }
        if self.config.game_mode == GameMode::Survival {
            if let Some(from) = self.last_move {
                let resets_fall = self.resetting_block(world, position);
                let change = self.vitals.on_move(from, position, on_ground, resets_fall);
                self.send_vitals_change(change, out)?;
            }
            self.last_move = Some(position);
        }
        self.position = position;
        self.on_ground = on_ground;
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
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        match id {
            play_sb::MovePlayerPos::ID => {
                let m = play_sb::MovePlayerPos::decode(payload)?;
                self.moved([m.x, m.y, m.z], None, m.flags & 1 != 0, world, out)
            }
            play_sb::MovePlayerPosRot::ID => {
                let m = play_sb::MovePlayerPosRot::decode(payload)?;
                self.moved(
                    [m.x, m.y, m.z],
                    Some((m.yaw, m.pitch)),
                    m.flags & 1 != 0,
                    world,
                    out,
                )
            }
            play_sb::ClientCommand::ID => {
                let command = play_sb::ClientCommand::decode(payload)?;
                if command.action == ACTION_PERFORM_RESPAWN && self.vitals.dead {
                    self.perform_respawn(world, out)?;
                }
                Ok(())
            }
            PlayerAction::ID => {
                let action = PlayerAction::decode(payload)?;
                if self.vitals.dead {
                    return Ok(());
                }
                self.player_action(&action, world, out)
            }
            SetCreativeModeSlot::ID => {
                let set = SetCreativeModeSlot::decode(payload)?;
                if self.config.game_mode != GameMode::Creative {
                    return Ok(());
                }
                if let Some(menu) = usize::try_from(set.slot)
                    .ok()
                    .filter(|&i| i < PLAYER_MENU_SLOTS)
                {
                    self.inventory.player_slots[menu] = set.item;
                    self.inventory.bump_state_id();
                    self.send_slot_update(menu, out)?;
                }
                Ok(())
            }
            play_sb::SetHeldSlot::ID => {
                let held = play_sb::SetHeldSlot::decode(payload)?;
                if self.inventory.set_held_slot(i32::from(held.slot)) {
                    self.cancel_eating(out)?;
                }
                Ok(())
            }
            play_sb::PlayerInput::ID => {
                let input = play_sb::PlayerInput::decode(payload)?;
                self.sneaking = input.inputs & INPUT_SNEAK != 0;
                Ok(())
            }
            PlayerCommand::ID => {
                let command = PlayerCommand::decode(payload)?;
                if command.action == COMMAND_LEAVE_BED {
                    self.wake_up(false, out)?;
                }
                Ok(())
            }
            UseItem::ID => {
                let action = UseItem::decode(payload)?;
                if self.vitals.dead {
                    return Ok(());
                }
                self.use_held_item(action.hand, out)?;
                out.send(&AcknowledgeBlockChange {
                    sequence: action.sequence,
                })
            }
            ContainerClick::ID => {
                let click = ContainerClick::decode(payload)?;
                if !self.vitals.dead {
                    self.click_container(&click, world, out)?;
                }
                Ok(())
            }
            CloseContainer::ID => {
                let close = CloseContainer::decode(payload)?;
                self.close_container(&close, world, out)
            }
            UseItemOn::ID => {
                let action = UseItemOn::decode(payload)?;
                if self.vitals.dead {
                    return Ok(());
                }
                self.place_block(&action, world, out)
            }
            play_sb::ConfirmTeleport::ID => {
                play_sb::ConfirmTeleport::decode(payload)?;
                self.last_move = None;
                self.vitals.reset_fall();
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
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if world.set_block(pos.x, pos.y, pos.z, state) {
            out.send_all(&play_cb::BlockUpdate {
                location: pos,
                block_state: state as i32,
            })?;
            out.send_all(&world.light_update(pos.x >> 4, pos.z >> 4))?;
        }
        Ok(())
    }

    fn resend_block(
        &mut self,
        pos: BlockPos,
        world: &mut ServerWorld,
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
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        match world.block(pos.x, pos.y, pos.z) {
            Some(state) if state != AIR && self.within_reach(pos) => {
                self.change_block(pos, AIR, world, out)?;
                self.break_bed_half(pos, state, world, out)?;
                self.spill_block_entity(pos, world, out);
                out.send_all(&hud_cb::LevelEvent {
                    event: LEVEL_EVENT_BLOCK_BREAK,
                    location: pos,
                    data: state as i32,
                    global: false,
                })?;
                if self.config.game_mode == GameMode::Survival {
                    self.vitals.broke_block();
                    if self.harvests(state) {
                        self.drop_block_items(state, pos, out);
                    }
                }
            }
            _ => self.resend_block(pos, world, out)?,
        }
        out.send(&AcknowledgeBlockChange { sequence })
    }

    fn player_action(
        &mut self,
        action: &PlayerAction,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let pos = action.location;
        let ack = AcknowledgeBlockChange {
            sequence: action.sequence,
        };
        match (self.config.game_mode, action.status) {
            (GameMode::Creative, ACTION_START_DESTROY) => {
                self.break_block(pos, action.sequence, world, out)
            }
            (GameMode::Survival, ACTION_START_DESTROY) => {
                if self.dig_speed(pos, world) >= 1.0 {
                    self.digging = None;
                    return self.break_block(pos, action.sequence, world, out);
                }
                self.digging = Some((pos, self.ticks));
                out.send(&ack)
            }
            (GameMode::Survival, ACTION_STOP_DESTROY) => match self.digging.take() {
                Some((started, since))
                    if started == pos
                        && (self.ticks - since) as f32 * self.dig_speed(pos, world)
                            >= MIN_DIG_FRACTION =>
                {
                    self.break_block(pos, action.sequence, world, out)
                }
                _ => {
                    self.resend_block(pos, world, out)?;
                    out.send(&ack)
                }
            },
            (GameMode::Survival, ACTION_ABORT_DESTROY) => {
                if self.digging.is_some_and(|(started, _)| started == pos) {
                    self.digging = None;
                }
                out.send(&ack)
            }
            (_, ACTION_RELEASE_USE_ITEM) => self.cancel_eating(out),
            (_, ACTION_DROP_STACK) => self.drop_held(true, out),
            (_, ACTION_DROP_ITEM) => self.drop_held(false, out),
            _ => Ok(()),
        }
    }

    /// Break progress one tick adds to the block at `pos` for this player.
    fn dig_speed(&self, pos: BlockPos, world: &mut ServerWorld) -> f32 {
        let blocks = &self.config.blocks;
        let Some(state) = world.block(pos.x, pos.y, pos.z) else {
            return 0.0;
        };
        let block = match blocks.block_name(state) {
            Some(name) => DigBlock::new(name, None),
            None => DigBlock {
                name: "",
                protocol_id: None,
                hardness: dig::UNKNOWN,
            },
        };
        let eye = [
            self.position[0].floor() as i32,
            (self.position[1] + EYE_HEIGHT).floor() as i32,
            self.position[2].floor() as i32,
        ];
        let eye_in_water = world
            .block(eye[0], eye[1], eye[2])
            .and_then(|state| blocks.short_name(state))
            .is_some_and(|name| matches!(name, "water" | "bubble_column"));
        let held = self.inventory.held_item();
        let tool = if held.is_empty() {
            None
        } else {
            u16::try_from(held.item_id)
                .ok()
                .and_then(|id| self.config.items.item(id))
                .and_then(|item| item.tool.as_ref())
        };
        let state = DigState {
            eye_in_water,
            on_ground: self.on_ground,
            ..DigState::default()
        };
        dig::destroy_progress(tool, &block, None, &state)
    }

    /// Whether breaking `state` with the held item yields drops: blocks that
    /// need a tool (stone, ores) drop nothing when dug by hand.
    fn harvests(&self, state: u32) -> bool {
        let Some(name) = self.config.blocks.block_name(state) else {
            return true;
        };
        let block = DigBlock::new(name, None);
        if !block.hardness.requires_tool {
            return true;
        }
        let held = self.inventory.held_item();
        let tool = (!held.is_empty())
            .then(|| u16::try_from(held.item_id).ok())
            .flatten()
            .and_then(|id| self.config.items.item(id))
            .and_then(|item| item.tool.as_ref());
        dig::tool_is_correct(tool, &block, None)
    }

    /// A broken block's items pop out of its centre with a little random
    /// speed and a short pickup delay.
    fn drop_block_items(&mut self, state: u32, pos: BlockPos, out: &mut Output) {
        let Some(short) = self.config.blocks.short_name(state) else {
            return;
        };
        let Some((name, count)) = drops::harvest_drop(short) else {
            return;
        };
        let Some(item) = self.config.items.index(&name) else {
            return;
        };
        let stack = Slot {
            count,
            item_id: i32::from(item),
            added: Vec::new(),
            removed: Vec::new(),
        };
        self.spill(stack, pos, out);
    }

    fn spill(&mut self, stack: Slot, pos: BlockPos, out: &mut Output) {
        let position = [
            f64::from(pos.x) + 0.5 + self.rng.spread(0.25),
            f64::from(pos.y) + 0.5 - ITEM_HALF_HEIGHT + self.rng.spread(0.25),
            f64::from(pos.z) + 0.5 + self.rng.spread(0.25),
        ];
        let velocity = [self.rng.spread(0.1), 0.2, self.rng.spread(0.1)];
        out.drops.push(ItemDrop {
            stack,
            position,
            velocity,
            pickup_delay: BLOCK_PICKUP_DELAY,
        });
    }

    /// Puts a stack into the world in front of the player, thrown along the
    /// look direction.
    fn throw(&mut self, stack: Slot, out: &mut Output) {
        let (yaw, pitch) = (self.yaw.to_radians(), self.pitch.to_radians());
        let (sin_yaw, cos_yaw) = (f64::from(yaw.sin()), f64::from(yaw.cos()));
        let (sin_pitch, cos_pitch) = (f64::from(pitch.sin()), f64::from(pitch.cos()));
        let velocity = [
            -sin_yaw * cos_pitch * THROW_SPEED + self.rng.spread(THROW_SPREAD),
            -sin_pitch * THROW_SPEED + 0.1 + self.rng.spread(THROW_SPREAD),
            cos_yaw * cos_pitch * THROW_SPEED + self.rng.spread(THROW_SPREAD),
        ];
        out.drops.push(ItemDrop {
            stack,
            position: [
                self.position[0],
                self.position[1] + EYE_HEIGHT - THROW_DROP,
                self.position[2],
            ],
            velocity,
            pickup_delay: THROWN_PICKUP_DELAY,
        });
    }

    fn throw_all(&mut self, stacks: Vec<Slot>, out: &mut Output) {
        for stack in stacks {
            self.throw(stack, out);
        }
    }

    /// Q throws one item of the held stack, Ctrl+Q the whole stack.
    fn drop_held(&mut self, whole: bool, out: &mut Output) -> Result<(), SessionError> {
        let menu = HOTBAR_MENU_FIRST + usize::from(self.inventory.held_slot.min(8));
        let slot = &mut self.inventory.player_slots[menu];
        if slot.is_empty() {
            return Ok(());
        }
        let thrown = if whole || slot.count == 1 {
            std::mem::replace(slot, Slot::empty())
        } else {
            slot.count -= 1;
            Slot {
                count: 1,
                ..slot.clone()
            }
        };
        self.throw(thrown, out);
        self.send_slot_updates(&[menu], out)
    }

    /// Death in survival scatters everything the player carries.
    fn drop_inventory(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let mut stacks = self.crafting.close(&mut self.inventory, &self.config.items);
        for slot in &mut self.inventory.player_slots[FIRST_DROPPED_MENU_SLOT..] {
            if !slot.is_empty() {
                stacks.push(std::mem::replace(slot, Slot::empty()));
            }
        }
        for stack in stacks {
            let angle = self.rng.unit() * std::f64::consts::TAU;
            let speed = self.rng.unit() * DEATH_SCATTER;
            out.drops.push(ItemDrop {
                stack,
                position: [
                    self.position[0],
                    self.position[1] + EYE_HEIGHT - THROW_DROP,
                    self.position[2],
                ],
                velocity: [-angle.sin() * speed, 0.2, angle.cos() * speed],
                pickup_delay: THROWN_PICKUP_DELAY,
            });
        }
        self.inventory.bump_state_id();
        self.send_inventory(out)
    }

    /// Whether the player can pick up items from the ground.
    pub fn can_collect(&self) -> bool {
        self.phase == Phase::Play && !self.vitals.dead
    }

    /// Picks up as much of `stack` as fits and reports the changed slots.
    /// Returns how many items were taken.
    pub fn collect(&mut self, stack: &Slot, out: &mut Output) -> Result<i32, SessionError> {
        if !self.can_collect() {
            return Ok(0);
        }
        let (changed, rest) = self
            .inventory
            .insert_stack(stack.clone(), &self.config.items);
        self.send_slot_updates(&changed, out)?;
        Ok(stack.count - rest.count.max(0))
    }

    fn held_state(&self, hand: i32) -> Option<u32> {
        if self.config.item_blocks.is_empty() {
            return match self.config.game_mode {
                GameMode::Creative => Some(self.config.place_state),
                GameMode::Survival => None,
            };
        }
        if hand != MAIN_HAND {
            return None;
        }
        let held = self.inventory.held_item();
        if held.is_empty() {
            return None;
        }
        self.config.item_blocks.get(&held.item_id).copied()
    }

    fn place_block(
        &mut self,
        action: &UseItemOn,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let ack = AcknowledgeBlockChange {
            sequence: action.sequence,
        };
        let clicked = world.block(action.location.x, action.location.y, action.location.z);
        if let Some(state) = clicked
            && self.within_reach(action.location)
            && self.interacts_with_blocks()
            && self.interact_block(action.location, state, world, out)?
        {
            return out.send(&ack);
        }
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
        let placed = match state {
            Some(state) if free && self.within_reach(target) => {
                self.place_held(state, target, world, out)?
            }
            _ => false,
        };
        if placed {
            self.consume_held(out)?;
        } else {
            self.resend_block(target, world, out)?;
            if state.is_none() {
                self.use_held_item(action.hand, out)?;
            }
        }
        out.send(&ack)
    }

    /// Puts the held block at `target`. Returns whether it was placed.
    fn place_held(
        &mut self,
        state: u32,
        target: BlockPos,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<bool, SessionError> {
        let name = self.config.blocks.short_name(state);
        if name.is_some_and(|name| name.ends_with(BED_SUFFIX)) {
            return self.place_bed(state, target, world, out);
        }
        let entity = name.and_then(BlockEntity::for_block);
        if self.would_enclose_player(target, state) {
            return Ok(false);
        }
        let state = self.oriented(state);
        self.change_block(target, state, world, out)?;
        if let Some(entity) = entity {
            world.entities.insert(target, entity);
        }
        Ok(true)
    }

    /// A bed lies along the player's look direction: the foot goes at
    /// `target` and the head in front of it, and both cells must be free.
    fn place_bed(
        &mut self,
        state: u32,
        target: BlockPos,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<bool, SessionError> {
        let facing = menus::horizontal_facing(self.yaw);
        let Some((dx, dz)) = menus::facing_delta(facing) else {
            return Ok(false);
        };
        let head = BlockPos {
            x: target.x + dx,
            y: target.y,
            z: target.z + dz,
        };
        let blocks = &self.config.blocks;
        let foot_state = with_property(blocks, state, "facing", facing).unwrap_or(state);
        let Some(head_state) = with_property(blocks, foot_state, "part", "head") else {
            return Ok(false);
        };
        let free = world.block(head.x, head.y, head.z) == Some(AIR);
        if !free || !self.within_reach(head) {
            return Ok(false);
        }
        self.change_block(target, foot_state, world, out)?;
        self.change_block(head, head_state, world, out)?;
        Ok(true)
    }

    /// Vanilla refuses a solid block whose cell overlaps the player's
    /// 0.6 x 1.8 box; plants, torches and other see-through blocks may go there.
    fn would_enclose_player(&self, target: BlockPos, state: u32) -> bool {
        use mako_world_v774::BlockRenderClass;
        if !matches!(
            self.config.blocks.render_class(state),
            BlockRenderClass::Opaque | BlockRenderClass::Translucent
        ) {
            return false;
        }
        const HALF_WIDTH: f64 = 0.3;
        const HEIGHT: f64 = 1.8;
        let [x, y, z] = self.position;
        let overlaps =
            |low: f64, high: f64, cell: i32| low < f64::from(cell) + 1.0 && high > f64::from(cell);
        overlaps(x - HALF_WIDTH, x + HALF_WIDTH, target.x)
            && overlaps(y, y + HEIGHT, target.y)
            && overlaps(z - HALF_WIDTH, z + HALF_WIDTH, target.z)
    }

    fn consume_held(&mut self, out: &mut Output) -> Result<(), SessionError> {
        if self.config.game_mode != GameMode::Survival || self.config.item_blocks.is_empty() {
            return Ok(());
        }
        let menu = HOTBAR_MENU_FIRST + usize::from(self.inventory.held_slot.min(8));
        let slot = &mut self.inventory.player_slots[menu];
        if slot.is_empty() {
            return Ok(());
        }
        slot.count -= 1;
        if slot.count <= 0 {
            *slot = Slot::empty();
        }
        self.send_slot_updates(&[menu], out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::crafting::{MODE_PICKUP, MODE_QUICK_MOVE};
    use super::*;
    use mako_protocol::v774::chunk::ChunkData;
    use mako_world_v774::World;
    use mako_world_v774::inventory::{CLICK_LEFT, CLICK_RIGHT};

    use crate::v774::world::FlatBlocks;

    const UUID: u128 = 0x1111_2222_3333_4444_5555_6666_7777_8888;

    fn world() -> ServerWorld {
        ServerWorld::flat(Dimension::OVERWORLD, FlatBlocks::default())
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

    fn feed(session: &mut Session, world: &mut ServerWorld, packet: &impl Packet) -> Output {
        let mut out = Output::default();
        session
            .handle(&packet.encode().unwrap(), world, None, &mut out)
            .unwrap();
        out
    }

    fn ids(out: &Output) -> Vec<i32> {
        out.own.iter().map(|p| packet_id(p).unwrap()).collect()
    }

    fn start(session: &mut Session, world: &mut ServerWorld) -> Output {
        let mut out = Output::default();
        session
            .handle(&handshake(774, NextState::Login), world, None, &mut out)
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

    fn join(session: &mut Session, world: &mut ServerWorld) -> Output {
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
                None,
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
            .handle(
                &handshake(47, NextState::Status),
                &mut world,
                None,
                &mut out,
            )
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
                None,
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
                cfg_cb::RegistryData::ID,
                cfg_cb::UpdateTags::ID,
                cfg_cb::FinishConfiguration::ID
            ]
        );
        let dimension = cfg_cb::RegistryData::decode(&out.own[0]).unwrap();
        assert_eq!(dimension.registry.id, registries::REGISTRY_DIMENSION_TYPE);
        let entities = cfg_cb::RegistryData::decode(&out.own[2]).unwrap();
        assert_eq!(entities.registry.id, registries::REGISTRY_ENTITY_TYPE);
        assert_eq!(entities.registry.entries[0].id, registries::PLAYER);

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
            .handle(&[0x7e, 1, 2, 3], &mut world, None, &mut out)
            .unwrap();
        assert!(out.own.is_empty());
    }

    fn pos(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos { x, y, z }
    }

    fn action(
        session: &mut Session,
        world: &mut ServerWorld,
        status: i32,
        at: BlockPos,
        sequence: i32,
    ) -> Output {
        feed(
            session,
            world,
            &PlayerAction {
                status,
                location: at,
                face: 1,
                sequence,
            },
        )
    }

    fn dig(session: &mut Session, world: &mut ServerWorld, at: BlockPos, sequence: i32) -> Output {
        action(session, world, ACTION_START_DESTROY, at, sequence)
    }

    fn ticks(session: &mut Session, count: u32) {
        for _ in 0..count {
            session.tick(&mut Output::default()).unwrap();
        }
    }

    fn mine(session: &mut Session, world: &mut ServerWorld, at: BlockPos, sequence: i32) -> Output {
        dig(session, world, at, sequence);
        ticks(session, 200);
        action(session, world, ACTION_STOP_DESTROY, at, sequence)
    }

    fn place(
        session: &mut Session,
        world: &mut ServerWorld,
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
        assert_eq!(out.broadcast.len(), 3);
        let update = play_cb::BlockUpdate::decode(&out.broadcast[0]).unwrap();
        assert_eq!(update.location, pos(1, -61, 0));
        assert_eq!(update.block_state, 0);
        let light = play_cb::UpdateLight::decode(&out.broadcast[1]).unwrap();
        assert_eq!((light.chunk_x, light.chunk_z), (0, 0));
        let effect = hud_cb::LevelEvent::decode(&out.broadcast[2]).unwrap();
        assert_eq!(effect.event, LEVEL_EVENT_BLOCK_BREAK);
        assert_eq!(effect.location, pos(1, -61, 0));
        assert_eq!(effect.data, FlatBlocks::default().grass as i32);
        assert!(!effect.global);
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
        assert_eq!(out.broadcast.len(), 2);
        assert_eq!(
            packet_id(&out.broadcast[1]).unwrap(),
            play_cb::UpdateLight::ID
        );
    }

    #[test]
    fn a_block_is_not_placed_inside_the_player() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let [x, y, z] = session.position;
        let feet = pos(x.floor() as i32, y.floor() as i32, z.floor() as i32);
        let below = pos(feet.x, feet.y - 1, feet.z);
        let out = place(&mut session, &mut world, below, 1, 12);
        assert!(out.broadcast.is_empty(), "no block appears at the feet");
        assert_eq!(world.block(feet.x, feet.y, feet.z), Some(AIR));
        let out = place(
            &mut session,
            &mut world,
            pos(feet.x + 2, feet.y - 1, feet.z),
            1,
            13,
        );
        assert!(!out.broadcast.is_empty(), "two blocks away is fine");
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

    fn with_items() -> (Session, ServerWorld) {
        let mut config = ServerConfig::default();
        config.item_blocks.insert(77, 1234);
        let mut session = Session::new(config);
        let mut world = world();
        join(&mut session, &mut world);
        (session, world)
    }

    fn give(session: &mut Session, world: &mut ServerWorld, slot: i16, item_id: i32) {
        feed(
            session,
            world,
            &SetCreativeModeSlot {
                slot,
                item: Slot {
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

    fn survival() -> (Session, ServerWorld, Output) {
        let config = ServerConfig {
            game_mode: GameMode::Survival,
            ..Default::default()
        };
        let mut session = Session::new(config);
        let mut world = world();
        let out = join(&mut session, &mut world);
        (session, world, out)
    }

    fn move_to(
        session: &mut Session,
        world: &mut ServerWorld,
        x: f64,
        y: f64,
        z: f64,
        flags: u8,
    ) -> Output {
        feed(session, world, &play_sb::MovePlayerPos { x, y, z, flags })
    }

    #[test]
    fn survival_play_entry_sends_health_and_survival_abilities() {
        let (session, _, out) = survival();
        let login = play_cb::Login::decode(&out.own[0]).unwrap();
        assert_eq!(login.spawn.game_mode, 0);
        let abilities = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == play_cb::PlayerAbilities::ID)
            .unwrap();
        assert_eq!(
            play_cb::PlayerAbilities::decode(abilities).unwrap().flags,
            0
        );
        let health = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == play_cb::SetHealth::ID)
            .unwrap();
        let health = play_cb::SetHealth::decode(health).unwrap();
        assert_eq!(health.health, 20.0);
        assert_eq!(health.food, 20);
        assert_eq!(health.saturation, 5.0);
        assert!(ids(&out).contains(&play_cb::ChunkBatchStart::ID));
        assert_eq!(session.loaded_chunks(), 17 * 17);
    }

    #[test]
    fn creative_play_entry_sends_no_health_and_creative_abilities() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        let out = join(&mut session, &mut world);
        let ids = ids(&out);
        assert!(ids.iter().all(|&i| i != play_cb::SetHealth::ID));
        let abilities = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == play_cb::PlayerAbilities::ID)
            .unwrap();
        assert_eq!(
            play_cb::PlayerAbilities::decode(abilities).unwrap().flags,
            ABILITIES_CREATIVE
        );
    }

    #[test]
    fn falling_in_survival_damages_and_reports() {
        let (mut session, mut world, _) = survival();
        move_to(&mut session, &mut world, 0.5, -50.0, 0.5, 0);
        for step in 1..=10 {
            move_to(
                &mut session,
                &mut world,
                0.5,
                -50.0 - f64::from(step),
                0.5,
                0,
            );
        }
        let out = move_to(&mut session, &mut world, 0.5, -60.0, 0.5, 1);
        let health = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == play_cb::SetHealth::ID)
            .unwrap();
        assert_eq!(play_cb::SetHealth::decode(health).unwrap().health, 13.0);
        let hurt = out
            .broadcast
            .iter()
            .find(|p| packet_id(p).unwrap() == HurtAnimation::ID)
            .unwrap();
        assert_eq!(HurtAnimation::decode(hurt).unwrap().entity_id, 1);
        assert!((session.vitals().fall_distance - 0.0).abs() < 1.0e-6);
    }

    #[test]
    fn short_falls_in_survival_are_free() {
        let (mut session, mut world, _) = survival();
        move_to(&mut session, &mut world, 0.5, -57.0, 0.5, 0);
        for step in 1..=3 {
            move_to(
                &mut session,
                &mut world,
                0.5,
                -57.0 - f64::from(step),
                0.5,
                0,
            );
        }
        let out = move_to(&mut session, &mut world, 0.5, -60.0, 0.5, 1);
        assert!(out.own.is_empty());
        assert!(out.broadcast.is_empty());
        assert_eq!(session.vitals().health, 20.0);
    }

    #[test]
    fn creative_falls_never_damage() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        move_to(&mut session, &mut world, 0.5, -30.0, 0.5, 0);
        for step in 1..=20 {
            move_to(
                &mut session,
                &mut world,
                0.5,
                -30.0 - f64::from(step) * 1.5,
                0.5,
                0,
            );
        }
        let out = move_to(&mut session, &mut world, 0.5, -60.0, 0.5, 1);
        assert!(out.own.is_empty());
        assert_eq!(session.vitals().health, 20.0);
    }

    fn fatal_fall(session: &mut Session, world: &mut ServerWorld) -> Output {
        move_to(session, world, 0.5, -30.0, 0.5, 0);
        for step in 1..=20 {
            move_to(session, world, 0.5, -30.0 - f64::from(step) * 1.5, 0.5, 0);
        }
        move_to(session, world, 0.5, -60.0, 0.5, 1)
    }

    #[test]
    fn death_keeps_the_player_dead_until_respawn() {
        let (mut session, mut world, _) = survival();
        let out = fatal_fall(&mut session, &mut world);
        let health = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == play_cb::SetHealth::ID)
            .unwrap();
        assert_eq!(play_cb::SetHealth::decode(health).unwrap().health, 0.0);
        assert!(session.vitals().dead);

        let out = dig(&mut session, &mut world, pos(1, -61, 0), 5);
        assert!(out.own.is_empty());
        assert!(out.broadcast.is_empty());
        assert_ne!(world.block(1, -61, 0), Some(AIR));
        let out = move_to(&mut session, &mut world, 3.5, -60.0, 3.5, 1);
        assert!(out.own.is_empty());
        assert_eq!(session.position(), [0.5, -60.0, 0.5]);
        assert!(session.vitals().dead);

        let out = feed(
            &mut session,
            &mut world,
            &play_sb::ClientCommand { action: 0 },
        );
        let ids = ids(&out);
        assert_eq!(ids[0], play_cb::Respawn::ID);
        let respawn = play_cb::Respawn::decode(&out.own[0]).unwrap();
        assert_eq!(respawn.spawn.game_mode, 0);
        assert_eq!(respawn.copy_metadata, 0);
        assert!(ids.contains(&play_cb::PlayerAbilities::ID));
        assert!(ids.contains(&play_cb::ChunkBatchStart::ID));
        let health = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == play_cb::SetHealth::ID)
            .unwrap();
        let health = play_cb::SetHealth::decode(health).unwrap();
        assert_eq!(health.health, 20.0);
        assert_eq!(health.food, 20);
        let sync = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == play_cb::SyncPosition::ID)
            .unwrap();
        assert_eq!(
            play_cb::SyncPosition::decode(sync).unwrap().position,
            [0.5, -60.0, 0.5]
        );
        assert!(!session.vitals().dead);
        assert_eq!(session.position(), [0.5, -60.0, 0.5]);
        assert_eq!(session.loaded_chunks(), 17 * 17);

        let out = feed(
            &mut session,
            &mut world,
            &play_sb::ClientCommand { action: 0 },
        );
        assert!(
            out.own.is_empty(),
            "a second respawn while alive is ignored"
        );
    }

    #[test]
    fn teleports_reset_the_fall_baseline() {
        let (mut session, mut world, _) = survival();
        move_to(&mut session, &mut world, 0.5, -30.0, 0.5, 0);
        move_to(&mut session, &mut world, 0.5, -40.0, 0.5, 0);
        feed(
            &mut session,
            &mut world,
            &play_sb::ConfirmTeleport { teleport_id: 1 },
        );
        let out = move_to(&mut session, &mut world, 0.5, -60.0, 0.5, 1);
        assert!(out.own.is_empty());
        assert_eq!(session.vitals().health, 20.0);
        assert_eq!(session.vitals().fall_distance, 0.0);
    }

    #[test]
    fn sprinting_drains_hunger_in_survival() {
        let (mut session, mut world, _) = survival();
        for step in 0..200 {
            let x = 0.5 + f64::from(step) * 0.28;
            move_to(&mut session, &mut world, x, -60.0, 0.5, 1);
        }
        assert!(session.vitals().exhaustion > 4.0);
        let mut out = Output::default();
        session.tick(&mut out).unwrap();
        let health = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == play_cb::SetHealth::ID)
            .unwrap();
        assert!(play_cb::SetHealth::decode(health).unwrap().saturation < 5.0);
    }

    #[test]
    fn starvation_ticks_emit_health_updates() {
        let (mut session, _, _) = survival();
        session.vitals.food = 0;
        session.vitals.saturation = 0.0;
        session.vitals.health = 3.0;
        let mut hit = None;
        for _ in 0..80 {
            let mut out = Output::default();
            session.tick(&mut out).unwrap();
            if let Some(p) = out
                .own
                .iter()
                .find(|p| packet_id(p).unwrap() == play_cb::SetHealth::ID)
            {
                hit = Some(play_cb::SetHealth::decode(p).unwrap().health);
            }
            if hit.is_some() {
                break;
            }
        }
        assert_eq!(hit, Some(2.0));
    }

    #[test]
    fn tick_vitals_is_a_no_op_in_creative_and_before_play() {
        let mut session = Session::new(ServerConfig::default());
        let mut out = Output::default();
        session.tick(&mut out).unwrap();
        assert!(out.own.is_empty());
        let mut world = world();
        join(&mut session, &mut world);
        session.tick(&mut out).unwrap();
        assert!(out.own.is_empty());
    }

    const TEST_BLOCKS_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
        "minecraft:dirt": {"states": [{"id": 10, "default": true}]},
        "minecraft:bedrock": {"states": [{"id": 85, "default": true}]},
        "minecraft:short_grass": {"states": [{"id": 86, "default": true}]}
    }"#;

    const TEST_ITEMS_REPORT: &[u8] =
        br#"{"minecraft:dirt": {}, "minecraft:grass_block": {}, "minecraft:stone": {}}"#;

    fn survival_with_items() -> (Session, ServerWorld, Output) {
        let items = ItemRegistry::from_items_report(TEST_ITEMS_REPORT).unwrap();
        let blocks = BlockRegistry::from_blocks_report(TEST_BLOCKS_REPORT).unwrap();
        let config = ServerConfig {
            game_mode: GameMode::Survival,
            item_blocks: registries::item_blocks(&items, &blocks),
            items: Arc::new(items),
            blocks: Arc::new(blocks),
            ..Default::default()
        };
        let mut session = Session::new(config);
        let mut world = world();
        let out = join(&mut session, &mut world);
        (session, world, out)
    }

    fn inventory_content(out: &Output) -> ContainerSetContent {
        let payload = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == ContainerSetContent::ID)
            .unwrap();
        ContainerSetContent::decode(payload).unwrap()
    }

    fn slot_updates(out: &Output) -> Vec<ContainerSetSlot> {
        out.own
            .iter()
            .filter(|p| packet_id(p).unwrap() == ContainerSetSlot::ID)
            .map(|p| ContainerSetSlot::decode(p).unwrap())
            .collect()
    }

    #[test]
    fn survival_play_entry_sends_the_starting_loadout() {
        let (session, _, out) = survival_with_items();
        let content = inventory_content(&out);
        assert_eq!(content.container_id, 0);
        assert_eq!(content.items.len(), PLAYER_MENU_SLOTS);
        let hotbar = &content.items[HOTBAR_MENU_FIRST..HOTBAR_MENU_FIRST + 3];
        assert_eq!(
            hotbar
                .iter()
                .map(|s| (s.item_id, s.count))
                .collect::<Vec<_>>(),
            vec![(0, 64), (1, 64), (2, 64)],
            "dirt, grass blocks and stone fill the first hotbar slots"
        );
        assert!(
            content
                .items
                .iter()
                .enumerate()
                .all(
                    |(i, s)| (HOTBAR_MENU_FIRST..HOTBAR_MENU_FIRST + 3).contains(&i)
                        || s.is_empty()
                )
        );
        assert!(content.carried_item.is_empty());
        assert_eq!(session.inventory().player_state_id, content.state_id);
    }

    #[test]
    fn placing_decrements_the_held_stack_and_reports_it() {
        let (mut session, mut world, _) = survival_with_items();
        let out = place(&mut session, &mut world, pos(2, -61, 0), 1, 1);
        assert_eq!(
            world.block(2, -60, 0),
            Some(10),
            "the held dirt becomes a block"
        );
        let updates = slot_updates(&out);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].slot, 36);
        assert_eq!(updates[0].item.count, 63);
        assert_eq!(updates[0].state_id, 1);
        assert_eq!(
            AcknowledgeBlockChange::decode(out.own.last().unwrap())
                .unwrap()
                .sequence,
            1
        );

        session.inventory.player_slots[36] = Slot {
            count: 1,
            item_id: 0,
            ..Default::default()
        };
        let out = place(&mut session, &mut world, pos(3, -61, 0), 1, 2);
        assert_eq!(world.block(3, -60, 0), Some(10));
        let updates = slot_updates(&out);
        assert_eq!(updates.len(), 1);
        assert!(
            updates[0].item.is_empty(),
            "the last piece empties the slot"
        );
        assert_eq!(session.inventory().player_slots[36].count, 0);

        let out = place(&mut session, &mut world, pos(4, -61, 0), 1, 3);
        assert!(out.broadcast.is_empty(), "an empty hand cannot place");
        assert_eq!(world.block(4, -60, 0), Some(AIR));
    }

    fn standing_survivor() -> (Session, ServerWorld) {
        let (mut session, mut world, _) = survival_with_items();
        move_to(&mut session, &mut world, 0.5, -60.0, 0.5, 1);
        assert!(session.on_ground());
        (session, world)
    }

    #[test]
    fn survival_stop_breaks_only_after_most_of_the_break_time() {
        let (mut session, mut world) = standing_survivor();
        let grass = world.block(1, -61, 0);
        let out = dig(&mut session, &mut world, pos(1, -61, 0), 1);
        assert_eq!(
            world.block(1, -61, 0),
            grass,
            "grass takes 18 ticks by hand"
        );
        assert_eq!(ids(&out), [AcknowledgeBlockChange::ID]);
        ticks(&mut session, 12);
        let out = action(
            &mut session,
            &mut world,
            ACTION_STOP_DESTROY,
            pos(1, -61, 0),
            2,
        );
        assert_eq!(world.block(1, -61, 0), grass, "12 of 18 ticks is too early");
        assert_eq!(
            ids(&out),
            [play_cb::BlockUpdate::ID, AcknowledgeBlockChange::ID]
        );
        assert_eq!(
            AcknowledgeBlockChange::decode(&out.own[1])
                .unwrap()
                .sequence,
            2
        );

        dig(&mut session, &mut world, pos(1, -61, 0), 3);
        ticks(&mut session, 13);
        let out = action(
            &mut session,
            &mut world,
            ACTION_STOP_DESTROY,
            pos(1, -61, 0),
            4,
        );
        assert_eq!(world.block(1, -61, 0), Some(AIR));
        assert_eq!(out.broadcast.len(), 3, "block, light and break effect");
        assert!(slot_updates(&out).is_empty());
        assert_eq!(out.drops.len(), 1, "the grass drops a dirt item");
    }

    #[test]
    fn survival_stop_needs_the_started_block_and_abort_clears_it() {
        let (mut session, mut world) = standing_survivor();
        dig(&mut session, &mut world, pos(1, -61, 0), 1);
        ticks(&mut session, 30);
        action(
            &mut session,
            &mut world,
            ACTION_STOP_DESTROY,
            pos(2, -61, 0),
            2,
        );
        assert_ne!(world.block(2, -61, 0), Some(AIR), "never started");

        dig(&mut session, &mut world, pos(1, -61, 0), 3);
        ticks(&mut session, 10);
        let out = action(
            &mut session,
            &mut world,
            ACTION_ABORT_DESTROY,
            pos(1, -61, 0),
            4,
        );
        assert_eq!(ids(&out), [AcknowledgeBlockChange::ID]);
        ticks(&mut session, 30);
        action(
            &mut session,
            &mut world,
            ACTION_STOP_DESTROY,
            pos(1, -61, 0),
            5,
        );
        assert_ne!(world.block(1, -61, 0), Some(AIR), "the dig was aborted");
    }

    #[test]
    fn survival_breaks_plants_on_start_and_never_bedrock() {
        let (mut session, mut world) = standing_survivor();
        world.set_block(1, -60, 0, 86);
        let out = dig(&mut session, &mut world, pos(1, -60, 0), 1);
        assert_eq!(world.block(1, -60, 0), Some(AIR));
        assert_eq!(out.broadcast.len(), 3);

        world.set_block(1, -61, 0, 85);
        mine(&mut session, &mut world, pos(1, -61, 0), 2);
        assert_eq!(world.block(1, -61, 0), Some(85));
    }

    fn pick_up(session: &mut Session, drop: &ItemDrop) -> (i32, Output) {
        let mut out = Output::default();
        let taken = session.collect(&drop.stack, &mut out).unwrap();
        (taken, out)
    }

    #[test]
    fn breaking_drops_an_item_that_a_pickup_puts_in_the_inventory() {
        let (mut session, mut world, _) = survival_with_items();
        let out = mine(&mut session, &mut world, pos(1, -61, 0), 7);
        assert_eq!(world.block(1, -61, 0), Some(AIR));
        assert!(
            slot_updates(&out).is_empty(),
            "nothing goes straight into the inventory"
        );
        assert_eq!(out.drops.len(), 1);
        let drop = &out.drops[0];
        assert_eq!(drop.stack.item_id, 0, "grass blocks drop dirt");
        assert_eq!(drop.stack.count, 1);
        assert_eq!(drop.pickup_delay, 10);
        assert!((drop.position[0] - 1.5).abs() <= 0.25);
        assert!((drop.position[2] - 0.5).abs() <= 0.25);
        assert!((drop.position[1] - (-61.0 + 0.5 - 0.125)).abs() <= 0.25);
        assert_eq!(drop.velocity[1], 0.2);
        assert!(drop.velocity[0].abs() <= 0.1 && drop.velocity[2].abs() <= 0.1);

        let (taken, picked) = pick_up(&mut session, drop);
        assert_eq!(taken, 1);
        let updates = slot_updates(&picked);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].slot, 39, "the first free hotbar slot");
        assert_eq!(updates[0].item.item_id, 0);
        assert_eq!(updates[0].item.count, 1);

        let out = mine(&mut session, &mut world, pos(2, -61, 0), 8);
        let (_, picked) = pick_up(&mut session, &out.drops[0]);
        assert_eq!(slot_updates(&picked)[0].item.count, 2);

        session.inventory.player_slots[39] = Slot {
            count: 64,
            item_id: 1,
            ..Default::default()
        };
        let out = mine(&mut session, &mut world, pos(3, -61, 0), 9);
        let (_, picked) = pick_up(&mut session, &out.drops[0]);
        let updates = slot_updates(&picked);
        assert_eq!(updates.len(), 1);
        assert_eq!(
            updates[0].slot, 40,
            "full stacks overflow into the next free slot"
        );
        assert_eq!(updates[0].item.count, 1);
    }

    #[test]
    fn a_full_inventory_takes_nothing_and_a_partial_one_takes_what_fits() {
        let (mut session, _, _) = survival_with_items();
        for slot in &mut session.inventory.player_slots[9..45] {
            *slot = stack(1, 64);
        }
        session.inventory.player_slots[10] = stack(0, 62);
        let drop = ItemDrop {
            stack: stack(0, 5),
            position: [0.5, -60.0, 0.5],
            velocity: [0.0; 3],
            pickup_delay: 0,
        };
        let (taken, out) = pick_up(&mut session, &drop);
        assert_eq!(taken, 2, "only two fit onto the dirt stack");
        assert_eq!(slot_updates(&out).len(), 1);
        let (taken, out) = pick_up(&mut session, &drop);
        assert_eq!(taken, 0);
        assert!(out.own.is_empty());
    }

    #[test]
    fn q_throws_one_item_and_ctrl_q_the_whole_stack() {
        let (mut session, mut world, _) = survival_with_items();
        session.yaw = 90.0;
        let held = session.inventory.player_slots[36].clone();
        assert_eq!(held.count, 64);
        let out = action(&mut session, &mut world, ACTION_DROP_ITEM, pos(0, 0, 0), 0);
        assert_eq!(out.drops.len(), 1);
        let drop = &out.drops[0];
        assert_eq!(drop.stack.count, 1);
        assert_eq!(drop.stack.item_id, held.item_id);
        assert_eq!(drop.pickup_delay, 40);
        assert!(
            (drop.velocity[0] + 0.3).abs() <= 0.02,
            "{:?}",
            drop.velocity
        );
        assert!(drop.velocity[2].abs() <= 0.02);
        assert!((drop.velocity[1] - 0.1).abs() <= 0.02);
        let [x, y, z] = session.position();
        assert_eq!(drop.position, [x, y + 1.62 - 0.3, z]);
        assert_eq!(session.inventory.player_slots[36].count, 63);
        let updates = slot_updates(&out);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].slot, 36);
        assert_eq!(updates[0].item.count, 63);

        let out = action(&mut session, &mut world, ACTION_DROP_STACK, pos(0, 0, 0), 0);
        assert_eq!(out.drops[0].stack.count, 63);
        assert!(session.inventory.player_slots[36].is_empty());
        assert!(slot_updates(&out)[0].item.is_empty());

        let out = action(&mut session, &mut world, ACTION_DROP_ITEM, pos(0, 0, 0), 0);
        assert!(out.drops.is_empty(), "an empty hand drops nothing");
        assert!(out.own.is_empty());
    }

    #[test]
    fn a_creative_player_can_throw_items_too() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        session.inventory.player_slots[36] = stack(1, 3);
        let out = action(&mut session, &mut world, ACTION_DROP_STACK, pos(0, 0, 0), 0);
        assert_eq!(out.drops.len(), 1);
    }

    #[test]
    fn closing_a_menu_with_no_room_throws_the_rest() {
        let (mut session, mut world) = crafting_session();
        let log = item(&session, "minecraft:oak_log");
        let planks = item(&session, "minecraft:oak_planks");
        for slot in &mut session.inventory.player_slots[9..45] {
            *slot = stack(planks, 64);
        }
        session.inventory.player_slots[2] = stack(log, 5);
        let out = feed(
            &mut session,
            &mut world,
            &CloseContainer { container_id: 0 },
        );
        assert_eq!(out.drops.len(), 1);
        assert_eq!(out.drops[0].stack, stack(log, 5));
        assert_eq!(out.drops[0].pickup_delay, 40);
        assert!(session.inventory().player_slots[2].is_empty());
        assert_eq!(total(&session, log), 0);
    }

    #[test]
    fn dying_drops_the_whole_inventory_and_empties_it() {
        let (mut session, mut world, _) = survival();
        session.inventory.player_slots[36] = stack(1, 10);
        session.inventory.player_slots[20] = stack(2, 3);
        session.inventory.player_slots[3] = stack(4, 2);
        session.inventory.player_slots[45] = stack(5, 1);
        session.inventory.cursor = stack(6, 7);
        let mut drops = Vec::new();
        let mut content = None;
        move_to(&mut session, &mut world, 0.5, -30.0, 0.5, 0);
        for step in 1..=21 {
            let y = if step == 21 {
                -60.0
            } else {
                -30.0 - f64::from(step) * 1.5
            };
            let flags = u8::from(step == 21);
            let out = move_to(&mut session, &mut world, 0.5, y, 0.5, flags);
            if out
                .own
                .iter()
                .any(|p| packet_id(p).unwrap() == ContainerSetContent::ID)
            {
                content = Some(inventory_content(&out));
            }
            drops.extend(out.drops);
        }
        assert!(session.vitals().dead);
        let content = content.expect("the client is told the inventory is empty");
        let mut thrown: Vec<(i32, i32)> = drops
            .iter()
            .map(|drop| (drop.stack.item_id, drop.stack.count))
            .collect();
        thrown.sort_unstable();
        assert_eq!(thrown, vec![(1, 10), (2, 3), (4, 2), (5, 1), (6, 7)]);
        assert!(drops.iter().all(|drop| drop.pickup_delay == 40));
        assert!(drops.iter().all(|drop| drop.velocity[1] == 0.2));
        assert!(session.inventory.player_slots.iter().all(Slot::is_empty));
        assert!(session.inventory.cursor.is_empty());
        assert!(content.items.iter().all(Slot::is_empty));
        assert!(content.carried_item.is_empty());
    }

    #[test]
    fn container_clicks_move_stacks_and_validate_state() {
        let (mut session, mut world, _) = survival_with_items();
        let click = ContainerClick {
            container_id: 0,
            state_id: 0,
            slot: 36,
            button: CLICK_RIGHT,
            mode: MODE_PICKUP,
            changed_slots: Vec::new(),
            cursor: None,
        };
        let out = feed(&mut session, &mut world, &click);
        let updates = slot_updates(&out);
        assert_eq!(updates.len(), 1);
        assert_eq!(
            updates[0].item.count, 32,
            "right click keeps the floor half"
        );
        assert_eq!(updates[0].state_id, 1);
        let cursor = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == SetCursorItem::ID)
            .unwrap();
        assert_eq!(SetCursorItem::decode(cursor).unwrap().item.count, 32);

        let out = feed(
            &mut session,
            &mut world,
            &ContainerClick {
                state_id: 0,
                ..click.clone()
            },
        );
        assert!(
            slot_updates(&out).is_empty(),
            "a stale state id is not applied"
        );
        inventory_content(&out);

        let out = feed(
            &mut session,
            &mut world,
            &ContainerClick {
                state_id: 1,
                button: CLICK_LEFT,
                ..click.clone()
            },
        );
        let updates = slot_updates(&out);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].item.count, 64, "the halves merge back");
        assert!(session.inventory().cursor.is_empty());

        let out = feed(
            &mut session,
            &mut world,
            &ContainerClick {
                state_id: 2,
                slot: 40,
                ..click.clone()
            },
        );
        assert!(out.own.is_empty(), "clicking an empty slot changes nothing");

        let out = feed(
            &mut session,
            &mut world,
            &ContainerClick {
                state_id: 2,
                slot: 4,
                ..click.clone()
            },
        );
        assert!(
            out.own.is_empty(),
            "an empty grid slot has nothing to click"
        );

        let out = feed(
            &mut session,
            &mut world,
            &ContainerClick {
                state_id: 2,
                container_id: 3,
                ..click.clone()
            },
        );
        assert!(out.own.is_empty(), "unknown containers are ignored");

        let out = feed(
            &mut session,
            &mut world,
            &ContainerClick {
                state_id: 2,
                mode: 4,
                ..click.clone()
            },
        );
        assert!(out.own.is_empty(), "unsupported click modes are ignored");
    }

    #[test]
    fn creative_placement_never_consumes() {
        let (mut session, mut world) = with_items();
        give(&mut session, &mut world, 38, 77);
        feed(&mut session, &mut world, &play_sb::SetHeldSlot { slot: 2 });
        place(&mut session, &mut world, pos(2, -61, 0), 1, 1);
        assert_eq!(session.inventory().player_slots[38].count, 1);
    }

    #[test]
    fn survival_players_cannot_set_creative_slots() {
        let (mut session, mut world, _) = survival_with_items();
        let before = session.inventory().player_slots[40].clone();
        feed(
            &mut session,
            &mut world,
            &SetCreativeModeSlot {
                slot: 40,
                item: Slot {
                    count: 64,
                    item_id: 2,
                    ..Default::default()
                },
            },
        );
        assert_eq!(session.inventory().player_slots[40], before);
    }

    #[test]
    fn placing_with_an_empty_or_unknown_item_is_refused() {
        let (mut session, mut world) = with_items();
        feed(
            &mut session,
            &mut world,
            &SetCreativeModeSlot {
                slot: 36,
                item: Slot::default(),
            },
        );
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

    const CRAFT_ITEMS: &[u8] = br#"{
        "minecraft:crafting_table": {}, "minecraft:oak_log": {},
        "minecraft:oak_planks": {}, "minecraft:stick": {}
    }"#;
    const CRAFT_BLOCKS: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:crafting_table": {"states": [{"id": 200, "default": true}]}
    }"#;
    const CRAFT_RECIPES: [&str; 3] = [
        r#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:oak_log"],"result":{"id":"minecraft:oak_planks","count":4}}"#,
        r###"{"type":"minecraft:crafting_shaped","key":{"#":"minecraft:oak_planks"},"pattern":["##","##"],"result":{"id":"minecraft:crafting_table"}}"###,
        r###"{"type":"minecraft:crafting_shaped","key":{"#":"minecraft:oak_planks"},"pattern":["#","#"],"result":{"id":"minecraft:stick","count":4}}"###,
    ];
    const TABLE_BLOCK: u32 = 200;
    const MENU_CRAFTING_TYPE: i32 = 12;

    fn crafting_session() -> (Session, ServerWorld) {
        let items = ItemRegistry::from_items_report(CRAFT_ITEMS).unwrap();
        let blocks = BlockRegistry::from_blocks_report(CRAFT_BLOCKS).unwrap();
        let files: Vec<Vec<u8>> = CRAFT_RECIPES
            .iter()
            .map(|recipe| recipe.as_bytes().to_vec())
            .collect();
        let recipes = RecipeBook::load(&items, &files, &mut |_| None);
        let config = ServerConfig {
            game_mode: GameMode::Survival,
            items: Arc::new(items),
            blocks: Arc::new(blocks),
            recipes: Arc::new(recipes),
            ..Default::default()
        };
        let mut session = Session::new(config);
        let mut world = world();
        join(&mut session, &mut world);
        session.inventory.player_slots = vec![Slot::empty(); PLAYER_MENU_SLOTS];
        (session, world)
    }

    fn item(session: &Session, name: &str) -> i32 {
        i32::from(session.config.items.index(name).unwrap())
    }

    fn stack(id: i32, count: i32) -> Slot {
        Slot {
            count,
            item_id: id,
            ..Default::default()
        }
    }

    fn menu_click(
        session: &mut Session,
        world: &mut ServerWorld,
        slot: i16,
        button: i8,
        mode: i32,
    ) -> Output {
        let click = ContainerClick {
            container_id: session.crafting.container_id(),
            state_id: session.crafting.state_id(&session.inventory),
            slot,
            button,
            mode,
            changed_slots: Vec::new(),
            cursor: None,
        };
        feed(session, world, &click)
    }

    fn total(session: &Session, id: i32) -> i32 {
        session
            .inventory
            .player_slots
            .iter()
            .skip(5)
            .filter(|slot| !slot.is_empty() && slot.item_id == id)
            .map(|slot| slot.count)
            .sum()
    }

    fn open_table(session: &mut Session, world: &mut ServerWorld) -> Output {
        assert!(world.set_block(2, -61, 0, TABLE_BLOCK));
        place(session, world, pos(2, -61, 0), 1, 1)
    }

    #[test]
    fn the_player_grid_crafts_planks_from_a_log() {
        let (mut session, mut world) = crafting_session();
        let log = item(&session, "minecraft:oak_log");
        let planks = item(&session, "minecraft:oak_planks");
        session.inventory.player_slots[36] = stack(log, 3);
        menu_click(&mut session, &mut world, 36, CLICK_LEFT, MODE_PICKUP);
        let out = menu_click(&mut session, &mut world, 1, CLICK_RIGHT, MODE_PICKUP);
        let updates = slot_updates(&out);
        let result = updates.iter().find(|update| update.slot == 0).unwrap();
        assert_eq!(result.container_id, 0);
        assert_eq!(result.item, stack(planks, 4), "one log makes four planks");
        assert_eq!(session.inventory().cursor, stack(log, 2));

        let out = menu_click(&mut session, &mut world, 0, CLICK_LEFT, MODE_PICKUP);
        assert!(
            out.own.is_empty(),
            "the result cannot be taken onto another item"
        );
        menu_click(&mut session, &mut world, 36, CLICK_LEFT, MODE_PICKUP);
        assert!(session.inventory().cursor.is_empty());

        let out = menu_click(&mut session, &mut world, 0, CLICK_LEFT, MODE_PICKUP);
        assert_eq!(session.inventory().cursor, stack(planks, 4));
        assert!(session.inventory().player_slots[1].is_empty());
        assert!(session.inventory().player_slots[0].is_empty());
        let updates = slot_updates(&out);
        assert!(updates.iter().any(|u| u.slot == 1 && u.item.is_empty()));
        assert!(updates.iter().any(|u| u.slot == 0 && u.item.is_empty()));
    }

    #[test]
    fn the_result_stacks_onto_the_cursor() {
        let (mut session, mut world) = crafting_session();
        let log = item(&session, "minecraft:oak_log");
        let planks = item(&session, "minecraft:oak_planks");
        session.inventory.player_slots[1] = stack(log, 2);
        session.inventory.player_slots[0] = stack(planks, 4);
        session.inventory.cursor = stack(planks, 10);
        menu_click(&mut session, &mut world, 0, CLICK_LEFT, MODE_PICKUP);
        assert_eq!(session.inventory().cursor, stack(planks, 14));
        assert_eq!(session.inventory().player_slots[1], stack(log, 1));
        assert_eq!(session.inventory().player_slots[0], stack(planks, 4));
    }

    #[test]
    fn shift_clicking_the_result_crafts_as_many_as_fit() {
        let (mut session, mut world) = crafting_session();
        let log = item(&session, "minecraft:oak_log");
        let planks = item(&session, "minecraft:oak_planks");
        session.inventory.player_slots[1] = stack(log, 2);
        session.inventory.player_slots[0] = stack(planks, 4);
        menu_click(&mut session, &mut world, 0, CLICK_LEFT, MODE_QUICK_MOVE);
        assert_eq!(total(&session, planks), 8, "two logs make two crafts");
        assert!(session.inventory().player_slots[1].is_empty());
        assert!(session.inventory().player_slots[0].is_empty());
        assert_eq!(session.inventory().player_slots[44], stack(planks, 8));
    }

    #[test]
    fn shift_clicking_the_result_stops_when_the_inventory_is_full() {
        let (mut session, mut world) = crafting_session();
        let log = item(&session, "minecraft:oak_log");
        let planks = item(&session, "minecraft:oak_planks");
        let stone = 999;
        for slot in &mut session.inventory.player_slots[9..45] {
            *slot = stack(stone, 64);
        }
        session.inventory.player_slots[44] = stack(planks, 60);
        session.inventory.player_slots[1] = stack(log, 5);
        session.inventory.player_slots[0] = stack(planks, 4);
        menu_click(&mut session, &mut world, 0, CLICK_LEFT, MODE_QUICK_MOVE);
        assert_eq!(total(&session, planks), 64, "only the first craft fits");
        assert_eq!(session.inventory().player_slots[1], stack(log, 4));
        assert_eq!(session.inventory().player_slots[0], stack(planks, 4));
    }

    #[test]
    fn shift_clicking_moves_between_hotbar_and_main_and_out_of_the_grid() {
        let (mut session, mut world) = crafting_session();
        let log = item(&session, "minecraft:oak_log");
        session.inventory.player_slots[36] = stack(log, 7);
        menu_click(&mut session, &mut world, 36, CLICK_LEFT, MODE_QUICK_MOVE);
        assert!(session.inventory().player_slots[36].is_empty());
        assert_eq!(session.inventory().player_slots[9], stack(log, 7));
        session.inventory.player_slots[2] = stack(log, 1);
        let out = menu_click(&mut session, &mut world, 2, CLICK_LEFT, MODE_QUICK_MOVE);
        assert_eq!(
            session.inventory().player_slots[9],
            stack(log, 8),
            "the grid stack joins the matching one first"
        );
        assert!(
            slot_updates(&out)
                .iter()
                .any(|u| u.slot == 2 && u.item.is_empty()),
            "the grid slot is reported empty"
        );
    }

    #[test]
    fn closing_the_player_menu_returns_the_grid() {
        let (mut session, mut world) = crafting_session();
        let log = item(&session, "minecraft:oak_log");
        session.inventory.player_slots[3] = stack(log, 5);
        session.inventory.cursor = stack(log, 2);
        let out = feed(
            &mut session,
            &mut world,
            &CloseContainer { container_id: 0 },
        );
        assert!(session.inventory().player_slots[3].is_empty());
        assert!(session.inventory().cursor.is_empty());
        assert_eq!(total(&session, log), 7);
        assert_eq!(inventory_content(&out).container_id, 0);
    }

    #[test]
    fn using_a_crafting_table_opens_the_three_by_three_menu() {
        let (mut session, mut world) = crafting_session();
        let planks = item(&session, "minecraft:oak_planks");
        session.inventory.player_slots[36] = stack(planks, 8);
        session.inventory.player_slots[9] = stack(planks, 1);
        let out = open_table(&mut session, &mut world);
        let screen = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == OpenScreen::ID)
            .map(|p| OpenScreen::decode(p).unwrap())
            .unwrap();
        assert_eq!(screen.kind, MENU_CRAFTING_TYPE);
        assert!(screen.container_id > 0);
        let content = inventory_content(&out);
        assert_eq!(content.container_id, screen.container_id);
        assert_eq!(content.items.len(), 46);
        assert_eq!(
            content.items[10],
            stack(planks, 1),
            "storage follows the grid"
        );
        assert_eq!(content.items[37], stack(planks, 8), "the hotbar is last");
        assert_eq!(world.block(2, -61, 0), Some(TABLE_BLOCK));
        assert_eq!(world.block(2, -60, 0), Some(AIR), "nothing is placed");
        assert!(
            out.own
                .iter()
                .any(|p| packet_id(p).unwrap() == AcknowledgeBlockChange::ID)
        );
    }

    #[test]
    fn the_crafting_table_crafts_with_a_three_by_three_grid() {
        let (mut session, mut world) = crafting_session();
        let planks = item(&session, "minecraft:oak_planks");
        let table = item(&session, "minecraft:crafting_table");
        session.inventory.player_slots[36] = stack(planks, 4);
        open_table(&mut session, &mut world);
        let id = session.crafting.container_id();
        menu_click(&mut session, &mut world, 37, CLICK_LEFT, MODE_PICKUP);
        assert_eq!(session.inventory().cursor, stack(planks, 4));
        for slot in [5, 6, 8] {
            let out = menu_click(&mut session, &mut world, slot, CLICK_RIGHT, MODE_PICKUP);
            assert!(slot_updates(&out).iter().all(|u| u.container_id == id));
        }
        let out = menu_click(&mut session, &mut world, 9, CLICK_RIGHT, MODE_PICKUP);
        let result = slot_updates(&out)
            .into_iter()
            .find(|u| u.slot == 0)
            .unwrap();
        assert_eq!(
            result.item,
            stack(table, 1),
            "the square sits low and right"
        );
        menu_click(&mut session, &mut world, 0, CLICK_LEFT, MODE_PICKUP);
        assert_eq!(session.inventory().cursor, stack(table, 1));
        let contents = session.crafting.contents(&session.inventory);
        assert!(contents[..10].iter().all(Slot::is_empty));
    }

    #[test]
    fn the_table_menu_edits_the_player_inventory_slots() {
        let (mut session, mut world) = crafting_session();
        let log = item(&session, "minecraft:oak_log");
        session.inventory.player_slots[36] = stack(log, 4);
        open_table(&mut session, &mut world);
        let id = session.crafting.container_id();
        let out = menu_click(&mut session, &mut world, 37, CLICK_RIGHT, MODE_PICKUP);
        let update = slot_updates(&out)
            .into_iter()
            .find(|u| u.slot == 37)
            .unwrap();
        assert_eq!(update.container_id, id);
        assert_eq!(update.item, stack(log, 2));
        assert_eq!(session.inventory().player_slots[36], stack(log, 2));
        assert_eq!(session.inventory().cursor, stack(log, 2));
    }

    #[test]
    fn closing_the_table_returns_the_grid_and_syncs_the_inventory() {
        let (mut session, mut world) = crafting_session();
        let log = item(&session, "minecraft:oak_log");
        open_table(&mut session, &mut world);
        let id = session.crafting.container_id();
        session.inventory.cursor = stack(log, 1);
        menu_click(&mut session, &mut world, 5, CLICK_LEFT, MODE_PICKUP);
        assert_eq!(session.crafting.slot(&session.inventory, 5), stack(log, 1));
        let out = feed(
            &mut session,
            &mut world,
            &CloseContainer { container_id: id },
        );
        assert_eq!(session.crafting.container_id(), 0);
        assert_eq!(total(&session, log), 1);
        assert_eq!(session.inventory().player_slots[36], stack(log, 1));
        assert_eq!(inventory_content(&out).container_id, 0);
        let out = menu_click(&mut session, &mut world, 36, CLICK_LEFT, MODE_PICKUP);
        assert_eq!(
            slot_updates(&out)[0].container_id,
            0,
            "the player menu is back"
        );
    }

    #[test]
    fn menu_clicks_for_another_container_or_state_are_not_applied() {
        let (mut session, mut world) = crafting_session();
        let log = item(&session, "minecraft:oak_log");
        session.inventory.player_slots[36] = stack(log, 4);
        open_table(&mut session, &mut world);
        let id = session.crafting.container_id();
        let state_id = session.crafting.state_id(&session.inventory);
        let click = ContainerClick {
            container_id: id,
            state_id,
            slot: 37,
            button: CLICK_LEFT,
            mode: MODE_PICKUP,
            changed_slots: Vec::new(),
            cursor: None,
        };
        let out = feed(
            &mut session,
            &mut world,
            &ContainerClick {
                container_id: 0,
                ..click.clone()
            },
        );
        assert!(out.own.is_empty(), "the player menu is not open");
        let out = feed(
            &mut session,
            &mut world,
            &ContainerClick {
                state_id: state_id + 5,
                ..click
            },
        );
        assert!(slot_updates(&out).is_empty());
        assert_eq!(inventory_content(&out).container_id, id);
        assert!(session.inventory().cursor.is_empty());
    }

    #[test]
    fn a_crafting_table_out_of_reach_does_not_open() {
        let (mut session, mut world) = crafting_session();
        assert!(world.set_block(40, -61, 0, TABLE_BLOCK));
        let out = place(&mut session, &mut world, pos(40, -61, 0), 1, 1);
        assert_eq!(session.crafting.container_id(), 0);
        assert!(
            !out.own
                .iter()
                .any(|p| packet_id(p).unwrap() == OpenScreen::ID)
        );
    }

    mod blocks {
        use mako_protocol::v774::entities::clientbound::CloseContainer as ClosedContainer;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;
        use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};
        use mako_protocol::v774::slot::clientbound::ContainerSetData;

        use super::*;
        use crate::v774::containers::{FURNACE_FUEL, FURNACE_INPUT, FURNACE_OUTPUT};

        const BLOCK_ITEMS: &[u8] = br#"{
            "minecraft:apple": {"components": {"minecraft:food": {"nutrition": 4, "saturation": 2.4}}},
            "minecraft:golden_apple": {"components": {"minecraft:food": {"nutrition": 4, "saturation": 9.6, "can_always_eat": true}}},
            "minecraft:dirt": {}, "minecraft:chest": {}, "minecraft:furnace": {},
            "minecraft:red_bed": {"components": {"minecraft:max_stack_size": 1}},
            "minecraft:raw_iron": {}, "minecraft:iron_ingot": {}, "minecraft:coal": {},
            "minecraft:stick": {}
        }"#;
        const SMELTING: [&str; 1] = [
            r#"{"type":"minecraft:smelting","ingredient":"minecraft:raw_iron","result":{"id":"minecraft:iron_ingot"}}"#,
        ];
        const FACINGS: [&str; 4] = ["north", "south", "west", "east"];
        const CHEST_STATE: u32 = 300;
        const FURNACE_STATE: u32 = 310;
        const BED_STATE: u32 = 320;
        const NIGHT: i64 = 14_000;
        const CHEST_MENU_TYPE: i32 = 2;
        const FURNACE_MENU_TYPE: i32 = 14;
        const RELEASE_USE_ITEM: i32 = 5;

        fn blocks_json() -> String {
            let chest: Vec<String> = FACINGS
                .iter()
                .enumerate()
                .map(|(i, facing)| {
                    format!(
                        r#"{{"id":{},"default":{},"properties":{{"facing":"{facing}","type":"single","waterlogged":"false"}}}}"#,
                        300 + i,
                        i == 0
                    )
                })
                .collect();
            let mut furnace = Vec::new();
            let mut bed = Vec::new();
            for (i, facing) in FACINGS.iter().enumerate() {
                for lit in 0..2 {
                    furnace.push(format!(
                        r#"{{"id":{},"default":{},"properties":{{"facing":"{facing}","lit":"{}"}}}}"#,
                        310 + i * 2 + lit,
                        i == 0 && lit == 0,
                        lit == 1
                    ));
                    bed.push(format!(
                        r#"{{"id":{},"default":{},"properties":{{"facing":"{facing}","occupied":"false","part":"{}"}}}}"#,
                        320 + i * 2 + lit,
                        i == 0 && lit == 0,
                        if lit == 1 { "head" } else { "foot" }
                    ));
                }
            }
            format!(
                r#"{{"minecraft:air":{{"states":[{{"id":0,"default":true}}]}},
                "minecraft:stone":{{"states":[{{"id":1,"default":true}}]}},
                "minecraft:chest":{{"states":[{}]}},
                "minecraft:furnace":{{"states":[{}]}},
                "minecraft:red_bed":{{"states":[{}]}}}}"#,
                chest.join(","),
                furnace.join(","),
                bed.join(",")
            )
        }

        fn block_session(mode: GameMode) -> (Session, ServerWorld) {
            let items = ItemRegistry::from_items_report(BLOCK_ITEMS).unwrap();
            let blocks = BlockRegistry::from_blocks_report(blocks_json().as_bytes()).unwrap();
            let files: Vec<Vec<u8>> = SMELTING.iter().map(|r| r.as_bytes().to_vec()).collect();
            let recipes = RecipeBook::load(&items, &files, &mut |_| None);
            let config = ServerConfig {
                game_mode: mode,
                item_blocks: registries::item_blocks(&items, &blocks),
                items: Arc::new(items),
                blocks: Arc::new(blocks),
                recipes: Arc::new(recipes),
                ..Default::default()
            };
            let mut session = Session::new(config);
            let mut world = world();
            join(&mut session, &mut world);
            session.inventory.player_slots = vec![Slot::empty(); PLAYER_MENU_SLOTS];
            move_to(&mut session, &mut world, 0.5, -60.0, 0.5, 1);
            (session, world)
        }

        fn survivor() -> (Session, ServerWorld) {
            block_session(GameMode::Survival)
        }

        fn all<P: Packet>(payloads: &[Vec<u8>]) -> Vec<P> {
            payloads
                .iter()
                .filter(|p| packet_id(p).unwrap() == P::ID)
                .map(|p| P::decode(p).unwrap())
                .collect()
        }

        /// The values the packets in `payloads` set on entity metadata index `index`.
        fn metadata(payloads: &[Vec<u8>], index: u8) -> Vec<EntityDataValue> {
            all::<SetEntityData>(payloads)
                .into_iter()
                .flat_map(|data| data.entries)
                .filter(|entry: &EntityDataEntry| entry.index == index)
                .map(|entry| entry.value)
                .collect()
        }

        fn tick_once(session: &mut Session) -> Output {
            let mut out = Output::default();
            session.tick(&mut out).unwrap();
            out
        }

        fn tick_for(session: &mut Session, count: u32) -> Output {
            let mut total = Output::default();
            for _ in 0..count {
                let out = tick_once(session);
                total.own.extend(out.own);
                total.broadcast.extend(out.broadcast);
                total.drops.extend(out.drops);
                total.time_of_day = out.time_of_day.or(total.time_of_day);
            }
            total
        }

        fn use_item(session: &mut Session, world: &mut ServerWorld) -> Output {
            feed(
                session,
                world,
                &UseItem {
                    hand: 0,
                    sequence: 9,
                    yaw: 0.0,
                    pitch: 0.0,
                },
            )
        }

        fn release_use(session: &mut Session, world: &mut ServerWorld) -> Output {
            action(session, world, RELEASE_USE_ITEM, pos(0, 0, 0), 0)
        }

        fn menu_id(session: &Session) -> i32 {
            session.crafting.container_id()
        }

        fn menu_slot_of(player_menu: usize, own: usize) -> i16 {
            (own + player_menu - 9) as i16
        }

        fn chat_texts(out: &Output) -> Vec<(String, bool)> {
            all::<play_cb::SystemChat>(&out.own)
                .into_iter()
                .map(|chat| match chat.content {
                    Nbt::String(text) => (text, chat.action_bar),
                    other => panic!("not plain text: {other:?}"),
                })
                .collect()
        }

        #[test]
        fn eating_takes_thirty_two_ticks_then_feeds_and_consumes_one_item() {
            let (mut session, mut world) = survivor();
            let apple = item(&session, "minecraft:apple");
            session.inventory.player_slots[36] = stack(apple, 3);
            session.vitals.food = 10;
            session.vitals.saturation = 0.0;
            let out = use_item(&mut session, &mut world);
            assert_eq!(
                metadata(&out.broadcast, 8),
                [EntityDataValue::Byte(1)],
                "the hand is in use"
            );
            assert!(
                out.own
                    .iter()
                    .any(|p| packet_id(p).unwrap() == AcknowledgeBlockChange::ID)
            );
            let out = tick_for(&mut session, 31);
            assert!(out.own.is_empty() && out.broadcast.is_empty());
            assert_eq!(session.vitals().food, 10);
            assert_eq!(session.inventory().player_slots[36].count, 3);

            let out = tick_once(&mut session);
            assert_eq!(session.vitals().food, 14);
            assert!((session.vitals().saturation - 2.4).abs() < 1e-5);
            assert_eq!(session.inventory().player_slots[36].count, 2);
            let health = all::<play_cb::SetHealth>(&out.own);
            assert_eq!((health[0].food, health[0].health), (14, 20.0));
            let updates = slot_updates(&out);
            assert_eq!((updates[0].slot, updates[0].item.count), (36, 2));
            assert_eq!(metadata(&out.broadcast, 8), [EntityDataValue::Byte(0)]);

            let out = tick_for(&mut session, 40);
            assert!(out.own.is_empty(), "one meal per use");
            assert_eq!(session.inventory().player_slots[36].count, 2);
        }

        #[test]
        fn the_last_item_of_a_stack_is_used_up() {
            let (mut session, mut world) = survivor();
            let apple = item(&session, "minecraft:apple");
            session.inventory.player_slots[36] = stack(apple, 1);
            session.vitals.food = 19;
            session.vitals.saturation = 0.5;
            use_item(&mut session, &mut world);
            tick_for(&mut session, 32);
            assert!(session.inventory().player_slots[36].is_empty());
            assert_eq!(session.vitals().food, 20, "hunger is capped");
            assert!(
                session.vitals().saturation <= 20.0
                    && (session.vitals().saturation - 2.9).abs() < 1e-5,
                "saturation stays under the food level"
            );
        }

        #[test]
        fn releasing_the_use_button_cancels_the_meal() {
            let (mut session, mut world) = survivor();
            let apple = item(&session, "minecraft:apple");
            session.inventory.player_slots[36] = stack(apple, 3);
            session.vitals.food = 10;
            use_item(&mut session, &mut world);
            tick_for(&mut session, 20);
            let out = release_use(&mut session, &mut world);
            assert_eq!(metadata(&out.broadcast, 8), [EntityDataValue::Byte(0)]);
            tick_for(&mut session, 40);
            assert_eq!(session.vitals().food, 10);
            assert_eq!(session.inventory().player_slots[36].count, 3);

            let out = release_use(&mut session, &mut world);
            assert!(out.broadcast.is_empty(), "nothing to cancel");
            use_item(&mut session, &mut world);
            tick_for(&mut session, 32);
            assert_eq!(session.vitals().food, 14, "eating again works");
        }

        #[test]
        fn changing_the_held_slot_or_the_item_cancels_the_meal() {
            let (mut session, mut world) = survivor();
            let apple = item(&session, "minecraft:apple");
            session.inventory.player_slots[36] = stack(apple, 3);
            session.inventory.player_slots[37] = stack(apple, 3);
            session.vitals.food = 10;
            use_item(&mut session, &mut world);
            tick_for(&mut session, 10);
            let out = feed(&mut session, &mut world, &play_sb::SetHeldSlot { slot: 1 });
            assert_eq!(metadata(&out.broadcast, 8), [EntityDataValue::Byte(0)]);
            tick_for(&mut session, 40);
            assert_eq!(session.vitals().food, 10);

            feed(&mut session, &mut world, &play_sb::SetHeldSlot { slot: 0 });
            use_item(&mut session, &mut world);
            tick_for(&mut session, 5);
            session.inventory.player_slots[36] = Slot::empty();
            let out = tick_once(&mut session);
            assert_eq!(metadata(&out.broadcast, 8), [EntityDataValue::Byte(0)]);
            assert_eq!(session.vitals().food, 10);
        }

        #[test]
        fn a_full_stomach_only_eats_always_edible_food() {
            let (mut session, mut world) = survivor();
            let apple = item(&session, "minecraft:apple");
            let golden = item(&session, "minecraft:golden_apple");
            session.inventory.player_slots[36] = stack(apple, 1);
            session.inventory.player_slots[37] = stack(golden, 1);
            let out = use_item(&mut session, &mut world);
            assert!(metadata(&out.broadcast, 8).is_empty());
            feed(&mut session, &mut world, &play_sb::SetHeldSlot { slot: 1 });
            let out = use_item(&mut session, &mut world);
            assert_eq!(metadata(&out.broadcast, 8), [EntityDataValue::Byte(1)]);
            tick_for(&mut session, 32);
            assert!(session.inventory().player_slots[37].is_empty());
        }

        #[test]
        fn using_food_on_a_block_eats_and_creative_players_do_not() {
            let (mut session, mut world) = survivor();
            let apple = item(&session, "minecraft:apple");
            session.inventory.player_slots[36] = stack(apple, 2);
            session.vitals.food = 5;
            let out = place(&mut session, &mut world, pos(2, -61, 0), 1, 4);
            assert_eq!(metadata(&out.broadcast, 8), [EntityDataValue::Byte(1)]);
            assert_eq!(world.block(2, -60, 0), Some(AIR));
            tick_for(&mut session, 32);
            assert_eq!(session.vitals().food, 9);

            let (mut creative, mut world) = block_session(GameMode::Creative);
            let apple = item(&creative, "minecraft:apple");
            creative.inventory.player_slots[36] = stack(apple, 2);
            let out = use_item(&mut creative, &mut world);
            assert!(metadata(&out.broadcast, 8).is_empty());
        }

        fn put_chest(session: &mut Session, world: &mut ServerWorld) -> Output {
            assert!(world.set_block(2, -60, 0, CHEST_STATE));
            place(session, world, pos(2, -60, 0), 1, 1)
        }

        #[test]
        fn a_placed_chest_faces_the_player_and_owns_an_empty_block_entity() {
            let (mut session, mut world) = survivor();
            let chest = item(&session, "minecraft:chest");
            session.inventory.player_slots[36] = stack(chest, 2);
            feed(
                &mut session,
                &mut world,
                &play_sb::MovePlayerPosRot {
                    x: 0.5,
                    y: -60.0,
                    z: 0.5,
                    yaw: 90.0,
                    pitch: 0.0,
                    flags: 1,
                },
            );
            place(&mut session, &mut world, pos(2, -61, 0), 1, 1);
            assert_eq!(
                world.block(2, -60, 0),
                Some(CHEST_STATE + 3),
                "looking west, the chest faces east"
            );
            let entity = world.entities.get(pos(2, -60, 0)).unwrap();
            assert_eq!(entity.slots().len(), 27);
            assert_eq!(session.inventory().player_slots[36].count, 1);
        }

        #[test]
        fn using_a_chest_opens_a_three_row_menu_and_clicks_move_stacks() {
            let (mut session, mut world) = survivor();
            let dirt = item(&session, "minecraft:dirt");
            session.inventory.player_slots[36] = stack(dirt, 20);
            let out = put_chest(&mut session, &mut world);
            let screen = all::<OpenScreen>(&out.own);
            assert_eq!(screen.len(), 1);
            assert_eq!(screen[0].kind, CHEST_MENU_TYPE);
            assert_eq!(screen[0].container_id, menu_id(&session));
            let content = inventory_content(&out);
            assert_eq!(content.items.len(), 63);
            assert_eq!(content.items[54], stack(dirt, 20), "the hotbar is last");
            let lid = all::<hud_cb::BlockEvent>(&out.broadcast);
            assert_eq!((lid[0].b0, lid[0].b1), (1, 1), "the lid opens");
            assert_eq!(lid[0].location, pos(2, -60, 0));

            menu_click(&mut session, &mut world, 54, 0, MODE_PICKUP);
            assert_eq!(session.inventory().cursor, stack(dirt, 20));
            let out = menu_click(&mut session, &mut world, 4, 1, MODE_PICKUP);
            let chest = world.entities.get(pos(2, -60, 0)).unwrap();
            assert_eq!(
                chest.slots()[4],
                stack(dirt, 1),
                "a right click puts one item"
            );
            assert!(!slot_updates(&out).is_empty());
            menu_click(&mut session, &mut world, 7, 0, MODE_PICKUP);
            let chest = world.entities.get(pos(2, -60, 0)).unwrap();
            assert_eq!(chest.slots()[7], stack(dirt, 19));
            assert!(session.inventory().cursor.is_empty());

            menu_click(&mut session, &mut world, 7, 0, MODE_QUICK_MOVE);
            assert!(world.entities.get(pos(2, -60, 0)).unwrap().slots()[7].is_empty());
            assert_eq!(
                session.inventory().player_slots[44],
                stack(dirt, 19),
                "shift clicks fill from the end of the hotbar"
            );
            menu_click(
                &mut session,
                &mut world,
                menu_slot_of(44, 27),
                0,
                MODE_QUICK_MOVE,
            );
            assert_eq!(
                world.entities.get(pos(2, -60, 0)).unwrap().slots()[4],
                stack(dirt, 20),
                "and into the matching chest stack"
            );
            assert!(session.inventory().player_slots[44].is_empty());
        }

        #[test]
        fn closing_a_chest_shuts_the_lid_and_returns_the_cursor() {
            let (mut session, mut world) = survivor();
            let dirt = item(&session, "minecraft:dirt");
            session.inventory.player_slots[36] = stack(dirt, 5);
            put_chest(&mut session, &mut world);
            menu_click(&mut session, &mut world, 54, 0, MODE_PICKUP);
            let id = menu_id(&session);
            let out = feed(
                &mut session,
                &mut world,
                &CloseContainer { container_id: id },
            );
            let lid = all::<hud_cb::BlockEvent>(&out.broadcast);
            assert_eq!((lid[0].b0, lid[0].b1), (1, 0));
            assert_eq!(menu_id(&session), 0);
            assert_eq!(session.inventory().player_slots[36], stack(dirt, 5));
            assert!(session.inventory().cursor.is_empty());
        }

        #[test]
        fn breaking_a_chest_drops_everything_inside() {
            let (mut session, mut world) = survivor();
            let dirt = item(&session, "minecraft:dirt");
            let stick = item(&session, "minecraft:stick");
            let chest = item(&session, "minecraft:chest");
            put_chest(&mut session, &mut world);
            let entity = world.entities.get_mut(pos(2, -60, 0)).unwrap();
            entity.slots_mut()[0] = stack(dirt, 5);
            entity.slots_mut()[20] = stack(stick, 3);
            let id = menu_id(&session);
            feed(
                &mut session,
                &mut world,
                &CloseContainer { container_id: id },
            );
            let out = mine(&mut session, &mut world, pos(2, -60, 0), 8);
            assert_eq!(world.block(2, -60, 0), Some(AIR));
            assert!(world.entities.get(pos(2, -60, 0)).is_none());
            let mut dropped: Vec<(i32, i32)> = out
                .drops
                .iter()
                .map(|drop| (drop.stack.item_id, drop.stack.count))
                .collect();
            dropped.sort_unstable();
            let mut expected = vec![(dirt, 5), (stick, 3), (chest, 1)];
            expected.sort_unstable();
            assert_eq!(dropped, expected);
        }

        #[test]
        fn a_menu_whose_block_vanished_closes_on_the_next_tick() {
            let (mut session, mut world) = survivor();
            let dirt = item(&session, "minecraft:dirt");
            session.inventory.player_slots[36] = stack(dirt, 5);
            put_chest(&mut session, &mut world);
            menu_click(&mut session, &mut world, 54, 0, MODE_PICKUP);
            let id = menu_id(&session);
            let mut out = Output::default();
            session.world_tick(&mut world, &mut out).unwrap();
            assert!(out.own.is_empty(), "nothing changed");

            world.set_block(2, -60, 0, AIR);
            world.entities.remove(pos(2, -60, 0));
            let mut out = Output::default();
            session.world_tick(&mut world, &mut out).unwrap();
            let closed = all::<ClosedContainer>(&out.own);
            assert_eq!(closed[0].container_id, id);
            assert_eq!(menu_id(&session), 0);
            assert_eq!(session.inventory().player_slots[36], stack(dirt, 5));
            let click = menu_click(&mut session, &mut world, 54, 0, MODE_PICKUP);
            assert!(click.own.is_empty());
        }

        #[test]
        fn another_player_changing_a_chest_updates_the_open_menu() {
            let (mut session, mut world) = survivor();
            let dirt = item(&session, "minecraft:dirt");
            put_chest(&mut session, &mut world);
            world.entities.get_mut(pos(2, -60, 0)).unwrap().slots_mut()[3] = stack(dirt, 7);
            let mut out = Output::default();
            session.world_tick(&mut world, &mut out).unwrap();
            let updates = slot_updates(&out);
            assert_eq!((updates[0].slot, updates[0].item.count), (3, 7));
            let mut out = Output::default();
            session.world_tick(&mut world, &mut out).unwrap();
            assert!(out.own.is_empty(), "sent once");
        }

        fn put_furnace(session: &mut Session, world: &mut ServerWorld) -> Output {
            assert!(world.set_block(2, -60, 0, FURNACE_STATE));
            place(session, world, pos(2, -60, 0), 1, 1)
        }

        fn run_furnaces(session: &mut Session, world: &mut ServerWorld, ticks: u32) -> Output {
            let recipes = session.config.recipes.clone();
            let items = session.config.items.clone();
            let mut total = Output::default();
            for _ in 0..ticks {
                world.entities.tick_furnaces(&recipes, &items);
                let mut out = Output::default();
                session.world_tick(world, &mut out).unwrap();
                total.own.extend(out.own);
            }
            total
        }

        fn furnace_slots(world: &ServerWorld) -> Vec<Slot> {
            world.entities.get(pos(2, -60, 0)).unwrap().slots().to_vec()
        }

        #[test]
        fn using_a_furnace_opens_its_menu_with_the_cook_time() {
            let (mut session, mut world) = survivor();
            let out = put_furnace(&mut session, &mut world);
            let screen = all::<OpenScreen>(&out.own);
            assert_eq!(screen[0].kind, FURNACE_MENU_TYPE);
            assert_eq!(inventory_content(&out).items.len(), 39);
            let data = all::<ContainerSetData>(&out.own);
            assert_eq!(
                data.iter()
                    .map(|d| (d.property, d.value))
                    .collect::<Vec<_>>(),
                [(3, 200)],
                "only what differs from zero is sent"
            );
        }

        #[test]
        fn a_furnace_smelts_with_fuel_and_reports_progress_to_the_menu() {
            let (mut session, mut world) = survivor();
            let raw = item(&session, "minecraft:raw_iron");
            let ingot = item(&session, "minecraft:iron_ingot");
            let coal = item(&session, "minecraft:coal");
            session.inventory.player_slots[36] = stack(raw, 2);
            session.inventory.player_slots[37] = stack(coal, 1);
            put_furnace(&mut session, &mut world);
            menu_click(
                &mut session,
                &mut world,
                menu_slot_of(36, 3),
                0,
                MODE_QUICK_MOVE,
            );
            menu_click(
                &mut session,
                &mut world,
                menu_slot_of(37, 3),
                0,
                MODE_QUICK_MOVE,
            );
            let slots = furnace_slots(&world);
            assert_eq!(
                slots[FURNACE_INPUT],
                stack(raw, 2),
                "smeltables go to the input"
            );
            assert_eq!(
                slots[FURNACE_FUEL],
                stack(coal, 1),
                "fuel goes to the fuel slot"
            );

            let out = run_furnaces(&mut session, &mut world, 10);
            let data: Vec<(i16, i16)> = all::<ContainerSetData>(&out.own)
                .iter()
                .map(|d| (d.property, d.value))
                .collect();
            assert!(data.contains(&(0, 1600)), "{data:?}");
            assert!(data.contains(&(1, 1600)));
            assert!(data.contains(&(0, 1591)));
            assert_eq!(data.last(), Some(&(2, 10)));
            assert!(
                slot_updates(&out)
                    .iter()
                    .any(|u| u.slot == FURNACE_FUEL as i16)
            );

            let out = run_furnaces(&mut session, &mut world, 190);
            assert_eq!(furnace_slots(&world)[FURNACE_OUTPUT], stack(ingot, 1));
            assert_eq!(furnace_slots(&world)[FURNACE_INPUT], stack(raw, 1));
            let updates = slot_updates(&out);
            assert!(
                updates
                    .iter()
                    .any(|u| u.slot == FURNACE_OUTPUT as i16 && u.item == stack(ingot, 1))
            );
            run_furnaces(&mut session, &mut world, 200);
            assert_eq!(furnace_slots(&world)[FURNACE_OUTPUT], stack(ingot, 2));

            let out = menu_click(
                &mut session,
                &mut world,
                FURNACE_OUTPUT as i16,
                0,
                MODE_PICKUP,
            );
            assert_eq!(session.inventory().cursor, stack(ingot, 2));
            assert!(furnace_slots(&world)[FURNACE_OUTPUT].is_empty());
            assert!(!slot_updates(&out).is_empty());
        }

        #[test]
        fn a_furnace_stops_when_the_fuel_runs_out() {
            let (mut session, mut world) = survivor();
            let raw = item(&session, "minecraft:raw_iron");
            let stick = item(&session, "minecraft:stick");
            put_furnace(&mut session, &mut world);
            if let Some(crate::v774::containers::BlockEntity::Furnace(furnace)) =
                world.entities.get_mut(pos(2, -60, 0))
            {
                furnace.slots[FURNACE_INPUT] = stack(raw, 2);
                furnace.slots[FURNACE_FUEL] = stack(stick, 1);
            }
            run_furnaces(&mut session, &mut world, 400);
            let slots = furnace_slots(&world);
            assert!(slots[FURNACE_OUTPUT].is_empty(), "a stick is half a cook");
            assert_eq!(slots[FURNACE_INPUT], stack(raw, 2));
            let Some(crate::v774::containers::BlockEntity::Furnace(furnace)) =
                world.entities.get(pos(2, -60, 0))
            else {
                panic!("the furnace is gone");
            };
            assert!(!furnace.lit());
            assert_eq!(furnace.cook, 0, "the progress drained");
        }

        #[test]
        fn the_fuel_slot_takes_only_fuel_and_the_output_slot_nothing() {
            let (mut session, mut world) = survivor();
            let dirt = item(&session, "minecraft:dirt");
            let coal = item(&session, "minecraft:coal");
            session.inventory.player_slots[36] = stack(dirt, 5);
            session.inventory.player_slots[37] = stack(coal, 5);
            put_furnace(&mut session, &mut world);
            menu_click(
                &mut session,
                &mut world,
                menu_slot_of(36, 3),
                0,
                MODE_PICKUP,
            );
            menu_click(
                &mut session,
                &mut world,
                FURNACE_FUEL as i16,
                0,
                MODE_PICKUP,
            );
            menu_click(
                &mut session,
                &mut world,
                FURNACE_OUTPUT as i16,
                0,
                MODE_PICKUP,
            );
            assert!(furnace_slots(&world)[FURNACE_FUEL].is_empty());
            assert!(furnace_slots(&world)[FURNACE_OUTPUT].is_empty());
            assert_eq!(session.inventory().cursor, stack(dirt, 5));
            menu_click(
                &mut session,
                &mut world,
                FURNACE_INPUT as i16,
                0,
                MODE_PICKUP,
            );
            assert_eq!(
                furnace_slots(&world)[FURNACE_INPUT],
                stack(dirt, 5),
                "any input"
            );
            menu_click(
                &mut session,
                &mut world,
                menu_slot_of(37, 3),
                0,
                MODE_PICKUP,
            );
            menu_click(
                &mut session,
                &mut world,
                FURNACE_FUEL as i16,
                0,
                MODE_PICKUP,
            );
            assert_eq!(furnace_slots(&world)[FURNACE_FUEL], stack(coal, 5));
        }

        #[test]
        fn breaking_a_furnace_drops_its_three_slots() {
            let (mut session, mut world) = block_session(GameMode::Creative);
            let raw = item(&session, "minecraft:raw_iron");
            let coal = item(&session, "minecraft:coal");
            let ingot = item(&session, "minecraft:iron_ingot");
            put_furnace(&mut session, &mut world);
            if let Some(crate::v774::containers::BlockEntity::Furnace(furnace)) =
                world.entities.get_mut(pos(2, -60, 0))
            {
                furnace.slots[FURNACE_INPUT] = stack(raw, 4);
                furnace.slots[FURNACE_FUEL] = stack(coal, 2);
                furnace.slots[FURNACE_OUTPUT] = stack(ingot, 3);
            }
            let id = menu_id(&session);
            feed(
                &mut session,
                &mut world,
                &CloseContainer { container_id: id },
            );
            let out = dig(&mut session, &mut world, pos(2, -60, 0), 3);
            assert_eq!(world.block(2, -60, 0), Some(AIR));
            let mut dropped: Vec<(i32, i32)> = out
                .drops
                .iter()
                .map(|drop| (drop.stack.item_id, drop.stack.count))
                .collect();
            dropped.sort_unstable();
            let mut expected = vec![(raw, 4), (coal, 2), (ingot, 3)];
            expected.sort_unstable();
            assert_eq!(dropped, expected);
            assert!(world.entities.is_empty());
        }

        fn put_bed(session: &mut Session, world: &mut ServerWorld) {
            let bed = item(session, "minecraft:red_bed");
            session.inventory.player_slots[36] = stack(bed, 1);
            place(session, world, pos(2, -61, 0), 1, 1);
        }

        const HEAD: (i32, i32, i32) = (2, -60, 1);

        #[test]
        fn a_bed_is_two_blocks_along_the_look_direction() {
            let (mut session, mut world) = survivor();
            put_bed(&mut session, &mut world);
            assert_eq!(world.block(2, -60, 0), Some(BED_STATE + 2), "south, foot");
            assert_eq!(world.block(2, -60, 1), Some(BED_STATE + 3), "south, head");
            assert!(session.inventory().player_slots[36].is_empty());
        }

        #[test]
        fn a_bed_needs_room_for_both_halves() {
            let (mut session, mut world) = survivor();
            assert!(world.set_block(2, -60, 1, 1));
            put_bed(&mut session, &mut world);
            assert_eq!(world.block(2, -60, 0), Some(AIR));
            assert_eq!(session.inventory().player_slots[36].count, 1);
        }

        #[test]
        fn a_bed_by_day_sets_the_respawn_point_but_does_not_sleep() {
            let (mut session, mut world) = survivor();
            put_bed(&mut session, &mut world);
            let out = place(&mut session, &mut world, pos(2, -60, 0), 1, 3);
            assert_eq!(
                chat_texts(&out),
                [
                    ("Respawn point set".to_string(), false),
                    ("You can only sleep at night".to_string(), true)
                ]
            );
            assert_eq!(
                session.bed_spawn(),
                Some(pos(HEAD.0, HEAD.1, HEAD.2)),
                "the head of the bed"
            );
            assert!(metadata(&out.broadcast, 6).is_empty());
            let out = place(&mut session, &mut world, pos(2, -60, 1), 1, 4);
            assert_eq!(chat_texts(&out).len(), 1, "the point is already set");
        }

        #[test]
        fn at_night_a_bed_puts_the_player_to_sleep_until_morning() {
            let (mut session, mut world) = survivor();
            put_bed(&mut session, &mut world);
            session.set_time(NIGHT, NIGHT);
            let out = place(&mut session, &mut world, pos(2, -60, 0), 1, 3);
            assert_eq!(metadata(&out.broadcast, 6), [EntityDataValue::Pose(2)]);
            assert_eq!(
                metadata(&out.broadcast, 14),
                [EntityDataValue::OptionalBlockPos(Some(pos(
                    HEAD.0, HEAD.1, HEAD.2
                )))]
            );
            assert!(
                out.own
                    .iter()
                    .any(|p| packet_id(p).unwrap() == play_cb::SyncPosition::ID),
                "the player is moved onto the bed"
            );
            let [x, y, z] = session.position();
            assert_eq!((x, z), (2.5, 1.5));
            assert!((y - (-60.0 + 0.5625)).abs() < 1e-9);

            let out = tick_for(&mut session, 99);
            assert_eq!(out.time_of_day, None);
            let out = tick_once(&mut session);
            assert_eq!(out.time_of_day, Some(24_000), "the next sunrise");
            assert_eq!(metadata(&out.broadcast, 6), [EntityDataValue::Pose(0)]);
            let sync = all::<play_cb::SyncPosition>(&out.own);
            assert_eq!(sync.len(), 1, "the player is moved off the bed");
            let [x, y, z] = session.position();
            assert_eq!(y, -60.0, "standing on the floor, not on the mattress");
            assert!(
                (x, z) != (2.5, 1.5) && (x, z) != (2.5, 0.5),
                "beside the bed, not on either half: {x} {z}"
            );
            let before = session.position();
            move_to(&mut session, &mut world, x + 1.0, -60.0, z, 1);
            assert_eq!(
                session.position(),
                [before[0] + 1.0, -60.0, before[2]],
                "movement is accepted again"
            );
            let out = tick_for(&mut session, 5);
            assert_eq!(out.time_of_day, None);
        }

        #[test]
        fn getting_up_early_does_not_skip_the_night() {
            let (mut session, mut world) = survivor();
            put_bed(&mut session, &mut world);
            session.set_time(NIGHT, NIGHT);
            place(&mut session, &mut world, pos(2, -60, 0), 1, 3);
            tick_for(&mut session, 20);
            let out = feed(
                &mut session,
                &mut world,
                &PlayerCommand {
                    entity_id: 1,
                    action: 0,
                    jump_boost: 0,
                },
            );
            assert_eq!(metadata(&out.broadcast, 6), [EntityDataValue::Pose(0)]);
            assert_eq!(out.time_of_day, None);
            let out = tick_for(&mut session, 200);
            assert_eq!(out.time_of_day, None);
        }

        #[test]
        fn a_sleeper_ignores_movement_and_wakes_when_the_bed_is_broken() {
            let (mut session, mut world) = survivor();
            put_bed(&mut session, &mut world);
            session.set_time(NIGHT, NIGHT);
            place(&mut session, &mut world, pos(2, -60, 0), 1, 3);
            let at = session.position();
            move_to(&mut session, &mut world, 5.5, -60.0, 5.5, 1);
            assert_eq!(session.position(), at);

            world.set_block(2, -60, 1, AIR);
            let mut out = Output::default();
            session.world_tick(&mut world, &mut out).unwrap();
            assert_eq!(metadata(&out.broadcast, 6), [EntityDataValue::Pose(0)]);
        }

        #[test]
        fn a_bed_far_away_is_too_far_to_sleep_in() {
            let (mut session, mut world) = survivor();
            assert!(world.set_block(6, -60, 0, BED_STATE + 2));
            assert!(world.set_block(6, -60, 1, BED_STATE + 3));
            session.set_time(NIGHT, NIGHT);
            let out = place(&mut session, &mut world, pos(6, -60, 0), 1, 3);
            assert!(
                chat_texts(&out)
                    .iter()
                    .any(|(text, overlay)| *overlay && text.contains("too far away"))
            );
            assert!(metadata(&out.broadcast, 6).is_empty());
        }

        #[test]
        fn dying_respawns_next_to_the_bed_or_at_the_world_spawn_without_one() {
            let (mut session, mut world) = survivor();
            put_bed(&mut session, &mut world);
            place(&mut session, &mut world, pos(2, -60, 0), 1, 3);
            fatal_fall(&mut session, &mut world);
            assert!(session.vitals().dead);
            feed(
                &mut session,
                &mut world,
                &play_sb::ClientCommand { action: 0 },
            );
            assert_eq!(session.position(), [3.5, -60.0, 1.5], "beside the head");

            fatal_fall(&mut session, &mut world);
            world.set_block(2, -60, 1, AIR);
            let out = feed(
                &mut session,
                &mut world,
                &play_sb::ClientCommand { action: 0 },
            );
            assert_eq!(session.position(), [0.5, -60.0, 0.5]);
            assert_eq!(session.bed_spawn(), None, "a missing bed is forgotten");
            assert!(
                chat_texts(&out)
                    .iter()
                    .any(|(text, _)| text.contains("missing or obstructed"))
            );
        }

        #[test]
        fn breaking_one_half_of_a_bed_removes_the_other() {
            let (mut session, mut world) = survivor();
            put_bed(&mut session, &mut world);
            let bed = item(&session, "minecraft:red_bed");
            let out = mine(&mut session, &mut world, pos(2, -60, 1), 5);
            assert_eq!(world.block(2, -60, 1), Some(AIR));
            assert_eq!(world.block(2, -60, 0), Some(AIR), "the foot goes too");
            assert_eq!(out.drops.len(), 1, "one bed");
            assert_eq!(out.drops[0].stack, stack(bed, 1));
        }
    }
}
