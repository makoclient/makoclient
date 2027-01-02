use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mako_physics_v774::dig::{self, DigBlock, DigState};
use mako_physics_v774::{Direction, Spot};

use super::advancements::Advancements;
use super::drops;
use super::game_data::{EntityIds, GameData};
use super::guests::{Guest, goodbye};
use super::items::{BLOCK_PICKUP_DELAY, ItemDrop, Rng, THROWN_PICKUP_DELAY};
use super::maps::MapStore;
use super::server::Guests;
use mako_protocol::Error as ProtocolError;
use mako_protocol::codec::{read_string, write_string};
use mako_protocol::frame::MAX_FRAME_LEN;
use mako_protocol::packet::{
    Handshake, NextState, Packet, Ping, Pong, StatusRequest, StatusResponse, packet_id,
};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::chunk::UnloadChunk;
use mako_protocol::v774::configuration::KnownPack;
use mako_protocol::v774::configuration::clientbound as cfg_cb;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::{
    AcknowledgeBlockChange, EntityEvent, OpenScreen, SetEntityMotion,
};
use mako_protocol::v774::entities::serverbound::{
    COMMAND_START_SPRINTING, COMMAND_STOP_SPRINTING, CloseContainer, ContainerClick, PlayerAction,
    PlayerCommand, UseItem, UseItemOn,
};
use mako_protocol::v774::hud::clientbound as hud_cb;
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess, ProfileProperty};
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::clientbound::MapItemData;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_protocol::v774::play::{BlockPos, GlobalPos, SpawnInfo};
use mako_protocol::v774::recipe_book::clientbound::{
    PlaceGhostRecipe, RecipeBookAdd, RecipeBookSettings,
};
use mako_protocol::v774::recipe_book::serverbound::{ChangeRecipeBookSettings, SeenRecipe};
use mako_protocol::v774::recipe_book::{BOOK_SMOKER, BookSetting};
use mako_protocol::v774::screens::serverbound::{AdvancementTab, EditBook, ProgramCommandBlock};
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::clientbound::{
    ContainerSetContent, ContainerSetSlot, SetCursorItem,
};
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_world_v774::inventory::{OpenContainer, PLAYER_MENU_SLOTS, stack_limit};
use mako_world_v774::menu_click::MODE_CLONE;
use mako_world_v774::{
    AIR, BlockRegistry, Dimension, InventoryState, ItemRegistry,
    player_inventory_slot_to_menu_index,
};
use thiserror::Error;

use super::chests::{ChestStore, Storage, menu_of, stores_items};
use super::crafting::Crafting;
use super::doubled;
use super::item_data;
use super::mob_sounds::{GENERIC_BURN as SOUND_BURN, GENERIC_EXTINGUISH as SOUND_EXTINGUISH};
use super::mobs::SpawnLists;
use super::placement;
use super::recipes::{RecipeBook, UnlockEvent};
use super::registries;
use super::save::SaveTarget;
use super::stations::smithing::with_patterns;
use super::vitals::{Hazard, Vitals, VitalsChange};
use super::world::ServerWorld;
use crate::save::{GameMode, SaveError};

const MAX_EXPERIENCE: i32 = 100_000_000;
const BRAND_CHANNEL: &str = "minecraft:brand";
const MAX_BRAND_CHARS: usize = 256;
const FEATURE_VANILLA: &str = "minecraft:vanilla";
const LEVEL_EVENT_BLOCK_BREAK: i32 = 2001;
const CORE_PACK_NAMESPACE: &str = "minecraft";
const CORE_PACK_ID: &str = "core";
const GAME_VERSION: &str = "1.21.11";
const PREVIOUS_GAME_MODE_NONE: u8 = 255;
/// The entity event of a death (run 52141176816).
const EVENT_DEATH: i8 = 3;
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
const ACTION_SWAP_HANDS: i32 = 6;
const ACTION_PERFORM_RESPAWN: i32 = 0;
const ACTION_RELEASE_USE_ITEM: i32 = 5;
/// Player Abilities (minecraft.wiki/w/Java_Edition_protocol).
const ABILITY_FLYING: i8 = 0x02;
mod advancements;
mod attributes;
mod books;
#[cfg(test)]
mod command_block_tests;
mod command_blocks;
mod creative;
mod food;
mod held;
#[cfg(test)]
mod sign_tests;
mod signs;
mod tools;
mod use_blocks;
mod wear;
mod windows;

/// The sneak key in Player Input (minecraft.wiki/w/Java_Edition_protocol).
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
const CHEST_STORAGE_FIRST: usize = 9;
const CHEST_STORAGE_END: usize = 45;
const MAX_EDIT_DISTANCE_SQ: f64 = 8.0 * 8.0;
const COMMAND_STOP_SLEEPING: i32 = 0;
const COMMAND_START_GLIDING: i32 = 6;
const DATA_AIR: u8 = 1;
const DATA_SCORE: u8 = 18;
/// Entity event of a drowning hit (the recording), with its bubbles.
const EVENT_DROWN: i8 = 67;
const SOUND_CATEGORY_PLAYERS: i32 = 7;
/// A mob is credited with a death for this long after it last hurt the player.
const KILL_CREDIT_TICKS: u64 = 100;
/// Falls longer than this are "fell from a high place" (the Wiki's death messages).
const LONG_FALL: f64 = 5.0;

/// 140 ticks to freeze and a hit every 40 ticks: the Minecraft Wiki, "Freezing". The recording
/// (`1.21.11-freeze-edge`, `freeze_damage`) has the same, with 1 point per hit, the first hit 18
/// ticks after the counter was full, and 2 ticks of thaw per tick.
const FREEZE_TICKS: i32 = 140;
const FREEZE_DAMAGE_PERIOD: u64 = 40;
const FROZEN_TICKS_INDEX: u8 = 7;
/// The 1.21.11 registry id of the `freeze` damage type, as in the real server's packets.
const DAMAGE_FREEZE: i32 = 17;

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

/// How far around a player the server sends the world and lets it live, in chunks. The player's
/// Render Distance and Simulation Distance change it while the server runs.
#[derive(Debug)]
pub struct Distances {
    view: AtomicI32,
    simulation: AtomicI32,
}

impl Distances {
    pub fn new(view: i32, simulation: i32) -> Self {
        Self {
            view: AtomicI32::new(view),
            simulation: AtomicI32::new(simulation),
        }
    }

    pub fn set(&self, view: i32, simulation: i32) {
        self.view.store(view, Ordering::Relaxed);
        self.simulation.store(simulation, Ordering::Relaxed);
    }
}

/// The player's wish that the world stands still while the pause menu is open, and whether it does.
/// Somebody else who plays in it keeps it going.
#[derive(Debug, Default)]
pub struct Pause {
    wanted: AtomicBool,
    standing: AtomicBool,
}

impl Pause {
    pub fn want(&self, wanted: bool) {
        self.wanted.store(wanted, Ordering::Relaxed);
    }

    pub fn is_wanted(&self) -> bool {
        self.wanted.load(Ordering::Relaxed)
    }

    pub fn stands(&self) -> bool {
        self.standing.load(Ordering::Relaxed)
    }

    /// Tells whether the world stands still from now on, and gives back whether it did before.
    pub(super) fn set_standing(&self, standing: bool) -> bool {
        self.standing.swap(standing, Ordering::Relaxed)
    }
}

/// Chunks up to this far are sent the moment they are wanted, those beyond over the next ticks. For
/// a guest that is only when it comes into the world, not when it walks.
const AT_ONCE: i32 = 8;
const GUEST_AT_ONCE: i32 = 1;
/// How much of a tick the chunks beyond may take, and how many they are at most.
const STREAM_TIME: Duration = Duration::from_millis(10);
const GUEST_STREAM_TIME: Duration = Duration::from_millis(5);
const STREAM_CHUNKS: usize = 64;

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub brand: String,
    pub dimension: Dimension,
    pub view_distance: i32,
    /// Takes the place of `view_distance` where the player sets the distances.
    pub distances: Option<Arc<Distances>>,
    pub pause: Arc<Pause>,
    pub place_state: u32,
    pub item_blocks: HashMap<i32, u32>,
    pub motd: String,
    pub max_players: u32,
    pub game_mode: GameMode,
    /// Who dies here can only look on.
    pub hardcore: bool,
    /// The world allows commands.
    pub commands: bool,
    /// Singleplayer: whoever plays goes on as the one player of the world.
    pub one_player: bool,
    pub fall_reset_states: Arc<[u32]>,
    pub items: Arc<ItemRegistry>,
    pub blocks: Arc<BlockRegistry>,
    pub recipes: Arc<RecipeBook>,
    pub advancements: Arc<Advancements>,
    /// What may appear in each biome.
    pub spawns: Arc<SpawnLists>,
    /// What the real client has to be told of the game's own data. Without it only our own client
    /// can join.
    pub data: Option<Arc<GameData>>,
    /// Chest and barrel contents, shared by every session of the server.
    pub chests: Arc<Mutex<ChestStore>>,
    /// Map ids, shared by every session of the server.
    pub maps: Arc<Mutex<MapStore>>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            brand: "mako".into(),
            dimension: Dimension::OVERWORLD,
            view_distance: 8,
            distances: None,
            pause: Arc::default(),
            place_state: 1,
            item_blocks: HashMap::new(),
            motd: "Mako Client".into(),
            max_players: 8,
            game_mode: GameMode::Creative,
            hardcore: false,
            commands: false,
            one_player: false,
            fall_reset_states: Arc::from([]),
            items: Arc::new(ItemRegistry::empty()),
            blocks: Arc::new(BlockRegistry::empty()),
            recipes: Arc::new(RecipeBook::empty()),
            advancements: Arc::default(),
            spawns: Arc::default(),
            data: None,
            chests: Arc::new(Mutex::new(ChestStore::new())),
            maps: Arc::default(),
        }
    }
}

impl ServerConfig {
    /// The numbers under which clients know the entities.
    pub(super) fn entity_ids(&self) -> EntityIds {
        let data = self.data.as_ref();
        data.map_or_else(EntityIds::default, |data| data.entity_ids)
    }

    pub(super) fn view(&self) -> i32 {
        let live = self.distances.as_ref();
        live.map_or(self.view_distance, |d| d.view.load(Ordering::Relaxed))
    }

    /// How far things live around a player.
    pub fn simulation(&self) -> i32 {
        let live = self.distances.as_ref();
        live.map_or(self.view_distance, |d| d.simulation.load(Ordering::Relaxed))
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

#[cfg(test)]
pub(super) mod bed_tests;
mod beds;
mod body;
mod mode;
mod orders;
mod ping;

pub use body::Looks;
pub use mode::PlayerMode;

pub use beds::SleepConditions;

#[derive(Debug, Default)]
pub struct Output {
    pub own: Vec<Vec<u8>>,
    pub broadcast: Vec<Vec<u8>>,
    /// What everybody but this player gets.
    pub others: Vec<Vec<u8>>,
    pub pressed: Option<(BlockPos, u64)>,
    /// Items the player's actions put into the world.
    pub drops: Vec<ItemDrop>,
    /// What the player typed after a slash; the server runs it.
    pub command: Option<String>,
    /// The command came in the packet that has no room for signatures.
    pub bare_command: bool,
    /// What the player typed without a slash; the server hands it on.
    pub line: Option<String>,
    /// A difficulty the player chose in the options; the server applies it.
    pub difficulty: Option<super::mobs::Difficulty>,
    /// A bed the player used; the server knows the time and the monsters.
    pub bed: Option<BlockPos>,
    /// A block the player broke; others may have its window open.
    pub broken: Option<BlockPos>,
    /// Something hurt a sleeping player, who has to get up.
    pub woken: bool,
}

impl Output {
    pub fn send<P: Packet>(&mut self, packet: &P) -> Result<(), SessionError> {
        self.own.push(packet.encode()?);
        Ok(())
    }

    pub fn send_others<P: Packet>(&mut self, packet: &P) -> Result<(), SessionError> {
        self.others.push(packet.encode()?);
        Ok(())
    }

    pub fn send_all<P: Packet>(&mut self, packet: &P) -> Result<(), SessionError> {
        self.broadcast.push(packet.encode()?);
        Ok(())
    }

    /// Sends all slots of a window. When their data does not fit into one packet, the stacks with
    /// the most of it go without.
    fn send_window(&mut self, mut window: ContainerSetContent) -> Result<(), SessionError> {
        let mut payload = window.encode()?;
        if payload.len() > MAX_FRAME_LEN {
            let carried = std::iter::once(&mut window.carried_item);
            for stack in window.items.iter_mut().chain(carried) {
                if data_size(stack).is_none_or(|size| size > MAX_FRAME_LEN / MOST_WINDOW_SLOTS) {
                    stack.added.clear();
                    stack.removed.clear();
                }
            }
            payload = window.encode()?;
        }
        self.own.push(payload);
        Ok(())
    }
}

/// More than any window has slots, the player's own and the cursor included.
const MOST_WINDOW_SLOTS: usize = 128;
/// How much a stack may take that a guest makes in Creative. Everybody gets it in one packet when it
/// lies on the ground, and a packet to the owner holds 2 MiB. A full book in any script fits.
const MAX_GUEST_STACK: usize = 512 * 1024;

fn data_size(stack: &Slot) -> Option<usize> {
    let mut bytes = Vec::new();
    stack.write(&mut bytes).ok()?;
    Some(bytes.len())
}

/// The level and the progress to the next one for a total of experience points: the next level
/// costs 2L+7 points up to level 15, 5L-38 up to level 30 and 9L-158 beyond (Wiki: Experience).
pub fn experience_level(total: i32) -> (i32, f32) {
    let mut level = 0;
    let mut left = total.max(0);
    loop {
        let need = match level {
            0..=14 => 2 * level + 7,
            15..=29 => 5 * level - 38,
            _ => 9 * level - 158,
        };
        if left < need {
            return (level, left as f32 / need as f32);
        }
        left -= need;
        level += 1;
    }
}

#[derive(Debug)]
pub struct Session {
    config: ServerConfig,
    /// Joined through the open door of somebody else's world.
    guest: bool,
    /// Who that is, once it has logged in (`guests.rs`).
    identity: Option<Guest>,
    skin: Vec<ProfileProperty>,
    /// The world's difficulty, for the join stream.
    difficulty: u8,
    /// The mob that last hurt the player (entity type name, such as `zombie`) and when.
    attacker: Option<(&'static str, u64)>,
    score: i32,
    sleep: Option<beds::Sleep>,
    /// The world's game mode, or the one a command or a hardcore death gave the player.
    mode: PlayerMode,
    previous_mode: Option<PlayerMode>,
    /// Whose player file this is, when it is not the one of the account.
    file: Option<u128>,
    bed_spawn: Option<[i32; 3]>,
    phase: Phase,
    uuid: u128,
    name: String,
    client_view_distance: i8,
    looks: Looks,
    /// What the player wants to see of the chat, as the Client Information packet numbers it.
    chat_mode: i32,
    client_brand: Option<String>,
    entity_id: i32,
    position: [f64; 3],
    yaw: f32,
    pitch: f32,
    sneaking: bool,
    on_ground: bool,
    center: (i32, i32),
    radius: i32,
    simulation: i32,
    loaded: HashSet<(i32, i32)>,
    next_teleport: i32,
    inventory: InventoryState,
    crafting: Crafting,
    book: [BookSetting; 4],
    /// Which recipes of the book the player has unlocked (book index).
    unlocked: Vec<bool>,
    /// The recipe names the player data holds; `None` for a world saved before unlocks
    /// existed (every recipe stays unlocked there).
    saved_recipes: Option<Vec<String>>,
    reached: advancements::Reached,
    had_save: bool,
    /// Hash of the item ids in the inventory, to notice a change.
    inventory_signature: u64,
    chest: Option<(i32, Storage)>,
    window_kind: i32,
    drag: Option<(i8, Vec<usize>)>,
    /// The sign whose editor the player has open.
    sign: Option<BlockPos>,
    vitals: Vitals,
    sprinting: bool,
    body: body::Body,
    ping: ping::Ping,
    xp_total: i32,
    pending_orb: Option<([f64; 3], i32)>,
    last_move: Option<[f64; 3]>,
    online: usize,
    world_age: i64,
    time_of_day: i64,
    ticks: u64,
    /// Ticks spent freezing in powder snow, 0 to 140 (entity data 7).
    frozen: i32,
    attributes: attributes::Attributes,
    /// The slots of armour that wore and that the player has not been told of.
    worn_out: Vec<usize>,
    digging: Option<(BlockPos, u64)>,
    eating: Option<food::Eating>,
    /// Falls by one with every tick (`creative.rs`).
    throw_haste: u32,
    rng: Rng,
}

impl Session {
    /// Names the mob behind the damage that follows, for the death message.
    pub fn set_killer(&mut self, killer: Option<&'static str>) {
        if let Some(name) = killer {
            self.attacker = Some((name, self.ticks));
        }
    }

    /// The message of the death screen (the language file resolves the keys). A mob that hurt
    /// the player in the last five seconds is named even when something else kills.
    fn death_message(&self, cause: i32, fall: f64) -> Nbt {
        use super::mobs::{
            DAMAGE_EXPLOSION, DAMAGE_LIGHTNING, DAMAGE_MOB_ATTACK, DAMAGE_MOB_PROJECTILE,
        };
        let victim = self.chat_name();
        let killer = self
            .attacker
            .filter(|&(_, at)| self.ticks.saturating_sub(at) <= KILL_CREDIT_TICKS)
            .map(|(name, _)| {
                Nbt::Compound(vec![(
                    "translate".into(),
                    Nbt::String(format!("entity.minecraft.{name}")),
                )])
            });
        let hazard = [
            Hazard::Fall,
            Hazard::Drown,
            Hazard::Lava,
            Hazard::InFire,
            Hazard::OnFire,
            Hazard::Starve,
            Hazard::Cactus,
            Hazard::InWall,
            Hazard::Void,
        ]
        .into_iter()
        .find(|hazard| hazard.damage_type() == cause);
        let (mut key, mob_cause) = match cause {
            DAMAGE_MOB_ATTACK => ("death.attack.mob".to_string(), true),
            DAMAGE_MOB_PROJECTILE => ("death.attack.arrow".to_string(), true),
            DAMAGE_EXPLOSION if killer.is_some() => {
                ("death.attack.explosion.player".to_string(), true)
            }
            DAMAGE_EXPLOSION => ("death.attack.explosion".to_string(), false),
            DAMAGE_LIGHTNING => ("death.attack.lightningBolt".to_string(), false),
            _ => {
                let key = match hazard {
                    Some(Hazard::Fall) if fall > LONG_FALL => "death.fell.accident.generic",
                    Some(Hazard::Fall) => "death.attack.fall",
                    Some(Hazard::Drown) => "death.attack.drown",
                    Some(Hazard::Lava) => "death.attack.lava",
                    Some(Hazard::InFire) => "death.attack.inFire",
                    Some(Hazard::OnFire) => "death.attack.onFire",
                    Some(Hazard::Starve) => "death.attack.starve",
                    Some(Hazard::Cactus) => "death.attack.cactus",
                    Some(Hazard::InWall) => "death.attack.inWall",
                    Some(Hazard::Void) => "death.attack.outOfWorld",
                    None if cause == super::mobs::DAMAGE_GENERIC_KILL => "death.attack.genericKill",
                    None => "death.attack.generic",
                };
                (key.to_string(), false)
            }
        };
        let mut with = vec![victim];
        if let Some(killer) = killer {
            if !mob_cause {
                key = match key.as_str() {
                    "death.fell.accident.generic" => "death.fell.assist".to_string(),
                    _ => format!("{key}.player"),
                };
            }
            with.push(killer);
        }
        Nbt::Compound(vec![
            ("translate".into(), Nbt::String(key)),
            ("with".into(), Nbt::List(with)),
        ])
    }

    fn send_death(&mut self, cause: i32, fall: f64, out: &mut Output) -> Result<(), SessionError> {
        let message = self.death_message(cause, fall);
        out.send_all(&mako_protocol::v774::entities::clientbound::EntityEvent {
            entity_id: self.entity_id,
            status: EVENT_DEATH,
        })?;
        out.send(&mako_protocol::v774::hud::clientbound::PlayerCombatKill {
            player_id: self.entity_id,
            message: message.clone(),
        })?;
        out.send_all(&play_cb::SystemChat {
            content: message,
            action_bar: false,
        })?;
        self.attacker = None;
        Ok(())
    }

    /// The player's air (index 1) and score (index 18). `body.rs` has what others see.
    fn send_data(
        &mut self,
        index: u8,
        value: EntityDataValue,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let packet = SetEntityData {
            entity_id: self.entity_id,
            entries: vec![EntityDataEntry { index, value }],
        };
        out.send_all(&packet)
    }

    /// Water, lava, fire, cactus, walls and the void, once a tick.
    pub fn environment_tick(
        &mut self,
        world: &mut ServerWorld,
        raining: bool,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if !self.vulnerable() {
            return Ok(());
        }
        let around =
            super::environment::surroundings(world, &self.config.blocks, self.position, raining);
        let (points, toughness) = self.armour();
        let tick = self.vitals.environment(around, |hazard, amount| {
            if hazard.armoured() {
                super::mobs::armour_reduction(amount, points, toughness)
            } else {
                amount
            }
        });
        if tick.air_changed {
            self.send_data(DATA_AIR, EntityDataValue::Int(self.vitals.air), out)?;
        }
        if tick.extinguished {
            self.play_sound(SOUND_EXTINGUISH, 0.7, 1.6, out);
        }
        if let Some((hazard, amount)) = tick.armoured {
            self.wear_armour(amount, hazard.damage_type(), out)?;
        }
        let Some((hazard, change)) = tick.damage else {
            return Ok(());
        };
        if matches!(hazard, Hazard::Lava) {
            let pitch = 2.0 + self.rng.unit() as f32 * 0.4;
            self.play_sound(SOUND_BURN, 0.4, pitch, out);
        }
        self.send_hurt(hazard, change, 0.0, out)
    }

    pub fn set_difficulty(&mut self, difficulty: u8) {
        self.difficulty = difficulty.min(3);
    }

    /// Somebody who joined the open world of another player.
    pub(super) fn guest(mut config: ServerConfig, guests: Guests, identity: Option<Guest>) -> Self {
        config.one_player = false;
        config.commands = guests.commands;
        Self {
            mode: guests.mode,
            guest: true,
            identity,
            ..Self::new(config)
        }
    }

    pub fn is_guest(&self) -> bool {
        self.guest
    }

    pub fn one_player(&self) -> bool {
        self.config.one_player
    }

    pub fn may_command(&self) -> bool {
        self.config.commands
    }

    pub(super) fn identity(&self) -> Option<&Guest> {
        self.identity.as_ref()
    }

    /// The skin of a guest with an account, signed by Mojang.
    pub(super) fn properties(&self) -> &[ProfileProperty] {
        self.identity
            .as_ref()
            .map_or(&self.skin, |guest| &guest.properties)
    }

    /// The same for the player whose world it is.
    pub(super) fn set_skin(&mut self, skin: Vec<ProfileProperty>) {
        self.skin = skin;
    }

    pub fn latency(&self) -> i32 {
        self.ping.latency()
    }

    /// Asks the player whether it is still there.
    pub fn ask_alive(&mut self, id: i64, out: &mut Output) -> Result<(), SessionError> {
        self.ping.ask(id, Instant::now());
        out.send(&play_cb::KeepAlive { id })
    }

    pub fn new(config: ServerConfig) -> Self {
        let mode = PlayerMode::from(config.game_mode);
        Self {
            guest: false,
            identity: None,
            skin: Vec::new(),
            crafting: Crafting::new(config.maps.clone()),
            config,
            difficulty: 2,
            attacker: None,
            score: 0,
            sleep: None,
            mode,
            previous_mode: None,
            file: None,
            bed_spawn: None,
            phase: Phase::Handshake,
            uuid: 0,
            name: String::new(),
            client_view_distance: 8,
            looks: Looks::default(),
            chat_mode: 0,
            client_brand: None,
            entity_id: 1,
            position: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            on_ground: false,
            center: (0, 0),
            radius: 0,
            simulation: 0,
            loaded: HashSet::new(),
            next_teleport: 1,
            inventory: InventoryState::default(),
            book: [BookSetting::default(); 4],
            unlocked: Vec::new(),
            saved_recipes: None,
            reached: Default::default(),
            had_save: false,
            inventory_signature: 0,
            chest: None,
            sign: None,
            vitals: Vitals::new(),
            sprinting: false,
            body: Default::default(),
            ping: Default::default(),
            xp_total: 0,
            pending_orb: None,
            last_move: None,
            online: 0,
            world_age: 0,
            time_of_day: 1000,
            ticks: 0,
            frozen: 0,
            attributes: Default::default(),
            worn_out: Vec::new(),
            digging: None,
            eating: None,
            throw_haste: 0,
            window_kind: 0,
            drag: None,
            rng: Rng::new(0),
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

    /// Whether this player can be hurt: survival and alive.
    pub fn vulnerable(&self) -> bool {
        self.phase == Phase::Play && self.mode.mortal() && !self.vitals.dead
    }

    /// Whose player file this player goes on with.
    pub fn file(&self) -> u128 {
        self.file.unwrap_or(self.uuid)
    }

    pub fn set_file(&mut self, player: u128) {
        self.file = Some(player);
    }

    pub fn is_spectator(&self) -> bool {
        self.mode == PlayerMode::Spectator
    }

    pub fn mode(&self) -> PlayerMode {
        self.mode
    }

    pub fn looks(&self) -> Looks {
        self.looks
    }

    pub fn chat_mode(&self) -> i32 {
        self.chat_mode
    }

    /// The name of the item in the main hand.
    pub fn held_item_name(&self) -> Option<String> {
        let held = self.inventory.held_item();
        if held.is_empty() {
            return None;
        }
        let index = u16::try_from(held.item_id).ok()?;
        self.config.items.name(index).map(str::to_owned)
    }

    /// The level of an enchantment, by its number in the client's list, on the item in the main hand.
    pub fn held_enchantment(&self, enchantment: i32) -> i32 {
        let list = self.inventory.held_item().enchantments();
        let found = list.and_then(|list| list.iter().find(|(id, _)| *id == enchantment));
        found.map_or(0, |(_, level)| *level)
    }

    pub fn is_sprinting(&self) -> bool {
        self.sprinting
    }

    /// Whether the player is in the air with a fall under way (for critical hits).
    pub fn is_falling(&self) -> bool {
        !self.on_ground && self.vitals.fall_distance > 0.0
    }

    pub fn bed_spawn(&self) -> Option<[i32; 3]> {
        self.bed_spawn
    }

    pub fn score(&self) -> i32 {
        self.score
    }

    pub fn experience_total(&self) -> i32 {
        self.xp_total
    }

    /// Hurts the player as a mob or a blast does: `amount` is the damage before armour, which takes
    /// its share and wears.
    pub(super) fn take_hit(
        &mut self,
        amount: f32,
        event: hud_cb::DamageEvent,
        knockback: Option<[f64; 3]>,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let damage_type = event.source_type_id;
        if !self.vulnerable() || !super::mobs::armour_applies(damage_type) {
            return self.take_damage(amount, Some(event), knockback, out);
        }
        let (points, toughness) = self.armour();
        let left = super::mobs::armour_reduction(amount, points, toughness);
        let counted = self.vitals.counted(amount);
        self.wear_armour(counted, damage_type, out)?;
        self.take_damage(left, Some(event), knockback, out)?;
        self.vitals.hit_before_armour(amount);
        Ok(())
    }

    /// Hurts the player. `event` is the damage event for everyone, `knockback` the motion the
    /// player receives.
    pub fn take_damage(
        &mut self,
        amount: f32,
        event: Option<hud_cb::DamageEvent>,
        knockback: Option<[f64; 3]>,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if !self.vulnerable() {
            return Ok(());
        }
        let change = self.vitals.damage(amount);
        if !change.damaged {
            return Ok(());
        }
        self.vitals.hurt_exhausts();
        out.woken |= self.sleep.is_some();
        let cause = event.map_or(super::mobs::DAMAGE_GENERIC, |e| e.source_type_id);
        if let Some(event) = event {
            out.send_all(&event)?;
        }
        if let Some(velocity) = knockback {
            out.send(&SetEntityMotion {
                entity_id: self.entity_id,
                velocity: LpVec3(velocity),
            })?;
        }
        if change.vitals_changed {
            self.send_health(out)?;
        }
        if change.died {
            self.send_death(cause, 0.0, out)?;
            self.drop_inventory(out)?;
        }
        Ok(())
    }

    fn play_sound(&mut self, id: i32, volume: f32, pitch: f32, out: &mut Output) {
        let seed = (self.rng.unit() * f64::from(u32::MAX)) as i64;
        out.broadcast.extend(super::mobs::sound_payload(
            id,
            SOUND_CATEGORY_PLAYERS,
            self.position,
            volume,
            pitch,
            seed,
        ));
    }

    /// Armour points and toughness of what the player wears (menu slots 5 to 8).
    pub fn armour(&self) -> (f32, f32) {
        let mut total = (0.0, 0.0);
        for slot in &self.inventory.player_slots[5..9] {
            let Some(name) = u16::try_from(slot.item_id)
                .ok()
                .filter(|_| !slot.is_empty())
                .and_then(|id| self.config.items.name(id))
            else {
                continue;
            };
            let (points, toughness) = super::mobs::armour_piece(name);
            total.0 += points;
            total.1 += toughness;
        }
        total
    }

    /// Gives experience points and sends the new bar.
    pub fn add_experience(&mut self, points: i32, out: &mut Output) -> Result<(), SessionError> {
        self.xp_total = self
            .xp_total
            .saturating_add(points.max(0))
            .min(i32::MAX / 2);
        self.score = self.score.saturating_add(points.max(0));
        self.send_data(DATA_SCORE, EntityDataValue::Int(self.score), out)?;
        self.send_experience(out)
    }

    fn send_experience(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let (level, progress) = experience_level(self.xp_total);
        out.send(&play_cb::SetExperience {
            progress,
            level,
            total: self.xp_total,
        })
    }

    pub(super) fn attacked(&mut self) {
        if self.mode.mortal() {
            self.vitals.attacked();
        }
    }

    pub fn inventory(&self) -> &InventoryState {
        &self.inventory
    }

    pub fn loaded_chunks(&self) -> usize {
        self.loaded.len()
    }

    pub fn tick(&mut self, out: &mut Output) -> Result<(), SessionError> {
        self.ticks += 1;
        self.throw_haste = self.throw_haste.saturating_sub(1);
        if self.phase == Phase::Play {
            self.check_recipe_unlocks(out)?;
            self.tick_advancements(out)?;
            self.tick_eating(out)?;
            self.close_far_window(out)?;
        }
        if self.phase != Phase::Play || !self.mode.mortal() {
            return Ok(());
        }
        let change = self.vitals.tick(self.difficulty);
        if change.damaged {
            self.send_hurt(Hazard::Starve, change, 0.0, out)
        } else if change.vitals_changed {
            self.send_health(out)
        } else {
            Ok(())
        }
    }

    /// One tick of freezing, after [`Self::tick`]: the counter rises in powder snow and drains
    /// by 2 outside it, slows the walk through the movement speed attribute, and hurts every 40
    /// ticks once full. Any piece of leather armour keeps it at 0. Counter, modifier and damage
    /// packets are the real server's (`1.21.11-freeze-edge`).
    pub fn tick_freezing(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if self.phase != Phase::Play || self.vitals.dead {
            return Ok(());
        }
        let frozen = if !self.wears_leather() && self.touches_powder_snow(world) {
            (self.frozen + 1).min(FREEZE_TICKS)
        } else {
            (self.frozen - 2).max(0)
        };
        if frozen != self.frozen {
            self.frozen = frozen;
            self.send_frozen(out)?;
        }
        if frozen == FREEZE_TICKS
            && self.ticks.is_multiple_of(FREEZE_DAMAGE_PERIOD)
            && self.vulnerable()
        {
            let event = hud_cb::DamageEvent {
                entity_id: self.entity_id,
                source_type_id: DAMAGE_FREEZE,
                source_cause_id: None,
                source_direct_id: None,
                source_position: None,
            };
            self.take_damage(1.0, Some(event), Some(super::vitals::HURT_MOTION), out)?;
        }
        Ok(())
    }

    fn send_frozen(&mut self, out: &mut Output) -> Result<(), SessionError> {
        out.send(&SetEntityData {
            entity_id: self.entity_id,
            entries: vec![EntityDataEntry {
                index: FROZEN_TICKS_INDEX,
                value: EntityDataValue::Int(self.frozen),
            }],
        })?;
        self.tell_attributes(true, out)
    }

    fn wears_leather(&self) -> bool {
        self.inventory.player_slots[5..9].iter().any(|slot| {
            !slot.is_empty()
                && u16::try_from(slot.item_id)
                    .ok()
                    .and_then(|id| self.config.items.name(id))
                    .is_some_and(|name| {
                        name.trim_start_matches("minecraft:")
                            .starts_with("leather_")
                    })
        })
    }

    /// Whether the body (0.6 wide, 1.8 tall) is inside a powder snow block.
    fn touches_powder_snow(&self, world: &mut ServerWorld) -> bool {
        const EPS: f64 = 1.0e-5;
        let [x, y, z] = self.position;
        let span = |low: f64, high: f64| (low + EPS).floor() as i32..=(high - EPS).floor() as i32;
        for by in span(y, y + 1.8) {
            for bz in span(z - 0.3, z + 0.3) {
                for bx in span(x - 0.3, x + 0.3) {
                    let name = world
                        .block(bx, by, bz)
                        .and_then(|state| self.config.blocks.block_name(state));
                    if name == Some("minecraft:powder_snow") {
                        return true;
                    }
                }
            }
        }
        false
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
        let mut start = LoginStart::decode(payload)?;
        if self.guest {
            // What the guest itself says could be anybody's name and id.
            let guest = self.identity.as_ref().ok_or(self.unexpected(id))?;
            (start.name, start.uuid) = (guest.name.clone(), guest.uuid);
        }
        out.send(&LoginSuccess {
            uuid: start.uuid,
            name: start.name.clone(),
            properties: self.properties().to_vec(),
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
                self.looks = Looks::of(&info);
                self.chat_mode = info.chat_mode;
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
                let data = self.config.data.as_deref();
                for registry in registries::registries(self.config.dimension, data) {
                    out.send(&cfg_cb::RegistryData { registry })?;
                }
                out.send(&cfg_cb::UpdateTags {
                    registries: data.map(|data| data.tags.clone()).unwrap_or_default(),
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

    fn spawn_info(&self, world: &ServerWorld) -> SpawnInfo {
        SpawnInfo {
            dimension_type: 0,
            dimension: registries::OVERWORLD.into(),
            hashed_seed: world.hashed_seed(),
            game_mode: self.mode.id() as i8,
            previous_game_mode: self
                .previous_mode
                .map_or(PREVIOUS_GAME_MODE_NONE, PlayerMode::id),
            debug: false,
            flat: world.is_flat(),
            death: None,
            portal_cooldown: 0,
            sea_level: self.config.dimension.min_y + 63,
        }
    }

    fn restore(&mut self, save: &SaveTarget) -> Result<(), SaveError> {
        let Some(data) = save.load_player(self.file())? else {
            self.vitals.dead = self.config.hardcore && save.meta.over;
            if self.vitals.dead {
                self.vitals.health = 0.0;
            }
            return Ok(());
        };
        self.had_save = true;
        let saved = data.mode.and_then(|id| PlayerMode::from_id(i32::from(id)));
        if data.spectator && self.config.hardcore {
            self.mode = PlayerMode::Spectator;
        } else if let Some(mode) = saved {
            self.mode = mode;
        }
        self.saved_recipes = data.recipes.clone();
        self.restore_advancements(data.advancements.clone());
        if let Some(position) = &data.position {
            self.position = [position.x, position.y, position.z];
            self.yaw = position.yaw;
            self.pitch = position.pitch;
        }
        if let Some(vitals) = &data.vitals {
            self.vitals = Vitals::from_saved(vitals, data.dead);
        }
        self.xp_total = data.experience.clamp(0, MAX_EXPERIENCE);
        self.score = data.score.max(0);
        self.bed_spawn = data.bed;
        for slot in &data.inventory {
            let Ok(slot_index) = i32::try_from(slot.slot) else {
                continue;
            };
            let Some(menu) = player_inventory_slot_to_menu_index(slot_index) else {
                continue;
            };
            if let Some(stack) = item_data::from_saved(&slot.stack, &save.items) {
                self.inventory.player_slots[menu] = stack;
            }
        }
        self.inventory.set_held_slot(data.selected as i32);
        Ok(())
    }

    fn enter_play(
        &mut self,
        world: &mut ServerWorld,
        save: Option<&SaveTarget>,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        self.radius = self.wanted_radius();
        self.simulation = match &self.config.distances {
            Some(_) => self.config.simulation().clamp(2, 32),
            None => self.radius,
        };
        self.position = world.spawn_point();
        if let Some(save) = save
            && let Err(error) = self.restore(save)
        {
            // With an empty inventory the player would lose the one in the file at the next save.
            log::error!("{} cannot play: {error}", self.name);
            let reason = format!("Your items were not loaded: {error}");
            out.own.extend(goodbye(Phase::Play, &reason));
            self.phase = Phase::Closed;
            return Ok(());
        }
        if !self.had_save {
            self.position = self.free_spawn(world);
        }
        self.center = (
            (self.position[0].floor() as i32) >> 4,
            (self.position[2].floor() as i32) >> 4,
        );
        out.send(&play_cb::Login {
            entity_id: self.entity_id,
            hardcore: self.config.hardcore,
            world_names: vec![registries::OVERWORLD.into()],
            max_players: 20,
            view_distance: self.radius,
            simulation_distance: self.simulation,
            reduced_debug_info: false,
            respawn_screen: true,
            limited_crafting: false,
            spawn: self.spawn_info(world),
            enforces_secure_chat: false,
        })?;
        // The client starts on the first slot.
        out.send(&play_cb::SetHeldSlot {
            slot: i32::from(self.inventory.held_slot),
        })?;
        self.send_recipe_book(out)?;
        self.send_cooking_inputs(out)?;
        self.spawn_tail(world, out)
    }

    /// What the player knows at join: the saved list, or what the rules unlock for the items
    /// in the inventory. Without rules (no advancement data) and in worlds saved before
    /// unlocks existed, every recipe is known, like after `/recipe give @s *`.
    fn start_unlocks(&mut self) {
        let book = self.config.recipes.clone();
        let all = !book.has_unlock_rules() || (self.had_save && self.saved_recipes.is_none());
        self.unlocked = vec![all; book.len()];
        if all {
            return;
        }
        if let Some(names) = &self.saved_recipes {
            for name in names {
                if let Some(index) = book.index_of(name) {
                    self.unlocked[index] = true;
                }
            }
        } else {
            for index in book.unlocked_by(&self.unlocked, UnlockEvent::Tick) {
                self.unlocked[index] = true;
            }
        }
        let have = self.inventory_items();
        for index in book.unlocked_by(&self.unlocked, UnlockEvent::Inventory(&have)) {
            self.unlocked[index] = true;
        }
        self.inventory_signature = self.signature();
    }

    /// The item id of every occupied slot of the player's own inventory (main, hotbar, armor,
    /// off hand; not the crafting grid or the cursor).
    fn inventory_items(&self) -> Vec<i32> {
        self.inventory
            .player_slots
            .iter()
            .skip(5)
            .filter(|slot| !slot.is_empty())
            .map(|slot| slot.item_id)
            .collect()
    }

    fn signature(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for slot in self.inventory.player_slots.iter().skip(5) {
            let id = if slot.is_empty() { -1 } else { slot.item_id };
            hash = (hash ^ (id as u32 as u64)).wrapping_mul(0x0100_0000_01b3);
        }
        hash
    }

    fn check_recipe_unlocks(&mut self, out: &mut Output) -> Result<(), SessionError> {
        if self.unlocked.iter().all(|&known| known) {
            return Ok(());
        }
        let signature = self.signature();
        if signature == self.inventory_signature {
            return Ok(());
        }
        self.inventory_signature = signature;
        let have = self.inventory_items();
        let fresh = self
            .config
            .recipes
            .unlocked_by(&self.unlocked, UnlockEvent::Inventory(&have));
        self.send_unlocked(fresh, out)
    }

    /// Boats unlock when the player enters water (`minecraft:enter_block` with water, the real
    /// advancement files).
    fn check_water_unlocks(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if self.unlocked.iter().all(|&known| known) {
            return Ok(());
        }
        let state = world.block(
            self.position[0].floor() as i32,
            self.position[1].floor() as i32,
            self.position[2].floor() as i32,
        );
        let in_water = state
            .and_then(|state| self.config.blocks.short_name(state))
            .is_some_and(|name| name == "water");
        if !in_water {
            return Ok(());
        }
        let fresh = self
            .config
            .recipes
            .unlocked_by(&self.unlocked, UnlockEvent::Water);
        self.send_unlocked(fresh, out)
    }

    /// Unlocks recipes and tells the client (flags 3: notification and highlight, as the real
    /// server's `recipe_book_add`).
    fn send_unlocked(&mut self, fresh: Vec<usize>, out: &mut Output) -> Result<(), SessionError> {
        let mut entries = Vec::new();
        for index in fresh {
            if let Some(known) = self.unlocked.get_mut(index)
                && !*known
                && let Some(entry) = self.config.recipes.entry(index, 3)
            {
                *known = true;
                entries.push(entry);
            }
        }
        if entries.is_empty() {
            return Ok(());
        }
        out.send(&RecipeBookAdd {
            entries: with_patterns(entries, &self.config),
            replace: false,
        })
    }

    /// The names of the unlocked recipes for the player data; `None` while everything is known.
    pub fn unlocked_recipe_names(&self) -> Option<Vec<String>> {
        if self.unlocked.iter().all(|&known| known) {
            return None;
        }
        Some(
            self.unlocked
                .iter()
                .enumerate()
                .filter(|(_, known)| **known)
                .filter_map(|(index, _)| self.config.recipes.name_of(index))
                .map(str::to_string)
                .collect(),
        )
    }

    fn send_recipe_book(&mut self, out: &mut Output) -> Result<(), SessionError> {
        if self.config.recipes.is_empty() {
            return Ok(());
        }
        self.start_unlocks();
        out.send(&RecipeBookSettings { books: self.book })?;
        out.send(&RecipeBookAdd {
            entries: with_patterns(
                self.config.recipes.entries_of(&self.unlocked, 0),
                &self.config,
            ),
            replace: true,
        })
    }

    fn spawn_tail(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let spawn = world.spawn_point();
        out.send(&super::server::commands::tree(self.config.commands))?;
        // Permission level 4 or 0, as the real server tells it (`1.21.11-own-commands`).
        out.send(&EntityEvent {
            entity_id: self.entity_id,
            status: if self.config.commands { 28 } else { 24 },
        })?;
        out.send(&mako_protocol::v774::hud::clientbound::ChangeDifficulty {
            difficulty: i32::from(self.difficulty),
            locked: false,
        })?;
        out.send(&play_cb::PlayerAbilities {
            flags: self.mode.abilities(false),
            flying_speed: 0.05,
            walking_speed: 0.1,
        })?;
        if self.mode.mortal() {
            self.send_health(out)?;
            if self.score > 0 {
                self.send_data(DATA_SCORE, EntityDataValue::Int(self.score), out)?;
            }
            if self.vitals.air < super::vitals::MAX_AIR {
                self.send_data(DATA_AIR, EntityDataValue::Int(self.vitals.air), out)?;
            }
            self.send_experience(out)?;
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
        out.send_window(ContainerSetContent {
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

    /// What the real server sends when the world hurts a player.
    fn send_hurt(
        &mut self,
        hazard: Hazard,
        change: VitalsChange,
        fall: f64,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        out.send_all(&hud_cb::DamageEvent {
            entity_id: self.entity_id,
            source_type_id: hazard.damage_type(),
            source_cause_id: None,
            source_direct_id: None,
            source_position: None,
        })?;
        // Every hurt but drowning marks the player, and the server then sends its own motion
        // for the player: the real client's walk stops dead on the tick after a fall damage
        // (`1.21.11-fall`).
        if hazard != Hazard::Drown {
            let velocity = if hazard == Hazard::Lava {
                super::vitals::LAVA_HURT_MOTION
            } else {
                super::vitals::HURT_MOTION
            };
            out.send(&SetEntityMotion {
                entity_id: self.entity_id,
                velocity: LpVec3(velocity),
            })?;
        } else {
            out.send_all(&EntityEvent {
                entity_id: self.entity_id,
                status: EVENT_DROWN,
            })?;
        }
        self.send_health(out)?;
        if change.died {
            self.send_death(hazard.damage_type(), fall, out)?;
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
        if self.config.hardcore {
            self.previous_mode = Some(self.mode);
            self.mode = PlayerMode::Spectator;
        }
        self.frozen = 0;
        self.attributes.begin();
        self.new_body();
        self.xp_total = 0;
        self.score = 0;
        self.attacker = None;
        (self.position, self.yaw) = self.respawn_place(world, out)?;
        self.pitch = 0.0;
        self.center = (
            (self.position[0].floor() as i32) >> 4,
            (self.position[2].floor() as i32) >> 4,
        );
        self.loaded.clear();
        self.last_move = None;
        // The client goes back to the first slot by itself; the real server doesn't tell it to
        // (`1.21.11-own-worlds/respawn.json`).
        self.inventory.set_held_slot(0);
        out.send(&play_cb::Respawn {
            spawn: self.spawn_info(world),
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

    /// The distance the player set, or the server's, no more than the client asked for at login.
    fn wanted_radius(&self) -> i32 {
        let view = self.config.view().clamp(2, 32);
        if self.config.distances.is_some() && !self.guest {
            return view;
        }
        view.min(i32::from(self.client_view_distance).max(2))
    }

    /// Follows the player's distances and sends some of the chunks that are still missing.
    pub fn follow_distances(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if self.phase != Phase::Play || self.config.distances.is_none() {
            return Ok(());
        }
        let radius = self.wanted_radius();
        if radius != self.radius {
            self.radius = radius;
            out.send(&play_cb::SetChunkCacheRadius {
                view_distance: radius,
            })?;
            self.stream_chunks(world, out)?;
        }
        let simulation = self.config.simulation().clamp(2, 32);
        if simulation != self.simulation {
            self.simulation = simulation;
            out.send(&play_cb::SetSimulationDistance {
                distance: simulation,
            })?;
        }
        let side = 2 * self.radius as usize + 1;
        if self.loaded.len() >= side * side {
            return Ok(());
        }
        let (cx, cz) = self.center;
        let r = self.radius;
        let mut missing: Vec<(i32, i32)> = (cx - r..=cx + r)
            .flat_map(|x| (cz - r..=cz + r).map(move |z| (x, z)))
            .filter(|chunk| !self.loaded.contains(chunk))
            .collect();
        missing.sort_by_key(|&(x, z)| (x - cx).pow(2) + (z - cz).pow(2));
        let time = if self.guest {
            GUEST_STREAM_TIME
        } else {
            STREAM_TIME
        };
        let begun = Instant::now();
        let mut size = 0;
        out.send(&play_cb::ChunkBatchStart)?;
        for (x, z) in missing.into_iter().take(STREAM_CHUNKS) {
            out.send(&world.chunk_packet(x, z))?;
            self.loaded.insert((x, z));
            size += 1;
            if begun.elapsed() >= time {
                break;
            }
        }
        out.send(&play_cb::ChunkBatchFinished { size })
    }

    /// Whether all new chunks come over the next ticks while the player walks.
    fn is_streamed(&self) -> bool {
        self.guest && self.config.distances.is_some()
    }

    fn unload_chunks(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let (cx, cz) = self.center;
        let r = self.radius;
        let far = |&(x, z): &(i32, i32)| (x - cx).abs().max((z - cz).abs()) > r;
        let mut stale: Vec<(i32, i32)> = self.loaded.iter().copied().filter(far).collect();
        stale.sort_unstable();
        for (x, z) in stale {
            self.loaded.remove(&(x, z));
            out.send(&UnloadChunk { x, z })?;
        }
        Ok(())
    }

    fn stream_chunks(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        self.unload_chunks(out)?;
        let (cx, cz) = self.center;
        let r = self.radius;
        let mut wanted = Vec::new();
        for dx in -r..=r {
            for dz in -r..=r {
                wanted.push((cx + dx, cz + dz));
            }
        }
        wanted.sort_by_key(|&(x, z)| (x - cx).pow(2) + (z - cz).pow(2));
        let at_once = if self.is_streamed() {
            GUEST_AT_ONCE
        } else {
            AT_ONCE
        };
        let fresh: Vec<(i32, i32)> = wanted
            .into_iter()
            .filter(|c| !self.loaded.contains(c))
            .filter(|&(x, z)| (x - cx).abs().max((z - cz).abs()) <= at_once)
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

    /// The fall damage scale of the block the player lands on (the one under the feet).
    fn landing_scale(&self, world: &mut ServerWorld, position: [f64; 3]) -> f32 {
        let x = position[0].floor() as i32;
        let y = (position[1] - 0.2).floor() as i32;
        let z = position[2].floor() as i32;
        world
            .block(x, y, z)
            .and_then(|state| self.config.blocks.block_name(state))
            .map_or(1.0, super::vitals::fall_damage_scale)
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
        if self.vitals.dead {
            return Ok(());
        }
        if self.mode.mortal() {
            if let Some(from) = self.last_move {
                if self.on_ground && !on_ground && position[1] > from[1] {
                    self.vitals.jumped(self.sprinting);
                }
                let resets_fall = self.resetting_block(world, position);
                let scale = self.landing_scale(world, position);
                let fall = self.vitals.fall_distance + (from[1] - position[1]).max(0.0);
                let change =
                    self.vitals
                        .on_move_scaled(from, position, on_ground, resets_fall, scale);
                if change.damaged {
                    self.send_hurt(Hazard::Fall, change, fall, out)?;
                }
            }
            self.last_move = Some(position);
        }
        self.position = position;
        self.on_ground = on_ground;
        self.check_water_unlocks(world, out)?;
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
            // A guest can be anywhere with every packet, and new chunks take long to make.
            if self.is_streamed() {
                self.unload_chunks(out)?;
            } else {
                self.stream_chunks(world, out)?;
            }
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
        // Who looks on touches nothing.
        if self.is_spectator()
            && matches!(
                id,
                PlayerAction::ID
                    | ContainerClick::ID
                    | play_sb::ContainerButtonClick::ID
                    | play_sb::PlaceRecipe::ID
                    | play_sb::SignUpdate::ID
                    | EditBook::ID
                    | UseItem::ID
                    | UseItemOn::ID
            )
        {
            return Ok(());
        }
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
            play_sb::MovePlayerRot::ID => {
                let m = play_sb::MovePlayerRot::decode(payload)?;
                if m.yaw.is_finite() && m.pitch.is_finite() {
                    self.yaw = m.yaw;
                    self.pitch = m.pitch;
                }
                self.on_ground = m.flags & 1 != 0;
                Ok(())
            }
            play_sb::MovePlayerStatusOnly::ID => {
                let m = play_sb::MovePlayerStatusOnly::decode(payload)?;
                self.on_ground = m.flags & 1 != 0;
                Ok(())
            }
            mako_protocol::v774::hud::serverbound::ChangeDifficulty::ID => {
                let packet =
                    mako_protocol::v774::hud::serverbound::ChangeDifficulty::decode(payload)?;
                if !self.guest || self.config.commands {
                    out.difficulty = super::mobs::Difficulty::from_index(packet.difficulty);
                }
                Ok(())
            }
            play_sb::ChangeGameMode::ID => {
                let wanted = play_sb::ChangeGameMode::decode(payload)?.mode;
                if self.config.commands
                    && let Some(mode) = PlayerMode::from_id(wanted)
                {
                    out.command = Some(format!("gamemode {}", mode.name()));
                }
                Ok(())
            }
            play_sb::ChatCommand::ID => {
                let command = play_sb::ChatCommand::decode(payload)?;
                out.command = Some(command.command);
                out.bare_command = true;
                Ok(())
            }
            mako_protocol::v774::hud::serverbound::ChatMessage::ID => {
                let line = mako_protocol::v774::hud::serverbound::ChatMessage::decode(payload)?;
                out.line = Some(line.message);
                Ok(())
            }
            mako_protocol::v774::hud::serverbound::ChatCommandSigned::ID => {
                let command =
                    mako_protocol::v774::hud::serverbound::ChatCommandSigned::decode(payload)?;
                out.command = Some(command.command);
                Ok(())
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
                if self.mode != PlayerMode::Creative {
                    return Ok(());
                }
                if set.slot < 0 {
                    self.throw_made(set.item, out);
                } else if let Some(menu) = usize::try_from(set.slot)
                    .ok()
                    .filter(|&i| i < PLAYER_MENU_SLOTS)
                {
                    if !self.guest || self.may_make(&set.item) {
                        self.inventory.player_slots[menu] = set.item;
                    }
                    self.inventory.bump_state_id();
                    self.send_slot_update(menu, out)?;
                }
                Ok(())
            }
            play_sb::PlayerInput::ID => {
                let input = play_sb::PlayerInput::decode(payload)?;
                self.sneaking = input.inputs & INPUT_SNEAK != 0;
                Ok(())
            }
            play_sb::SetHeldSlot::ID => {
                let held = play_sb::SetHeldSlot::decode(payload)?;
                if i32::from(held.slot) != i32::from(self.inventory.held_slot) {
                    self.stop_eating_in(MAIN_HAND, out)?;
                }
                self.inventory.set_held_slot(i32::from(held.slot));
                Ok(())
            }
            ContainerClick::ID => {
                let click = ContainerClick::decode(payload)?;
                if !self.vitals.dead {
                    self.click_container(&click, out)?;
                }
                Ok(())
            }
            play_sb::ContainerButtonClick::ID => {
                let click = play_sb::ContainerButtonClick::decode(payload)?;
                if !self.vitals.dead {
                    self.press_button(&click, out)?;
                }
                Ok(())
            }
            play_sb::PlaceRecipe::ID => {
                let place = play_sb::PlaceRecipe::decode(payload)?;
                if !self.vitals.dead {
                    self.place_recipe(&place, out)?;
                }
                Ok(())
            }
            ChangeRecipeBookSettings::ID => {
                let change = ChangeRecipeBookSettings::decode(payload)?;
                let book = usize::try_from(change.book)
                    .ok()
                    .filter(|&book| book <= BOOK_SMOKER as usize);
                if let Some(book) = book {
                    self.book[book] = BookSetting {
                        open: change.open,
                        filtering: change.filtering,
                    };
                }
                Ok(())
            }
            SeenRecipe::ID => {
                SeenRecipe::decode(payload)?;
                Ok(())
            }
            CloseContainer::ID => {
                let close = CloseContainer::decode(payload)?;
                self.close_container(&close, out)
            }
            UseItemOn::ID => {
                let action = UseItemOn::decode(payload)?;
                if self.vitals.dead {
                    return Ok(());
                }
                self.place_block(&action, world, out)
            }
            UseItem::ID => {
                let used = UseItem::decode(payload)?;
                if self.vitals.dead {
                    return Ok(());
                }
                if self.start_eating(used.hand, out)? || self.open_book(used.hand, out)? {
                    return Ok(());
                }
                self.put_on_held(&used, out)
            }
            EditBook::ID => {
                let edit = EditBook::decode(payload)?;
                if self.vitals.dead {
                    return Ok(());
                }
                self.edit_book(edit, out)
            }
            play_sb::SignUpdate::ID => {
                let update = play_sb::SignUpdate::decode(payload)?;
                self.write_sign(&update, world, out)
            }
            ProgramCommandBlock::ID => {
                let packet = ProgramCommandBlock::decode(payload)?;
                self.program_command_block(&packet, world, out)
            }
            PlayerCommand::ID => {
                let command = PlayerCommand::decode(payload)?;
                match command.action {
                    COMMAND_STOP_SLEEPING => self.wake(world, out)?,
                    COMMAND_START_SPRINTING => self.sprinting = true,
                    COMMAND_STOP_SPRINTING => self.sprinting = false,
                    COMMAND_START_GLIDING => self.start_gliding(world),
                    _ => {}
                }
                Ok(())
            }
            play_sb::PlayerAbilities::ID => {
                let wanted = play_sb::PlayerAbilities::decode(payload)?;
                self.set_flying(wanted.flags & ABILITY_FLYING != 0);
                Ok(())
            }
            play_sb::SwingArm::ID => {
                let swing = play_sb::SwingArm::decode(payload)?;
                self.swing(swing.hand, out)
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
            mako_protocol::v774::hud::serverbound::ClientInformation::ID => {
                let info =
                    mako_protocol::v774::hud::serverbound::ClientInformation::decode(payload)?;
                self.looks = Looks::of(&info.0);
                self.chat_mode = info.0.chat_mode;
                Ok(())
            }
            mako_protocol::v774::hud::serverbound::PingRequest::ID => {
                let ping = mako_protocol::v774::hud::serverbound::PingRequest::decode(payload)?;
                out.send(&mako_protocol::v774::hud::clientbound::PongResponse {
                    payload: ping.payload,
                })
            }
            AdvancementTab::ID => self.open_tab(AdvancementTab::decode(payload)?, out),
            play_sb::KeepAlive::ID => {
                let answer = play_sb::KeepAlive::decode(payload)?;
                self.ping.answered(answer.id, Instant::now());
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Whether a guest may have this stack out of nothing. An unknown item would end the game of
    /// everybody who gets to see it.
    fn may_make(&self, stack: &Slot) -> bool {
        let items = &self.config.items;
        let known = u16::try_from(stack.item_id).is_ok_and(|id| items.item(id).is_some());
        stack.is_empty()
            || (known
                && stack.count <= stack_limit(items, stack)
                && data_size(stack).is_some_and(|size| size <= MAX_GUEST_STACK))
    }

    fn click_container(
        &mut self,
        click: &ContainerClick,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if let Some((id, key)) = self.chest
            && click.container_id == id
        {
            return self.click_chest(click, key, out);
        }
        if click.container_id != self.crafting.container_id() {
            return Ok(());
        }
        // Under a chest or furnace the own menu is not open. Played out, the click would move the
        // stacks of that window's copy, and what the block holds would not follow.
        if self.chest.is_some() {
            return self.send_inventory(out);
        }
        // The client sent this before it heard of the last change.
        let stale = click.state_id != self.crafting.state_id(&self.inventory);
        let held = self.inventory.cursor.clone();
        let numbers = self.crafting.numbers().to_vec();
        let mut changed = self.play_crafting_click(click, out);
        let awarded = self.crafting.take_awarded();
        // What the client believes to have changed is told too, so that no wrong guess stays.
        for &(slot, _) in &click.changed_slots {
            if let Ok(slot) = usize::try_from(slot)
                && slot < self.crafting.slot_count()
                && !changed.contains(&slot)
            {
                changed.push(slot);
            }
        }
        if stale {
            self.crafting.bump_state_id(&mut self.inventory);
            self.send_menu(out)?;
        } else {
            // A client that was in Creative Mode a moment ago shows a copy on the cursor that is not
            // there.
            if changed.is_empty() && self.inventory.cursor == held && click.mode != MODE_CLONE {
                return Ok(());
            }
            if !changed.is_empty() {
                self.send_menu_changes(changed, out)?;
            }
            out.send(&SetCursorItem {
                item: self.inventory.cursor.clone(),
            })?;
            self.send_numbers(&numbers, out)?;
        }
        self.show_taken(out)?;
        for id in self.crafting.take_made_maps() {
            self.send_map(id, out)?;
        }
        self.send_unlocked(awarded, out)
    }

    /// The data of a map this world made: its scale, with no picture.
    fn send_map(&mut self, map_id: i32, out: &mut Output) -> Result<(), SessionError> {
        let scale = self
            .config
            .maps
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .scale(map_id);
        let Some(scale) = scale else {
            return Ok(());
        };
        out.send(&MapItemData {
            map_id,
            scale,
            locked: false,
            icons: None,
            patch: None,
        })
    }

    fn send_menu_changes(
        &mut self,
        changed: Vec<usize>,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let state_id = self.crafting.bump_state_id(&mut self.inventory);
        for slot in changed {
            out.send(&ContainerSetSlot {
                container_id: self.crafting.container_id(),
                state_id,
                slot: slot as i16,
                item: self.crafting.slot(&self.inventory, slot),
            })?;
        }
        Ok(())
    }

    fn place_recipe(
        &mut self,
        place: &play_sb::PlaceRecipe,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if !usize::try_from(place.recipe)
            .ok()
            .and_then(|index| self.unlocked.get(index))
            .copied()
            .unwrap_or(true)
        {
            return Ok(());
        }
        if let Some((id, storage)) = self.chest {
            if id != place.container_id {
                return Ok(());
            }
            return self.place_in_stove(place, storage, out);
        }
        if place.container_id != self.crafting.container_id() {
            return Ok(());
        }
        let Some(outcome) = self.crafting.place_recipe(
            &mut self.inventory,
            &self.config.recipes,
            &self.config.items,
            place.recipe,
            place.make_all,
        ) else {
            return Ok(());
        };
        if !outcome.changes.is_empty() {
            self.send_menu_changes(outcome.changes, out)?;
        }
        if let Some(display) = outcome.ghost {
            out.send(&PlaceGhostRecipe {
                container_id: place.container_id,
                display,
            })?;
        }
        Ok(())
    }

    fn send_menu(&mut self, out: &mut Output) -> Result<(), SessionError> {
        out.send_window(ContainerSetContent {
            container_id: self.crafting.container_id(),
            state_id: self.crafting.state_id(&self.inventory),
            items: self.crafting.contents(&self.inventory),
            carried_item: self.inventory.cursor.clone(),
        })?;
        self.send_numbers(&[], out)
    }

    fn close_container(
        &mut self,
        close: &CloseContainer,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if self.chest.is_some_and(|(id, _)| id == close.container_id) {
            self.close_chest(out);
            return self.send_inventory(out);
        }
        if close.container_id != self.crafting.container_id() {
            return Ok(());
        }
        let rest = self.crafting.close(&mut self.inventory, &self.config.items);
        self.throw_all(rest, out);
        self.send_inventory(out)
    }

    fn chests(&self) -> std::sync::MutexGuard<'_, ChestStore> {
        self.config
            .chests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn stored(&self, storage: Storage) -> Vec<Slot> {
        let rows = self.rows_of(storage);
        let chests = self.chests();
        storage
            .keys()
            .flat_map(|key| chests.slots(key).into_iter().take(rows))
            .collect()
    }

    /// The storage whose window the player has open; a spectator does not lift the lid.
    pub(super) fn open_storage(&self) -> Option<Storage> {
        let (_, storage) = self.chest?;
        (!self.is_spectator()).then_some(storage)
    }

    /// A use click on a chest or barrel. Under a full block a chest does not open.
    fn use_storage(
        &mut self,
        pos: BlockPos,
        state: u32,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let blocks = self.config.blocks.clone();
        let name = blocks.short_name(state).unwrap_or_default();
        let partner = doubled::partner(&blocks, world, pos, state);
        let covered = |at: BlockPos| {
            let above = world.block(at.x, at.y + 1, at.z);
            above.is_some_and(|above| doubled::keeps_shut(&blocks, above))
        };
        if doubled::is_chest(name) && std::iter::once(pos).chain(partner).any(covered) {
            return Ok(());
        }
        let key = |at: BlockPos| (at.x, at.y, at.z);
        let storage = match partner.map(key) {
            // The right half comes first.
            Some(partner) if blocks.property(state, "type") == Some("left") => Storage {
                first: partner,
                second: Some(key(pos)),
            },
            second => Storage {
                first: key(pos),
                second,
            },
        };
        let kind = menu_of(name, storage.second.is_some());
        self.open_chest(storage, kind, storage.title(name), out)
    }

    /// Opens the window of a block, whose lower rows mirror the player's storage.
    fn open_chest(
        &mut self,
        storage: Storage,
        kind: i32,
        title: &str,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        self.make_way(out)?;
        let id = self.crafting.next_id();
        self.chest = Some((id, storage));
        self.window_kind = kind;
        self.prepare_window(storage);
        let title = Nbt::Compound(vec![("translate".into(), Nbt::String(title.into()))]);
        self.inventory.open_container = Some(OpenContainer {
            id,
            kind,
            title: title.clone(),
            state_id: 0,
            slots: Vec::new(),
            properties: Default::default(),
            mount: None,
        });
        out.send(&OpenScreen {
            container_id: id,
            kind,
            title,
        })?;
        self.send_chest(storage, out)?;
        self.sync_stove(out)
    }

    /// Reloads the chest rows (another player may have changed them) and
    /// sends the whole menu.
    fn send_chest(&mut self, storage: Storage, out: &mut Output) -> Result<(), SessionError> {
        let stored = self.stored(storage);
        let Some(open) = &mut self.inventory.open_container else {
            return Ok(());
        };
        open.slots = stored;
        open.slots.extend_from_slice(
            &self.inventory.player_slots[CHEST_STORAGE_FIRST..CHEST_STORAGE_END],
        );
        out.send_window(ContainerSetContent {
            container_id: open.id,
            state_id: open.state_id,
            items: open.slots.clone(),
            carried_item: self.inventory.cursor.clone(),
        })
    }

    fn click_chest(
        &mut self,
        click: &ContainerClick,
        storage: Storage,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let stored = self.stored(storage);
        let Some(open) = &mut self.inventory.open_container else {
            return Ok(());
        };
        let stale = click.state_id != open.state_id;
        let dragging = windows::still_dragging(click);
        open.slots = stored;
        open.slots.extend_from_slice(
            &self.inventory.player_slots[CHEST_STORAGE_FIRST..CHEST_STORAGE_END],
        );
        if dragging && !stale {
            return self.apply_window_click(click, storage, out);
        }
        open.state_id = open.state_id.wrapping_add(1);
        self.apply_window_click(click, storage, out)?;
        if stale && let Some(open) = &mut self.inventory.open_container {
            // All numbers are told anew.
            open.properties.clear();
        }
        self.send_chest(storage, out)?;
        self.sync_stove(out)
    }

    /// Leaves the chest menu; the carried stack goes back to the inventory.
    fn close_chest(&mut self, out: &mut Output) {
        if self.chest.take().is_none() {
            return;
        }
        self.inventory.open_container = None;
        self.drag = None;
        let cursor = std::mem::replace(&mut self.inventory.cursor, Slot::empty());
        let (_, rest) = self.inventory.insert_stack(cursor, &self.config.items);
        if !rest.is_empty() {
            self.throw(rest, out);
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
            for (at, single) in doubled::left_alone(&self.config.blocks, world, pos) {
                world.set_block(at.x, at.y, at.z, single);
                out.send_all(&play_cb::BlockUpdate {
                    location: at,
                    block_state: single as i32,
                })?;
            }
        }
        Ok(())
    }

    fn resend_block(
        &self,
        pos: BlockPos,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        // Asking for any other block would make its chunk.
        if self.loaded.contains(&(pos.x >> 4, pos.z >> 4))
            && let Some(state) = world.block(pos.x, pos.y, pos.z)
        {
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
        let state = self
            .within_reach(pos)
            .then(|| world.block(pos.x, pos.y, pos.z));
        match state.flatten() {
            Some(state) if state != AIR => {
                let other = doubled::other_half(&self.config.blocks, world, pos, state);
                let dug = self.wear_by_digging(state, out)?;
                self.change_block(pos, AIR, world, out)?;
                if let Some(other) = other {
                    self.change_block(other, AIR, world, out)?;
                }
                out.send_all(&hud_cb::LevelEvent {
                    event: LEVEL_EVENT_BLOCK_BREAK,
                    location: pos,
                    data: state as i32,
                    global: false,
                })?;
                out.broken = Some(pos);
                let stored = self.chests().take((pos.x, pos.y, pos.z));
                for stack in stored {
                    self.drop_at(stack, pos, out);
                }
                if self.mode.mortal() {
                    self.vitals.broke_block();
                    if self.harvests(&dug.tool, state) {
                        self.drop_block_items(state, pos, out);
                    }
                }
                self.send_slot_updates(dug.worn.as_slice(), out)?;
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
        match (self.mode, action.status) {
            (PlayerMode::Creative, ACTION_START_DESTROY) => {
                self.break_block(pos, action.sequence, world, out)
            }
            (PlayerMode::Survival, ACTION_START_DESTROY) => {
                if self.dig_speed(pos, world) >= 1.0 {
                    self.digging = None;
                    return self.break_block(pos, action.sequence, world, out);
                }
                self.digging = Some((pos, self.ticks));
                out.send(&ack)
            }
            (PlayerMode::Survival, ACTION_STOP_DESTROY) => match self.digging.take() {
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
            (PlayerMode::Survival, ACTION_ABORT_DESTROY) => {
                if self.digging.is_some_and(|(started, _)| started == pos) {
                    self.digging = None;
                }
                out.send(&ack)
            }
            (_, ACTION_RELEASE_USE_ITEM) => self.stop_eating(out),
            (_, ACTION_DROP_STACK) => self.drop_held(true, out),
            (_, ACTION_DROP_ITEM) => self.drop_held(false, out),
            (_, ACTION_SWAP_HANDS) => self.swap_hands(out),
            _ => Ok(()),
        }
    }

    /// Break progress one tick adds to the block at `pos` for this player.
    fn dig_speed(&self, pos: BlockPos, world: &mut ServerWorld) -> f32 {
        if !self.within_reach(pos) {
            return 0.0;
        }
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

    /// Whether breaking `state` with `held` yields drops: blocks that
    /// need a tool (stone, ores) drop nothing when dug by hand.
    fn harvests(&self, held: &Slot, state: u32) -> bool {
        let Some(name) = self.config.blocks.block_name(state) else {
            return true;
        };
        let block = DigBlock::new(name, None);
        if !block.hardness.requires_tool {
            return true;
        }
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
        let position = [
            f64::from(pos.x) + 0.5 + self.rng.spread(0.25),
            f64::from(pos.y) + 0.5 - ITEM_HALF_HEIGHT + self.rng.spread(0.25),
            f64::from(pos.z) + 0.5 + self.rng.spread(0.25),
        ];
        let velocity = [self.rng.spread(0.1), 0.2, self.rng.spread(0.1)];
        out.drops.push(ItemDrop {
            stack: Slot {
                count,
                item_id: i32::from(item),
                added: Vec::new(),
                removed: Vec::new(),
            },
            position,
            velocity,
            pickup_delay: BLOCK_PICKUP_DELAY,
        });
    }

    /// A stack popping out of the block at `pos`, like a broken chest's.
    fn drop_at(&mut self, stack: Slot, pos: BlockPos, out: &mut Output) {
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
    pub(super) fn throw(&mut self, stack: Slot, out: &mut Output) {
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

    /// Experience a dead player leaves behind: seven points per level, at most 100.
    pub fn death_experience(total: i32) -> i32 {
        (experience_level(total).0 * 7).min(100)
    }

    /// The orb a death left to spawn: where and how many points.
    pub fn take_death_experience(&mut self) -> Option<([f64; 3], i32)> {
        self.pending_orb.take()
    }

    /// Death in survival scatters everything the player carries.
    fn drop_inventory(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let points = Self::death_experience(self.xp_total);
        if points > 0 {
            self.pending_orb = Some((
                [self.position[0], self.position[1] + 0.5, self.position[2]],
                points,
            ));
        }
        self.xp_total = 0;
        self.send_experience(out)?;
        self.close_chest(out);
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
        self.phase == Phase::Play && !self.vitals.dead && !self.is_spectator()
    }

    /// Picks up as much of `stack` as fits and reports the changed slots.
    /// Returns how many items were taken: in Creative all of them, and what has no room is gone
    /// (`1.21.11-own-pick-up/77_pick_up_full_creative`).
    pub fn collect(&mut self, stack: &Slot, out: &mut Output) -> Result<i32, SessionError> {
        if !self.can_collect() {
            return Ok(0);
        }
        let (changed, rest) = self
            .inventory
            .insert_stack(stack.clone(), &self.config.items);
        self.send_slot_updates(&changed, out)?;
        if self.mode == PlayerMode::Creative {
            return Ok(stack.count);
        }
        Ok(stack.count - rest.count.max(0))
    }

    fn held_state(&self, hand: i32) -> Option<u32> {
        if self.config.item_blocks.is_empty() {
            return (self.mode == PlayerMode::Creative).then_some(self.config.place_state);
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
        if !self.within_reach(action.location) {
            self.resend_block(action.location, world, out)?;
            return out.send(&AcknowledgeBlockChange {
                sequence: action.sequence,
            });
        }
        let told = out.own.len();
        self.click_block(action, world, out)?;
        // A window comes before the cells, a changed slot after them.
        let (slots, windows): (Vec<_>, Vec<_>) = out
            .own
            .drain(told..)
            .partition(|payload| packet_id(payload).is_ok_and(|id| id == ContainerSetSlot::ID));
        out.own.extend(windows);
        self.tell_clicked(action, world, out)?;
        out.own.extend(slots);
        out.send(&AcknowledgeBlockChange {
            sequence: action.sequence,
        })
    }

    /// What the click does, without the cells and the answer that follow every click.
    fn click_block(
        &mut self,
        action: &UseItemOn,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let clicked = world.block(action.location.x, action.location.y, action.location.z);
        // With sneak, the click is one of the item in the hand, if there is one.
        let of_the_item = self.sneaking && self.held_ids() != [0, 0];
        let storage = clicked.filter(|&state| {
            let name = self.config.blocks.short_name(state);
            name.is_some_and(stores_items)
        });
        if let Some(state) = storage
            && !of_the_item
            && self.within_reach(action.location)
        {
            self.use_storage(action.location, state, world, out)?;
            return Ok(());
        }
        if let Some(state) = clicked
            && !of_the_item
            && self.within_reach(action.location)
            && (self.use_block(action.location, state, world, out)?
                || self.carve(action, state, world, out)?)
        {
            return Ok(());
        }
        let sign = clicked.filter(|&state| {
            let name = self.config.blocks.short_name(state);
            name.is_some_and(signs::is_sign)
        });
        if let Some(state) = sign
            && action.hand == MAIN_HAND
            && !(self.sneaking && self.held_ids() != [0, 0])
            && self.within_reach(action.location)
        {
            self.use_sign(action.location, state, world, out)?;
            return Ok(());
        }
        if let Some(state) = clicked
            && action.hand == MAIN_HAND
            && !of_the_item
            && self.use_command_block(action.location, state, world, out)?
        {
            return Ok(());
        }
        let bed = clicked
            .and_then(|state| self.config.blocks.short_name(state))
            .is_some_and(|name| name.ends_with("_bed"));
        if bed && self.within_reach(action.location) {
            out.bed = Some(action.location);
            return Ok(());
        }
        let Some(face) = Direction::from_id(action.direction) else {
            return Ok(());
        };
        if let Some(state) = clicked
            && self.use_tool(action, state, world, out)?
        {
            return Ok(());
        }
        let state = self
            .held_state(action.hand)
            .filter(|_| self.mode != PlayerMode::Adventure);
        let click = placement::PlacementClick {
            clicked: action.location,
            target: action.location,
            face: action.direction,
            cursor: action.cursor.map(f64::from),
            yaw: self.yaw,
            pitch: self.pitch,
            sneaking: self.sneaking,
        };
        let blocks = &self.config.blocks;
        let found =
            state.and_then(|state| placement::find_target(blocks, None, world, state, click));
        let (dx, dy, dz) = face.offset();
        let target = found.map_or(
            BlockPos {
                x: action.location.x + dx,
                y: action.location.y + dy,
                z: action.location.z + dz,
            },
            |found| found.at,
        );
        let placement = state
            .zip(found)
            .and_then(|(state, found)| match found.grown {
                Some(grown) => Some(placement::Placement {
                    cells: vec![(found.at, grown)],
                }),
                None => {
                    let click = placement::PlacementClick { target, ..click };
                    placement::resolve(blocks, None, world, state, click)
                }
            });
        let can_survive = state.is_some_and(|state| {
            Spot {
                registry: &self.config.blocks,
                tags: None,
                at: [target.x, target.y, target.z],
                // Only the sky's light is known here, lamps may add to it.
                light: world.sky_light(target.x, target.y, target.z)..=15,
                block_at: |x, y, z| world.block(x, y, z),
                face,
            }
            .holds(state)
        });
        if let Some(plan) = placement
            && can_survive
            && self.within_reach(target)
            && plan
                .cells
                .iter()
                .all(|&(at, state)| !self.would_enclose_player(at, state))
        {
            for &(at, state) in &plan.cells {
                self.change_block(at, state, world, out)?;
                if self
                    .config
                    .blocks
                    .short_name(state)
                    .is_some_and(signs::is_sign)
                {
                    self.placed_sign(at, state, world, out)?;
                }
            }
            self.consume_held(out)?;
        }
        Ok(())
    }

    /// Vanilla refuses a solid block whose cell overlaps the player's
    /// 0.6 x 1.8 box; plants, torches, signs and other see-through blocks may go there.
    fn would_enclose_player(&self, target: BlockPos, state: u32) -> bool {
        use mako_world_v774::BlockRenderClass;
        let name = self.config.blocks.short_name(state);
        if name.is_some_and(signs::is_sign) {
            return false;
        }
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
        if !self.mode.mortal() || self.config.item_blocks.is_empty() {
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
    use super::*;
    use mako_protocol::v774::chunk::ChunkData;
    use mako_protocol::v774::entities::clientbound::UpdateAttributes;
    use mako_world_v774::World;
    use mako_world_v774::inventory::{CLICK_LEFT, CLICK_RIGHT};

    use crate::v774::crafting::{MODE_PICKUP, MODE_QUICK_MOVE};
    use crate::v774::world::FlatBlocks;
    use mako_world_v774::menu_click::MODE_THROW;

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
    fn commands_and_the_difficulty_button_reach_the_server() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        let joined = join(&mut session, &mut world);
        assert!(
            ids(&joined).contains(&play_cb::Commands::ID),
            "the tree is sent"
        );
        let out = feed(
            &mut session,
            &mut world,
            &play_sb::ChatCommand {
                command: "difficulty hard".into(),
            },
        );
        // The server runs it and answers (`tests/v774_commands`).
        assert_eq!(out.command.as_deref(), Some("difficulty hard"));
        // The Options page's Difficulty button sends the new level.
        let out = feed(
            &mut session,
            &mut world,
            &mako_protocol::v774::hud::serverbound::ChangeDifficulty { difficulty: 3 },
        );
        assert_eq!(out.difficulty, Some(super::super::mobs::Difficulty::Hard));
        let out = feed(
            &mut session,
            &mut world,
            &mako_protocol::v774::hud::serverbound::ChangeDifficulty { difficulty: 9 },
        );
        assert_eq!(out.difficulty, None, "a wild level is ignored");
    }

    #[test]
    fn a_ping_request_comes_back_with_its_number() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let out = feed(
            &mut session,
            &mut world,
            &mako_protocol::v774::hud::serverbound::PingRequest { payload: -77 },
        );
        assert_eq!(
            ids(&out),
            [mako_protocol::v774::hud::clientbound::PongResponse::ID]
        );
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
    fn a_new_player_stands_on_what_was_built_at_the_spawn() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        let [x, y, z] = world.spawn_point();
        for up in 0..3 {
            assert!(world.set_block(0, y as i32 + up, 0, 1));
        }
        let out = join(&mut session, &mut world);
        assert_eq!(session.position(), [x, y + 3.0, z]);
        let told = out
            .own
            .iter()
            .find_map(|p| play_cb::SyncPosition::decode(p).ok());
        assert_eq!(told.unwrap().position, session.position());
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
    fn the_players_distances_are_followed_while_playing() {
        let distances = Arc::new(Distances::new(10, 5));
        let mut session = Session::new(ServerConfig {
            distances: Some(distances.clone()),
            ..ServerConfig::default()
        });
        let mut world = world();
        let out = join(&mut session, &mut world);
        let login = play_cb::Login::decode(&out.own[0]).unwrap();
        assert_eq!((login.view_distance, login.simulation_distance), (10, 5));
        assert_eq!(session.loaded_chunks(), 17 * 17, "the near ones at once");
        let run = |session: &mut Session, world: &mut ServerWorld| {
            let mut out = Output::default();
            session.follow_distances(world, &mut out).unwrap();
            out
        };
        let mut turns = 0;
        while session.loaded_chunks() < 21 * 21 {
            run(&mut session, &mut world);
            turns += 1;
            assert!(turns <= 21 * 21);
        }
        assert!(run(&mut session, &mut world).own.is_empty());
        distances.set(3, 7);
        let ids = ids(&run(&mut session, &mut world));
        assert_eq!(ids[0], play_cb::SetChunkCacheRadius::ID);
        assert_eq!(*ids.last().unwrap(), play_cb::SetSimulationDistance::ID);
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
    fn rotation_only_packets_update_the_server_side_view() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let out = feed(
            &mut session,
            &mut world,
            &play_sb::MovePlayerRot {
                yaw: 90.0,
                pitch: 39.0,
                flags: 1,
            },
        );
        assert!(out.own.is_empty());
        assert_eq!(session.yaw, 90.0);
        assert_eq!(session.pitch, 39.0);
        assert!(session.on_ground);
    }

    #[test]
    fn status_only_packets_update_grounding_without_moving() {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        join(&mut session, &mut world);
        let position = session.position();
        let out = feed(
            &mut session,
            &mut world,
            &play_sb::MovePlayerStatusOnly { flags: 1 },
        );
        assert!(out.own.is_empty());
        assert!(session.on_ground());
        assert_eq!(session.position(), position);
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
        assert_eq!(out.broadcast.len(), 2);
        let update = play_cb::BlockUpdate::decode(&out.broadcast[0]).unwrap();
        assert_eq!(update.location, pos(1, -61, 0));
        assert_eq!(update.block_state, 0);
        let effect = hud_cb::LevelEvent::decode(&out.broadcast[1]).unwrap();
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
            AcknowledgeBlockChange::decode(out.own.last().unwrap())
                .unwrap()
                .sequence,
            9
        );

        let out = place(&mut session, &mut world, pos(2, -60, 0), 5, 10);
        assert_eq!(world.block(3, -60, 0), Some(1));
        assert_eq!(out.broadcast.len(), 1, "only the block");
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
        // The clicked cell and the one beside it, as the real server answers every click.
        assert_eq!(
            ids(&out),
            [
                play_cb::BlockUpdate::ID,
                play_cb::BlockUpdate::ID,
                AcknowledgeBlockChange::ID
            ]
        );
    }

    #[test]
    fn placing_a_door_through_the_session_places_both_halves() {
        const DOOR_BLOCKS: &[u8] = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:oak_door": {"states": [
                {"id": 200, "default": true, "properties": {"facing":"north","half":"lower","hinge":"left","open":"false","powered":"false"}},
                {"id": 201, "properties": {"facing":"south","half":"lower","hinge":"left","open":"false","powered":"false"}},
                {"id": 202, "properties": {"facing":"south","half":"upper","hinge":"left","open":"false","powered":"false"}}
            ]}
        }"#;
        let blocks = BlockRegistry::from_blocks_report(DOOR_BLOCKS).unwrap();
        let lower = blocks
            .state_by_name(
                "minecraft:oak_door[facing=south,half=lower,hinge=left,open=false,powered=false]",
            )
            .unwrap();
        let upper = blocks
            .state_by_name(
                "minecraft:oak_door[facing=south,half=upper,hinge=left,open=false,powered=false]",
            )
            .unwrap();
        let default_door = blocks.default_state("minecraft:oak_door").unwrap();
        let mut config = ServerConfig {
            blocks: Arc::new(blocks),
            ..Default::default()
        };
        config.item_blocks.insert(77, default_door);
        let mut session = Session::new(config);
        let mut world = world();
        join(&mut session, &mut world);
        give(&mut session, &mut world, 38, 77);
        feed(&mut session, &mut world, &play_sb::SetHeldSlot { slot: 2 });
        place(&mut session, &mut world, pos(2, -61, 0), 1, 22);
        assert_eq!(world.block(2, -60, 0), Some(lower));
        assert_eq!(world.block(2, -59, 0), Some(upper));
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

    const EXCEPTION_BLOCKS_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
        "minecraft:dirt": {"states": [{"id": 10, "default": true}]},
        "minecraft:bedrock": {"states": [{"id": 85, "default": true}]},
        "minecraft:redstone_wire": {"states": [{"id": 90, "default": true}]},
        "minecraft:wheat": {"states": [{"id": 91, "default": true}]},
        "minecraft:tripwire": {"states": [{"id": 92, "default": true}]},
        "minecraft:farmland": {"states": [{"id": 93, "default": true}]}
    }"#;

    const EXCEPTION_ITEMS_REPORT: &[u8] = br#"{
        "minecraft:redstone": {},
        "minecraft:string": {},
        "minecraft:wheat": {"components": {"minecraft:item_name": {"translate": "item.minecraft.wheat"}}},
        "minecraft:wheat_seeds": {}
    }"#;

    fn with_placeable_exceptions() -> (Session, ServerWorld) {
        let items = ItemRegistry::from_items_report(EXCEPTION_ITEMS_REPORT).unwrap();
        let blocks = BlockRegistry::from_blocks_report(EXCEPTION_BLOCKS_REPORT).unwrap();
        let config = ServerConfig {
            item_blocks: registries::item_blocks(&items, &blocks),
            items: Arc::new(items),
            blocks: Arc::new(blocks),
            ..Default::default()
        };
        let mut session = Session::new(config);
        let mut world = world();
        join(&mut session, &mut world);
        (session, world)
    }

    #[test]
    fn placing_maps_item_names_to_their_different_block_names() {
        for (item, placed, support, name) in [
            ("minecraft:redstone", 90, None, "redstone"),
            ("minecraft:string", 92, None, "string"),
            ("minecraft:wheat_seeds", 91, Some(93), "wheat seeds"),
        ] {
            let (mut session, mut world) = with_placeable_exceptions();
            hold_item(&mut session, item, 1);
            if let Some(support) = support {
                assert!(world.set_block(2, -61, 0, support));
            }
            place(&mut session, &mut world, pos(2, -61, 0), 1, 1);
            assert_eq!(
                world.block(2, -60, 0),
                Some(placed),
                "{name}: the held item places its block"
            );
        }
    }

    #[test]
    fn the_wheat_item_does_not_place_a_crop_on_farmland() {
        let (mut session, mut world) = with_placeable_exceptions();
        hold_item(&mut session, "minecraft:wheat", 3);
        assert!(world.set_block(2, -61, 0, 93));
        let out = place(&mut session, &mut world, pos(2, -61, 0), 1, 1);
        assert_eq!(world.block(2, -60, 0), Some(AIR));
        assert_eq!(session.inventory.player_slots[36].count, 3);
        assert!(slot_updates(&out).is_empty());
        assert!(out.broadcast.is_empty());
    }

    const SUPPORT_BLOCKS_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
        "minecraft:oak_slab": {"states": [
            {"id": 100, "default": true, "properties": {"type": "bottom", "waterlogged": "false"}},
            {"id": 101, "properties": {"type": "top", "waterlogged": "false"}}
        ]},
        "minecraft:oak_stairs": {"states": [
            {"id": 102, "default": true, "properties": {"facing": "north", "half": "bottom", "shape": "straight", "waterlogged": "false"}},
            {"id": 103, "properties": {"facing": "north", "half": "top", "shape": "straight", "waterlogged": "false"}}
        ]},
        "minecraft:farmland": {"states": [{"id": 110, "default": true}]},
        "minecraft:soul_sand": {"states": [{"id": 111, "default": true}]},
        "minecraft:redstone_wire": {"states": [{"id": 120, "default": true}]},
        "minecraft:wheat": {"states": [{"id": 121, "default": true}]},
        "minecraft:nether_wart": {"states": [{"id": 122, "default": true}]},
        "minecraft:torch": {"states": [{"id": 123, "default": true}]},
        "minecraft:poppy": {"states": [{"id": 124, "default": true}]},
        "minecraft:dandelion": {"states": [{"id": 125, "default": true}]}
    }"#;

    const SUPPORT_ITEMS_REPORT: &[u8] = br#"{
        "minecraft:redstone": {},
        "minecraft:wheat_seeds": {},
        "minecraft:nether_wart": {},
        "minecraft:torch": {"components": {"minecraft:item_name": {"translate": "block.minecraft.torch"}}},
        "minecraft:poppy": {"components": {"minecraft:item_name": {"translate": "block.minecraft.poppy"}}},
        "minecraft:dandelion": {"components": {"minecraft:item_name": {"translate": "block.minecraft.dandelion"}}}
    }"#;

    fn with_support_items() -> (Session, ServerWorld) {
        let items = ItemRegistry::from_items_report(SUPPORT_ITEMS_REPORT).unwrap();
        let blocks = BlockRegistry::from_blocks_report(SUPPORT_BLOCKS_REPORT).unwrap();
        let config = ServerConfig {
            game_mode: GameMode::Survival,
            item_blocks: registries::item_blocks(&items, &blocks),
            items: Arc::new(items),
            blocks: Arc::new(blocks),
            ..Default::default()
        };
        let mut session = Session::new(config);
        let mut world = world();
        join(&mut session, &mut world);
        (session, world)
    }

    fn hold_item(session: &mut Session, name: &str, count: i32) {
        let item_id = i32::from(session.config.items.index(name).unwrap());
        session.inventory.player_slots[36] = Slot {
            count,
            item_id,
            ..Default::default()
        };
    }

    #[test]
    fn invalid_support_sensitive_placements_are_rejected_without_consumption() {
        for (item, support, name) in [
            ("minecraft:redstone", 100, "redstone on a bottom slab"),
            ("minecraft:redstone", 102, "redstone on bottom stairs"),
            ("minecraft:wheat_seeds", 1, "wheat on stone"),
            ("minecraft:nether_wart", 1, "nether wart on stone"),
            ("minecraft:torch", 100, "a torch on a bottom slab"),
            ("minecraft:torch", 102, "a torch on bottom stairs"),
            ("minecraft:poppy", 1, "a poppy on stone"),
            ("minecraft:dandelion", 1, "a dandelion on stone"),
        ] {
            let (mut session, mut world) = with_support_items();
            hold_item(&mut session, item, 3);
            assert!(world.set_block(2, -61, 0, support));
            let out = place(&mut session, &mut world, pos(2, -61, 0), 1, 1);
            assert_eq!(world.block(2, -60, 0), Some(AIR), "{name} is not written");
            assert_eq!(
                session.inventory.player_slots[36].count, 3,
                "{name}: rejection does not consume the held item"
            );
            assert!(
                slot_updates(&out).is_empty(),
                "{name}: rejection sends no inventory decrement"
            );
            assert!(
                out.broadcast.is_empty(),
                "{name}: no block update is broadcast"
            );
        }
    }

    #[test]
    fn valid_support_sensitive_placements_are_written_and_consumed() {
        for (item, support, placed, name) in [
            ("minecraft:redstone", 101, 120, "redstone on a top slab"),
            (
                "minecraft:redstone",
                103,
                120,
                "redstone on upside-down stairs",
            ),
            ("minecraft:wheat_seeds", 110, 121, "wheat on farmland"),
            (
                "minecraft:nether_wart",
                111,
                122,
                "nether wart on soul sand",
            ),
            ("minecraft:torch", 101, 123, "a torch on a top slab"),
            ("minecraft:torch", 103, 123, "a torch on upside-down stairs"),
            ("minecraft:poppy", 9, 124, "a poppy on grass"),
            ("minecraft:dandelion", 9, 125, "a dandelion on grass"),
        ] {
            let (mut session, mut world) = with_support_items();
            hold_item(&mut session, item, 3);
            assert!(world.set_block(2, -61, 0, support));
            let out = place(&mut session, &mut world, pos(2, -61, 0), 1, 1);
            assert_eq!(world.block(2, -60, 0), Some(placed), "{name} is written");
            assert_eq!(
                session.inventory.player_slots[36].count, 2,
                "{name}: a valid placement consumes one item"
            );
            assert!(
                !out.broadcast.is_empty(),
                "{name}: the block update is broadcast"
            );
        }
    }

    const SNOW_BLOCKS_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
        "minecraft:dirt": {"states": [{"id": 10, "default": true}]},
        "minecraft:bedrock": {"states": [{"id": 85, "default": true}]},
        "minecraft:snow": {"states": [
            {"id": 87, "default": true, "properties": {"layers": "1"}},
            {"id": 88, "properties": {"layers": "2"}},
            {"id": 89, "properties": {"layers": "3"}},
            {"id": 90, "properties": {"layers": "4"}},
            {"id": 91, "properties": {"layers": "5"}},
            {"id": 92, "properties": {"layers": "6"}},
            {"id": 93, "properties": {"layers": "7"}},
            {"id": 94, "properties": {"layers": "8"}}
        ]},
        "minecraft:ice": {"states": [{"id": 95, "default": true}]},
        "minecraft:barrier": {"states": [{"id": 96, "default": true}]},
        "minecraft:honey_block": {"states": [{"id": 97, "default": true}]},
        "minecraft:soul_sand": {"states": [{"id": 98, "default": true}]},
        "minecraft:mud": {"states": [{"id": 99, "default": true}]},
        "minecraft:oak_slab": {"states": [
            {"id": 100, "default": true, "properties": {"type": "bottom", "waterlogged": "false"}},
            {"id": 101, "properties": {"type": "top", "waterlogged": "false"}}
        ]},
        "minecraft:oak_stairs": {"states": [
            {"id": 102, "default": true, "properties": {"facing": "north", "half": "bottom", "shape": "straight", "waterlogged": "false"}},
            {"id": 103, "properties": {"facing": "north", "half": "top", "shape": "straight", "waterlogged": "false"}}
        ]}
    }"#;

    const SNOW_ITEMS_REPORT: &[u8] = br#"{
        "minecraft:snow": {"components": {"minecraft:item_name": {"translate": "block.minecraft.snow"}}}
    }"#;

    const HALVES_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:oak_door": {"states": [
            {"id": 100, "default": true, "properties": {"facing": "north", "half": "lower"}},
            {"id": 101, "properties": {"facing": "north", "half": "upper"}}
        ]},
        "minecraft:sunflower": {"states": [
            {"id": 110, "properties": {"half": "upper"}},
            {"id": 111, "default": true, "properties": {"half": "lower"}}
        ]},
        "minecraft:red_bed": {"states": [
            {"id": 120, "default": true, "properties": {"facing": "east", "part": "foot"}},
            {"id": 121, "properties": {"facing": "east", "part": "head"}},
            {"id": 122, "properties": {"facing": "west", "part": "head"}}
        ]},
        "minecraft:oak_stairs": {"states": [
            {"id": 130, "default": true, "properties": {"facing": "north", "half": "bottom"}},
            {"id": 131, "properties": {"facing": "north", "half": "top"}}
        ]}
    }"#;

    #[test]
    fn breaking_one_half_takes_the_other_and_drops_one_item() {
        let items = br#"{"minecraft:oak_door": {}, "minecraft:sunflower": {},
            "minecraft:red_bed": {}, "minecraft:oak_stairs": {}}"#;
        let config = ServerConfig {
            game_mode: GameMode::Survival,
            items: Arc::new(ItemRegistry::from_items_report(items).unwrap()),
            blocks: Arc::new(BlockRegistry::from_blocks_report(HALVES_REPORT).unwrap()),
            ..Default::default()
        };
        let mut session = Session::new(config);
        let mut world = world();
        join(&mut session, &mut world);
        move_to(&mut session, &mut world, 0.5, -60.0, 0.5, 1);
        let first = pos(2, world.surface_y(), 0);
        let up = pos(2, first.y + 1, 0);
        let east = pos(3, first.y, 0);
        for (cells, both) in [
            ([(first, 100), (up, 101)], true),
            ([(first, 111), (up, 110)], true),
            ([(first, 120), (east, 121)], true),
            ([(first, 120), (east, 122)], false),
            ([(first, 100), (up, 100)], false),
            ([(first, 130), (up, 131)], false),
        ] {
            for broken in 0..2 {
                for (at, state) in cells {
                    assert!(world.set_block(at.x, at.y, at.z, state));
                }
                // A flower breaks at once, the others with the second packet.
                let mut out = dig(&mut session, &mut world, cells[broken].0, 1);
                if out.drops.is_empty() {
                    out = mine(&mut session, &mut world, cells[broken].0, 2);
                }
                let what = format!("{cells:?}, {broken}");
                assert_eq!(out.drops.len(), 1, "{what}");
                let (other, state) = cells[1 - broken];
                let left = if both { AIR } else { state };
                assert_eq!(world.block(other.x, other.y, other.z), Some(left), "{what}");
                let updates = out.broadcast.iter();
                let updates = updates.filter(|p| play_cb::BlockUpdate::decode(p).is_ok());
                assert_eq!(updates.count(), if both { 2 } else { 1 }, "{what}");
                world.set_block(other.x, other.y, other.z, AIR);
            }
        }
    }

    fn with_snow_item() -> (Session, ServerWorld) {
        let items = ItemRegistry::from_items_report(SNOW_ITEMS_REPORT).unwrap();
        let blocks = BlockRegistry::from_blocks_report(SNOW_BLOCKS_REPORT).unwrap();
        let config = ServerConfig {
            game_mode: GameMode::Survival,
            item_blocks: registries::item_blocks(&items, &blocks),
            items: Arc::new(items),
            blocks: Arc::new(blocks),
            ..Default::default()
        };
        let mut session = Session::new(config);
        let mut world = world();
        join(&mut session, &mut world);
        (session, world)
    }

    #[test]
    fn snow_layers_stack_on_top_clicks() {
        for (current, next, layers) in [(87, 88, 1), (93, 94, 7)] {
            let (mut session, mut world) = with_snow_item();
            hold_item(&mut session, "minecraft:snow", 3);
            assert!(world.set_block(2, -60, 0, current));
            let out = place(&mut session, &mut world, pos(2, -60, 0), 1, 1);
            assert_eq!(
                world.block(2, -60, 0),
                Some(next),
                "layers {layers} increment instead of resetting to one layer"
            );
            assert_eq!(session.inventory.player_slots[36].count, 2);
            let update = play_cb::BlockUpdate::decode(&out.broadcast[0]).unwrap();
            assert_eq!(update.location, pos(2, -60, 0));
            assert_eq!(update.block_state, next as i32);
        }
    }

    #[test]
    fn a_side_click_with_snow_places_the_neighbor_layer() {
        let (mut session, mut world) = with_snow_item();
        hold_item(&mut session, "minecraft:snow", 3);
        assert!(world.set_block(2, -60, 0, 87));
        place(&mut session, &mut world, pos(2, -60, 0), 2, 1);
        assert_eq!(world.block(2, -60, 0), Some(87));
        assert_eq!(world.block(2, -60, -1), Some(87));
        assert_eq!(session.inventory.player_slots[36].count, 2);
    }

    #[test]
    fn unsupported_side_neighbor_snow_is_rejected_without_consumption() {
        let (mut session, mut world) = with_snow_item();
        hold_item(&mut session, "minecraft:snow", 3);
        assert!(world.set_block(2, -60, 0, 87));
        assert!(world.set_block(2, -61, -1, AIR));
        let out = place(&mut session, &mut world, pos(2, -60, 0), 2, 1);
        assert_eq!(world.block(2, -60, 0), Some(87));
        assert_eq!(world.block(2, -60, -1), Some(AIR));
        assert_eq!(session.inventory.player_slots[36].count, 3);
        assert!(slot_updates(&out).is_empty());
        assert!(out.broadcast.is_empty());
    }

    #[test]
    fn snow_support_uses_the_pinned_wiki_exceptions() {
        for (support, accepted, name) in [
            (95, false, "ice"),
            (96, false, "barrier"),
            (97, true, "honey"),
            (98, true, "soul sand"),
            (99, true, "mud"),
            (100, false, "a bottom slab"),
            (101, true, "a top slab"),
            (102, false, "bottom stairs"),
            (103, true, "upside-down stairs"),
        ] {
            let (mut session, mut world) = with_snow_item();
            hold_item(&mut session, "minecraft:snow", 3);
            assert!(world.set_block(2, -60, 0, 87));
            assert!(world.set_block(2, -61, -1, support));
            place(&mut session, &mut world, pos(2, -60, 0), 2, 1);
            assert_eq!(
                world.block(2, -60, -1),
                if accepted { Some(87) } else { Some(AIR) },
                "{name}: unexpected neighbor snow result"
            );
            assert_eq!(
                session.inventory.player_slots[36].count,
                if accepted { 2 } else { 3 },
                "{name}: consumption does not match placement"
            );
        }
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
            0x0d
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
            .find(|p| packet_id(p).unwrap() == hud_cb::DamageEvent::ID)
            .unwrap();
        assert_eq!(hud_cb::DamageEvent::decode(hurt).unwrap().entity_id, 1);
        assert!((session.vitals().fall_distance - 0.0).abs() < 1.0e-6);
    }

    #[test]
    fn powder_snow_freezes_slows_and_hurts() {
        const SNOW_BLOCKS: &[u8] = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:powder_snow": {"states": [{"id": 1, "default": true}]}
        }"#;
        let blocks = BlockRegistry::from_blocks_report(SNOW_BLOCKS).unwrap();
        let snow = blocks.default_state("minecraft:powder_snow").unwrap();
        let mut session = Session::new(ServerConfig {
            game_mode: GameMode::Survival,
            blocks: Arc::new(blocks),
            ..Default::default()
        });
        let mut world = world();
        join(&mut session, &mut world);
        assert!(world.set_block(0, -60, 0, snow));
        let mut out = Output::default();
        for _ in 0..200 {
            session.tick(&mut out).unwrap();
            session.tick_freezing(&mut world, &mut out).unwrap();
        }
        assert_eq!(session.frozen, FREEZE_TICKS);
        // Full from tick 140; damage on ticks 160 and 200.
        let hurts = out
            .broadcast
            .iter()
            .filter(|p| packet_id(p).unwrap() == hud_cb::DamageEvent::ID)
            .count();
        assert_eq!(hurts, 2);
        let slow = out
            .own
            .iter()
            .rfind(|p| packet_id(p).unwrap() == UpdateAttributes::ID)
            .map(|p| UpdateAttributes::decode(p).unwrap())
            .unwrap();
        assert_eq!(
            slow.attributes[0].modifiers[0].amount.to_bits(),
            0xbfa9_9999_a000_0000
        );
        assert!(world.set_block(0, -60, 0, 0));
        let mut out = Output::default();
        for _ in 0..70 {
            session.tick_freezing(&mut world, &mut out).unwrap();
        }
        assert_eq!(session.frozen, 0);
        let last = out
            .own
            .iter()
            .rfind(|p| packet_id(p).unwrap() == UpdateAttributes::ID)
            .map(|p| UpdateAttributes::decode(p).unwrap())
            .unwrap();
        assert!(last.attributes[0].modifiers.is_empty());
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
    fn a_death_sends_the_message_of_the_screen() {
        use mako_protocol::v774::hud::clientbound::PlayerCombatKill;
        let text = |kill: &PlayerCombatKill| match &kill.message {
            Nbt::Compound(entries) => entries
                .iter()
                .find(|(key, _)| key.as_str() == "translate")
                .map(|(_, value)| format!("{value:?}"))
                .unwrap_or_default(),
            other => format!("{other:?}"),
        };
        // A fall.
        let (mut session, mut world, _) = survival();
        let out = fatal_fall(&mut session, &mut world);
        let kill = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == PlayerCombatKill::ID)
            .expect("the death screen message is sent");
        let kill = PlayerCombatKill::decode(kill).unwrap();
        assert!(
            text(&kill).contains("death.fell.accident.generic"),
            "{kill:?}"
        );
        // A zombie.
        let (mut session, _world, _) = survival();
        session.set_killer(Some("zombie"));
        let mut out = Output::default();
        session
            .take_damage(
                100.0,
                Some(hud_cb::DamageEvent {
                    entity_id: 1,
                    source_type_id: super::super::mobs::DAMAGE_MOB_ATTACK,
                    source_cause_id: Some(5),
                    source_direct_id: Some(5),
                    source_position: None,
                }),
                None,
                &mut out,
            )
            .unwrap();
        let kill = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == PlayerCombatKill::ID)
            .unwrap();
        let kill = PlayerCombatKill::decode(kill).unwrap();
        assert!(text(&kill).contains("death.attack.mob"), "{kill:?}");
        assert!(format!("{kill:?}").contains("entity.minecraft.zombie"));
    }

    #[test]
    fn who_dies_in_a_hardcore_world_can_only_look_on() {
        let mut session = Session::new(ServerConfig {
            game_mode: GameMode::Survival,
            hardcore: true,
            ..ServerConfig::default()
        });
        let mut world = world();
        let out = join(&mut session, &mut world);
        let login = play_cb::Login::decode(&out.own[0]).unwrap();
        assert!(login.hardcore);
        assert_eq!(login.spawn.game_mode, 0);
        assert!(session.vulnerable());
        fatal_fall(&mut session, &mut world);
        assert!(session.vitals().dead && !session.is_spectator());
        let out = feed(
            &mut session,
            &mut world,
            &play_sb::ClientCommand { action: 0 },
        );
        let respawn = play_cb::Respawn::decode(&out.own[0]).unwrap();
        assert_eq!(respawn.spawn.game_mode, 3);
        let abilities = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == play_cb::PlayerAbilities::ID)
            .unwrap();
        let abilities = play_cb::PlayerAbilities::decode(abilities).unwrap();
        assert_eq!(abilities.flags, 7);
        assert!(session.is_spectator() && !session.vulnerable() && !session.can_collect());
        let before = world.block(1, -61, 0);
        for status in [0, 2] {
            dig(&mut session, &mut world, pos(1, -61, 0), status);
        }
        assert_eq!(world.block(1, -61, 0), before);
        fatal_fall(&mut session, &mut world);
        assert!(!session.vitals().dead);
    }

    /// The real client goes back to the first slot with every new life, also with keepInventory, and
    /// the real server says nothing about it (Oracle traces run 52883437756). Ours kept the old one,
    /// so what the player placed or ate from the first slot was not there.
    #[test]
    fn a_new_life_starts_on_the_first_slot() {
        let recorded: serde_json::Value = serde_json::from_str(include_str!(
            "../../../mako-difftest/traces/1.21.11-own-worlds/respawn.json"
        ))
        .unwrap();
        for scene in ["respawn_slot", "respawn_slot_keep"] {
            let scene = &recorded[scene];
            assert_eq!(scene["selected"][1][1], 3, "before the death");
            assert_eq!(scene["selected"][2][1], 0, "after the respawn");
            assert_eq!(scene["told_by_server"], serde_json::json!([]));
        }

        let (mut session, mut world, _) = survival();
        feed(&mut session, &mut world, &play_sb::SetHeldSlot { slot: 3 });
        fatal_fall(&mut session, &mut world);
        assert_eq!(session.inventory().held_slot, 3);
        let respawn = play_sb::ClientCommand { action: 0 };
        let out = feed(&mut session, &mut world, &respawn);
        assert_eq!(session.inventory().held_slot, 0);
        assert!(!ids(&out).contains(&play_cb::SetHeldSlot::ID));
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
        "minecraft:short_grass": {"states": [{"id": 86, "default": true}]},
        "minecraft:snow": {"states": [
            {"id": 87, "default": true, "properties": {"layers": "1"}},
            {"id": 88, "properties": {"layers": "2"}}
        ]}
    }"#;

    const TEST_ITEMS_REPORT: &[u8] = br#"{
        "minecraft:dirt": {"components": {"minecraft:item_name": {"translate": "block.minecraft.dirt"}}},
        "minecraft:grass_block": {"components": {"minecraft:item_name": {"translate": "block.minecraft.grass_block"}}},
        "minecraft:stone": {"components": {"minecraft:item_name": {"translate": "block.minecraft.stone"}}}
    }"#;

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
        for item_id in 0..3 {
            session.inventory.player_slots[HOTBAR_MENU_FIRST + item_id as usize] = Slot {
                count: 64,
                item_id,
                ..Default::default()
            };
        }
        (session, world, out)
    }

    #[test]
    fn placing_replaces_a_clicked_replaceable_cell() {
        for (cover, name) in [(86, "short grass"), (87, "one-layer snow")] {
            let (mut session, mut world, _) = survival_with_items();
            assert!(world.set_block(2, -60, 0, cover));
            let out = place(&mut session, &mut world, pos(2, -60, 0), 2, 1);
            assert_eq!(
                world.block(2, -60, 0),
                Some(10),
                "{name}: the held dirt replaces the clicked cell"
            );
            assert_eq!(
                world.block(2, -60, -1),
                Some(AIR),
                "{name}: the face neighbor stays empty"
            );
            let update = play_cb::BlockUpdate::decode(&out.broadcast[0]).unwrap();
            assert_eq!(update.location, pos(2, -60, 0));
            assert_eq!(update.block_state, 10);
        }
    }

    #[test]
    fn placing_beside_a_non_replaceable_snow_layer_still_uses_the_face_neighbor() {
        let (mut session, mut world, _) = survival_with_items();
        assert!(world.set_block(2, -60, 0, 88));
        place(&mut session, &mut world, pos(2, -60, 0), 2, 1);
        assert_eq!(world.block(2, -60, 0), Some(88));
        assert_eq!(world.block(2, -60, -1), Some(10));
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
    fn who_joins_for_the_first_time_has_nothing() {
        let (session, _, out) = survival_with_items();
        let content = inventory_content(&out);
        assert_eq!(content.container_id, 0);
        assert_eq!(content.items.len(), PLAYER_MENU_SLOTS);
        assert!(content.items.iter().all(Slot::is_empty));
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
        assert_eq!(out.broadcast.len(), 2, "block and break effect");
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
        assert_eq!(out.broadcast.len(), 2);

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
        assert!(slot_updates(&out).is_empty());
        let content = inventory_content(&out);
        assert_eq!(content.state_id, 2);
        assert_eq!(
            (content.items[36].count, content.carried_item.count),
            (33, 31),
            "a click with an old state id is played and answered with everything"
        );

        let out = feed(
            &mut session,
            &mut world,
            &ContainerClick {
                state_id: 2,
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
                state_id: 3,
                slot: 40,
                ..click.clone()
            },
        );
        assert!(out.own.is_empty(), "clicking an empty slot changes nothing");

        let out = feed(
            &mut session,
            &mut world,
            &ContainerClick {
                state_id: 3,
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
                state_id: 3,
                container_id: 3,
                ..click.clone()
            },
        );
        assert!(out.own.is_empty(), "unknown containers are ignored");

        let out = feed(
            &mut session,
            &mut world,
            &ContainerClick {
                state_id: 3,
                mode: 9,
                ..click.clone()
            },
        );
        assert!(out.own.is_empty(), "unknown click modes are ignored");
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
    fn recipes_unlock_with_items_and_survive_in_the_names() {
        let items = ItemRegistry::from_items_report(CRAFT_ITEMS).unwrap();
        let named: Vec<(String, Vec<u8>)> = ["planks", "crafting_table", "stick"]
            .iter()
            .zip(CRAFT_RECIPES)
            .map(|(name, text)| (format!("minecraft:{name}"), text.as_bytes().to_vec()))
            .collect();
        let advancement = |recipe: &str, item: &str| {
            format!(
                r#"{{"criteria":{{"has":{{"trigger":"minecraft:inventory_changed","conditions":{{"items":[{{"items":"minecraft:{item}"}}]}}}},"has_the_recipe":{{"trigger":"minecraft:recipe_unlocked","conditions":{{"recipe":"minecraft:{recipe}"}}}}}},"requirements":[["has_the_recipe","has"]],"rewards":{{"recipes":["minecraft:{recipe}"]}}}}"#
            )
            .into_bytes()
        };
        let advancements = vec![
            advancement("planks", "oak_log"),
            advancement("crafting_table", "oak_planks"),
            advancement("stick", "oak_planks"),
        ];
        let book = RecipeBook::load_with_unlocks(&items, &named, &advancements, &mut |_| None);
        let config = ServerConfig {
            items: Arc::new(items),
            recipes: Arc::new(book),
            ..Default::default()
        };
        let mut session = Session::new(config);
        let mut world = world();
        let out = join(&mut session, &mut world);
        let add = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == RecipeBookAdd::ID)
            .map(|p| RecipeBookAdd::decode(p).unwrap())
            .unwrap();
        assert!(
            add.entries.is_empty(),
            "nothing unlocked by an empty inventory"
        );
        session.inventory.player_slots = vec![Slot::empty(); PLAYER_MENU_SLOTS];
        let planks = item(&session, "minecraft:oak_planks");
        let log = item(&session, "minecraft:oak_log");
        session.inventory.player_slots[36] = stack(log, 1);
        let mut out = Output::default();
        session.tick(&mut out).unwrap();
        let first = RecipeBookAdd::decode(&out.own[0]).unwrap();
        assert_eq!(first.entries.len(), 1);
        assert_eq!(first.entries[0].flags, 3);
        assert_eq!(
            session.unlocked_recipe_names().unwrap(),
            ["minecraft:planks"]
        );
        session.inventory.player_slots[37] = stack(planks, 1);
        let mut out = Output::default();
        session.tick(&mut out).unwrap();
        assert_eq!(RecipeBookAdd::decode(&out.own[0]).unwrap().entries.len(), 2);
        // No change, no packet.
        let mut out = Output::default();
        session.tick(&mut out).unwrap();
        assert!(out.own.is_empty());
        assert_eq!(
            session.unlocked_recipe_names(),
            None,
            "everything known is saved as none"
        );
    }

    #[test]
    fn joining_sends_the_recipe_book_and_the_empty_settings() {
        let items = ItemRegistry::from_items_report(CRAFT_ITEMS).unwrap();
        let files: Vec<Vec<u8>> = CRAFT_RECIPES
            .iter()
            .map(|r| r.as_bytes().to_vec())
            .collect();
        let config = ServerConfig {
            items: Arc::new(items.clone()),
            recipes: Arc::new(RecipeBook::load(&items, &files, &mut |_| None)),
            ..Default::default()
        };
        let mut session = Session::new(config);
        let mut world = world();
        let out = join(&mut session, &mut world);
        let ids = ids(&out);
        assert!(ids.contains(&RecipeBookSettings::ID));
        let add = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == RecipeBookAdd::ID)
            .map(|p| RecipeBookAdd::decode(p).unwrap())
            .unwrap();
        assert!(add.replace);
        assert_eq!(add.entries.len(), CRAFT_RECIPES.len());
        assert!(
            !join_without_recipes().contains(&RecipeBookAdd::ID),
            "no recipes, no book"
        );
    }

    fn join_without_recipes() -> Vec<i32> {
        let mut session = Session::new(ServerConfig::default());
        let mut world = world();
        ids(&join(&mut session, &mut world))
    }

    #[test]
    fn a_place_recipe_packet_fills_the_grid_and_the_server_answers_with_the_slots() {
        let (mut session, mut world) = crafting_session();
        let planks = item(&session, "minecraft:oak_planks");
        let sticks = item(&session, "minecraft:stick");
        session.inventory.player_slots[36] = stack(planks, 4);
        let out = feed(
            &mut session,
            &mut world,
            &play_sb::PlaceRecipe {
                container_id: 0,
                recipe: 2,
                make_all: false,
            },
        );
        let updates = slot_updates(&out);
        let result = updates.iter().find(|u| u.slot == 0).unwrap();
        assert_eq!(result.item, stack(sticks, 4));
        assert!(updates.iter().any(|u| u.slot == 36));
        assert_eq!(session.inventory().player_slots[1], stack(planks, 1));
        assert!(!ids(&out).contains(&PlaceGhostRecipe::ID));

        let out = feed(
            &mut session,
            &mut world,
            &play_sb::PlaceRecipe {
                container_id: 0,
                recipe: 0,
                make_all: false,
            },
        );
        assert!(
            ids(&out).contains(&PlaceGhostRecipe::ID),
            "the log recipe needs a log the player lacks"
        );
        let other = feed(
            &mut session,
            &mut world,
            &play_sb::PlaceRecipe {
                container_id: 9,
                recipe: 2,
                make_all: false,
            },
        );
        assert!(other.own.is_empty(), "another container is ignored");
    }

    #[test]
    fn the_book_settings_are_kept_per_book() {
        let (mut session, mut world) = crafting_session();
        feed(
            &mut session,
            &mut world,
            &ChangeRecipeBookSettings {
                book: 0,
                open: true,
                filtering: true,
            },
        );
        feed(
            &mut session,
            &mut world,
            &ChangeRecipeBookSettings {
                book: 9,
                open: true,
                filtering: true,
            },
        );
        assert_eq!(
            session.book[0],
            BookSetting {
                open: true,
                filtering: true
            }
        );
        assert_eq!(session.book[1], BookSetting::default());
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
    fn the_drop_key_throws_one_item_or_one_whole_craft_and_all_with_control() {
        let (mut session, mut world) = crafting_session();
        let log = item(&session, "minecraft:oak_log");
        let planks = item(&session, "minecraft:oak_planks");
        session.inventory.player_slots[36] = stack(log, 5);
        let mut throw = |slot, button| -> Vec<Slot> {
            let out = menu_click(&mut session, &mut world, slot, button, MODE_THROW);
            out.drops.into_iter().map(|drop| drop.stack).collect()
        };
        assert_eq!(throw(36, 0), [stack(log, 1)]);
        assert_eq!(throw(36, 1), [stack(log, 4)]);
        assert_eq!(throw(36, 0), []);
        session.inventory.player_slots[9] = stack(log, 3);
        menu_click(&mut session, &mut world, 9, CLICK_LEFT, MODE_PICKUP);
        menu_click(&mut session, &mut world, 1, CLICK_LEFT, MODE_PICKUP);
        let mut throw = |button| -> Vec<Slot> {
            let out = menu_click(&mut session, &mut world, 0, button, MODE_THROW);
            out.drops.into_iter().map(|drop| drop.stack).collect()
        };
        assert_eq!(throw(0), [stack(planks, 4)]);
        assert_eq!(throw(1), [stack(planks, 4), stack(planks, 4)]);
        assert_eq!(throw(1), []);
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
    fn a_menu_click_is_applied_with_an_old_state_but_not_for_another_container() {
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
        let content = inventory_content(&out);
        assert_eq!((content.container_id, content.state_id), (id, state_id + 1));
        assert!(content.items[37].is_empty());
        assert_eq!(content.carried_item, stack(log, 4));
        assert_eq!(session.inventory().cursor, stack(log, 4));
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

    const CHEST_BLOCKS: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:chest": {"states": [{"id": 300, "default": true}]}
    }"#;
    const CHEST_BLOCK: u32 = 300;

    fn chest_config() -> ServerConfig {
        ServerConfig {
            game_mode: GameMode::Survival,
            items: Arc::new(ItemRegistry::from_items_report(CRAFT_ITEMS).unwrap()),
            blocks: Arc::new(BlockRegistry::from_blocks_report(CHEST_BLOCKS).unwrap()),
            ..Default::default()
        }
    }

    fn chest_session(config: &ServerConfig, world: &mut ServerWorld) -> Session {
        let mut session = Session::new(config.clone());
        join(&mut session, world);
        session.inventory.player_slots = vec![Slot::empty(); PLAYER_MENU_SLOTS];
        session
    }

    fn chest_click(session: &mut Session, world: &mut ServerWorld, slot: i16, mode: i32) -> Output {
        let open = session.inventory.open_container.as_ref().unwrap();
        let click = ContainerClick {
            container_id: open.id,
            state_id: open.state_id,
            slot,
            button: CLICK_LEFT,
            mode,
            changed_slots: Vec::new(),
            cursor: None,
        };
        feed(session, world, &click)
    }

    #[test]
    fn a_chest_opens_stores_items_and_shares_them_between_players() {
        let config = chest_config();
        let mut world = world();
        assert!(world.set_block(2, -61, 0, CHEST_BLOCK));
        let mut first = chest_session(&config, &mut world);
        let planks = item(&first, "minecraft:oak_planks");
        first.inventory.player_slots[36] = stack(planks, 20);

        let out = place(&mut first, &mut world, pos(2, -61, 0), 1, 1);
        let screen = out
            .own
            .iter()
            .find(|p| packet_id(p).unwrap() == OpenScreen::ID)
            .map(|p| OpenScreen::decode(p).unwrap())
            .unwrap();
        assert_eq!(screen.kind, menu_of("chest", false));
        let content = inventory_content(&out);
        assert_eq!(content.items.len(), 63);
        assert_eq!(
            content.items[54],
            stack(planks, 20),
            "the hotbar follows the rows"
        );
        assert_eq!(world.block(2, -60, 0), Some(AIR), "nothing is placed");

        chest_click(&mut first, &mut world, 54, MODE_PICKUP);
        let out = chest_click(&mut first, &mut world, 4, MODE_PICKUP);
        let content = inventory_content(&out);
        assert_eq!(content.items[4], stack(planks, 20));
        assert!(first.inventory.player_slots[36].is_empty());
        assert!(first.inventory.cursor.is_empty());

        let stale = ContainerClick {
            container_id: screen.container_id,
            state_id: -5,
            slot: 4,
            button: CLICK_LEFT,
            mode: MODE_PICKUP,
            changed_slots: Vec::new(),
            cursor: None,
        };
        let out = feed(&mut first, &mut world, &stale);
        let content = inventory_content(&out);
        assert!(content.items[4].is_empty(), "stale clicks are played too");
        assert_eq!(content.carried_item, stack(planks, 20));
        chest_click(&mut first, &mut world, 4, MODE_PICKUP);

        feed(
            &mut first,
            &mut world,
            &CloseContainer {
                container_id: screen.container_id,
            },
        );
        assert!(first.inventory.open_container.is_none());

        let mut second = chest_session(&config, &mut world);
        let out = place(&mut second, &mut world, pos(2, -61, 0), 1, 1);
        assert_eq!(inventory_content(&out).items[4], stack(planks, 20));
        let out = chest_click(&mut second, &mut world, 4, MODE_QUICK_MOVE);
        let content = inventory_content(&out);
        assert!(content.items[4].is_empty());
        assert_eq!(second.inventory.player_slots[44], stack(planks, 20));
        assert!(config.chests.lock().unwrap().is_empty());
    }

    #[test]
    fn breaking_a_chest_drops_what_it_holds() {
        let config = ServerConfig {
            game_mode: GameMode::Creative,
            ..chest_config()
        };
        let mut world = world();
        assert!(world.set_block(2, -61, 0, CHEST_BLOCK));
        let mut session = chest_session(&config, &mut world);
        let planks = item(&session, "minecraft:oak_planks");
        let mut rows = vec![Slot::empty(); 27];
        rows[0] = stack(planks, 5);
        rows[26] = stack(planks, 7);
        config.chests.lock().unwrap().set((2, -61, 0), &rows);
        let out = dig(&mut session, &mut world, pos(2, -61, 0), 1);
        assert_eq!(world.block(2, -61, 0), Some(AIR));
        let dropped: Vec<i32> = out.drops.iter().map(|drop| drop.stack.count).collect();
        assert!(dropped.contains(&5) && dropped.contains(&7), "{dropped:?}");
        assert!(config.chests.lock().unwrap().is_empty());
    }

    mod oracle_crafting;
    mod window_clicks;
}

#[cfg(test)]
mod experience_tests {
    use super::experience_level;

    #[test]
    fn levels_follow_the_wiki_point_table() {
        assert_eq!(experience_level(0), (0, 0.0));
        assert_eq!(experience_level(7), (1, 0.0));
        assert_eq!(experience_level(16), (2, 0.0));
        // Totals at level 15, 16 and 30 from the Wiki's Experience page.
        assert_eq!(experience_level(315), (15, 0.0));
        assert_eq!(experience_level(352), (16, 0.0));
        assert_eq!(experience_level(1395), (30, 0.0));
        let (level, progress) = experience_level(5);
        assert_eq!(level, 0);
        assert!((progress - 5.0 / 7.0).abs() < 1.0e-6);
    }

    #[test]
    fn a_dead_player_leaves_seven_points_per_level_up_to_a_hundred() {
        use super::Session;
        assert_eq!(Session::death_experience(0), 0);
        assert_eq!(Session::death_experience(55), 5 * 7, "level 5");
        assert_eq!(
            Session::death_experience(1395),
            100,
            "level 30 would be 210"
        );
    }
}
