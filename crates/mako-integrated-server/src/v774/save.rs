use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use mako_protocol::v774::chunk::SECTION_BLOCKS;
use mako_world_v774::{BlockRegistry, BlockState, ItemRegistry, Section};

pub use crate::save::SaveLock;
use crate::save::write_atomic;
use crate::save::{
    GameMode, PlayerState, SaveError, SavedRegion, clean_name, folder_name, valid_folder,
};

use super::advancements::{SavedAdvancements, read_saved};
use super::mobs;
use super::terrain_vanilla::VanillaFiles;
use super::world::first_use_order;

pub const FORMAT_VERSION: u32 = 1;
/// The world file of a hardcore world. A version that knows only format 1 would play it as a
/// normal one and write it back without the mark; this makes it refuse.
const HARDCORE_FORMAT: u32 = 2;
const VANILLA_FORMAT: u32 = 3;
/// What new worlds get. 1.8.9 counts its own generators (`overworld::GENERATOR_VERSION`).
const NEW_GENERATOR: u32 = 2;
const VANILLA_GENERATOR: u32 = 3;
const VANILLA_SWITCH: &str = "MAKO_VANILLA_WORLDGEN";
pub const PLAYER_FORMAT: u32 = 1;
pub const ENTITY_FORMAT: u32 = 1;

const META_FILE: &str = "world.json";
const CHUNK_FILE: &str = "chunks.bin";
const PLAYER_DIR: &str = "players";
const ENTITY_FILE: &str = "entities.json";
const CONTAINER_FILE: &str = "containers.json";
const MOB_FILE: &str = "mobs.json";
pub const MOB_FORMAT: u32 = 1;
/// More do not live in a world. Versions up to 0.2.1 put a file with more than 16,384 aside.
pub(super) const MAX_SAVED_MOBS: usize = 65_536;
/// More orbs neither lie in a world nor are saved.
pub(super) const MAX_SAVED_ORBS: usize = 4096;
/// Room for that many mobs and for more chunks than a player sees in weeks of flying.
const MAX_MOB_BYTES: u64 = 64 * 1024 * 1024;
pub const CONTAINER_FORMAT: u32 = 1;
const MAX_SAVED_CONTAINERS: usize = 65_536;
const MAX_ENTITY_BYTES: u64 = 8 * 1024 * 1024;
/// 48 MiB for what the items hold (`item_data.rs`) and room for some 30,000 full chests.
const MAX_CONTAINER_BYTES: u64 = 128 * 1024 * 1024;
const MAX_SAVED_ITEM_ENTITIES: usize = 4096;
const MAGIC: &[u8; 4] = b"M774";
const MAX_META_BYTES: u64 = 64 * 1024;
const MAX_PLAYER_BYTES: u64 = 1024 * 1024;
const MAX_CHUNK_COUNT: usize = 70_000;
/// What a chunk takes at least, as only those with a section are saved.
const MIN_CHUNK_BYTES: usize = 9 + 5 + 2 * SECTION_BLOCKS;
const MAX_SECTIONS_PER_CHUNK: usize = 32;
const MAX_PALETTE: usize = SECTION_BLOCKS;
const MAX_STATE_NAME_CHARS: usize = 256;
const MAX_INVENTORY_SLOTS: usize = 64;
const MAX_ITEM_COUNT: i64 = 99;
const MAX_WORLDS: usize = 256;
const FOLDER_ATTEMPTS: u32 = 1000;
const LZ4_RATIO_LIMIT: u64 = 512;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorldTypeV774 {
    #[default]
    Flat,
    Generated,
}

/// What makes the land of a world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Land {
    Flat,
    First,
    Second,
    Vanilla,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldMetaV774 {
    pub format: u32,
    pub name: String,
    pub seed: i64,
    pub created: i64,
    pub last_played: i64,
    pub game_mode: GameMode,
    #[serde(default)]
    pub world_type: WorldTypeV774,
    #[serde(default)]
    pub time_of_day: i64,
    /// 0 peaceful to 3 hard; worlds saved before it was kept are Normal.
    #[serde(default = "normal_difficulty")]
    pub difficulty: u8,
    /// The terrain generator of a generated world; worlds saved before there was a second
    /// one keep the first.
    #[serde(default = "first_generator")]
    pub generator: u32,
    #[serde(default)]
    pub weather: crate::v774::weather::SavedWeather,
    #[serde(default)]
    pub hardcore: bool,
    /// Whether the player may use commands. Worlds saved before there was a choice: in Creative.
    #[serde(default)]
    pub commands: Option<bool>,
    /// The player of a hardcore world has died: no player file brings the life back.
    #[serde(default)]
    pub over: bool,
    /// Whose player file the world goes on with, whatever account plays it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<String>,
}

fn first_generator() -> u32 {
    1
}

fn normal_difficulty() -> u8 {
    2
}

impl WorldMetaV774 {
    pub fn allows_commands(&self) -> bool {
        !self.hardcore
            && self
                .commands
                .unwrap_or(self.game_mode == GameMode::Creative)
    }

    pub fn new(
        name: &str,
        seed: i64,
        game_mode: GameMode,
        world_type: WorldTypeV774,
        now_ms: i64,
    ) -> Result<Self, SaveError> {
        Ok(Self {
            format: FORMAT_VERSION,
            name: clean_name(name)?,
            seed,
            created: now_ms,
            last_played: now_ms,
            game_mode,
            world_type,
            time_of_day: 0,
            difficulty: normal_difficulty(),
            generator: NEW_GENERATOR,
            weather: Default::default(),
            hardcore: false,
            commands: None,
            over: false,
            player: None,
        })
    }

    fn use_vanilla_generator(&mut self) {
        if self.world_type == WorldTypeV774::Generated {
            self.format = VANILLA_FORMAT;
            self.generator = VANILLA_GENERATOR;
        }
    }

    fn validate(&self) -> Result<(), SaveError> {
        if clean_name(&self.name).is_err() {
            return Err(SaveError::damaged("world file", "the name is not valid"));
        }
        self.land().map(|_| ())
    }

    /// Only changed blocks are saved, so a world must never open with other land than its own:
    /// a number that is not known here is an error.
    pub(super) fn land(&self) -> Result<Land, SaveError> {
        match (self.world_type, self.generator) {
            (WorldTypeV774::Flat, 1 | 2) => Ok(Land::Flat),
            (WorldTypeV774::Generated, 1) => Ok(Land::First),
            (WorldTypeV774::Generated, 2) => Ok(Land::Second),
            (WorldTypeV774::Generated, VANILLA_GENERATOR) => Ok(Land::Vanilla),
            (_, found @ 0) | (WorldTypeV774::Flat, found @ VANILLA_GENERATOR) => {
                Err(SaveError::Unknown {
                    what: "terrain",
                    found,
                })
            }
            (_, found) => Err(SaveError::NewerTerrain { found }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedVitalsV774 {
    pub health: f32,
    pub food: i64,
    pub saturation: f32,
    pub exhaustion: f32,
    pub food_timer: i64,
    pub fall_distance: f32,
    #[serde(default = "full_air")]
    pub air: i32,
    /// Ticks left burning (negative: not burning).
    #[serde(default)]
    pub fire: i32,
}

fn full_air() -> i32 {
    crate::v774::vitals::MAX_AIR
}

impl SavedVitalsV774 {
    fn is_valid(&self) -> bool {
        self.health.is_finite()
            && (0.0..=20.0).contains(&self.health)
            && (0..=20).contains(&self.food)
            && self.saturation.is_finite()
            && (0.0..=20.0).contains(&self.saturation)
            && self.exhaustion.is_finite()
            && (0.0..=16.0).contains(&self.exhaustion)
            && (0..=80).contains(&self.food_timer)
            && self.fall_distance.is_finite()
            && (0.0..=1.0e6).contains(&self.fall_distance)
            && (-20..=crate::v774::vitals::MAX_AIR).contains(&self.air)
            && (-20..=6000).contains(&self.fire)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemPatch {
    pub version: u32,
    /// What the item has beside its kind and count (`item_data.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
}

impl Default for ItemPatch {
    fn default() -> Self {
        Self {
            version: 1,
            data: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedItemV774 {
    pub item: String,
    pub count: i64,
    #[serde(default)]
    pub patch: ItemPatch,
}

impl SavedItemV774 {
    fn is_valid(&self) -> bool {
        valid_item_name(&self.item) && (1..=MAX_ITEM_COUNT).contains(&self.count)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSlotV774 {
    pub slot: i64,
    #[serde(flatten)]
    pub stack: SavedItemV774,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerDataV774 {
    pub format: u32,
    #[serde(default)]
    pub dead: bool,
    /// Died in a hardcore world and looks on.
    #[serde(default)]
    pub spectator: bool,
    /// 0 survival, 1 creative, 2 adventure, 3 spectator; the world's own without one.
    #[serde(default)]
    pub mode: Option<u8>,
    #[serde(default)]
    pub vitals: Option<SavedVitalsV774>,
    #[serde(default)]
    pub position: Option<PlayerState>,
    #[serde(default)]
    pub selected: i64,
    #[serde(default)]
    pub inventory: Vec<SavedSlotV774>,
    /// Total experience points.
    #[serde(default)]
    pub experience: i32,
    #[serde(default)]
    pub score: i32,
    /// The head of the bed the player last used.
    #[serde(default)]
    pub bed: Option<[i32; 3]>,
    /// The unlocked recipes (`minecraft:stick`); `None` in worlds saved before unlocks.
    #[serde(default)]
    pub recipes: Option<Vec<String>>,
    /// What the player has reached; `None` in worlds saved before advancements.
    #[serde(default, deserialize_with = "read_saved")]
    pub advancements: Option<SavedAdvancements>,
}

impl Default for PlayerDataV774 {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayerDataV774 {
    pub fn new() -> Self {
        Self {
            format: PLAYER_FORMAT,
            dead: false,
            spectator: false,
            mode: None,
            vitals: None,
            position: None,
            selected: 0,
            inventory: Vec::new(),
            experience: 0,
            score: 0,
            bed: None,
            recipes: None,
            advancements: None,
        }
    }

    fn validate(&self) -> Result<(), SaveError> {
        const WHAT: &str = "player file";
        if self.vitals.is_some_and(|v| !v.is_valid()) {
            return Err(SaveError::damaged(WHAT, "the vitals are not valid"));
        }
        if self.position.is_some_and(|p| !p.is_valid()) {
            return Err(SaveError::damaged(WHAT, "the position is not valid"));
        }
        if self.inventory.len() > MAX_INVENTORY_SLOTS {
            return Err(SaveError::damaged(WHAT, "too many inventory slots"));
        }
        if !(0..9).contains(&self.selected) {
            return Err(SaveError::damaged(WHAT, "the selected slot is not valid"));
        }
        Ok(())
    }
}

/// A dropped item lying in the world.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedItemEntityV774 {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub age: u32,
    pub pickup_delay: u32,
    #[serde(flatten)]
    pub stack: SavedItemV774,
}

impl SavedItemEntityV774 {
    fn is_valid(&self) -> bool {
        self.position
            .iter()
            .all(|v| v.is_finite() && v.abs() < 3.0e7)
            && self
                .velocity
                .iter()
                .all(|v| v.is_finite() && v.abs() < 100.0)
            && self.age <= 1_000_000
            && self.pickup_delay <= 32_767
            && self.stack.is_valid()
            && self.stack.patch.version == ENTITY_FORMAT
    }
}

/// A mob standing in the world.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedMobV774 {
    pub kind: String,
    pub position: [f64; 3],
    pub yaw: f32,
    pub health: f32,
    pub age: u32,
    #[serde(default)]
    pub persistent: bool,
    #[serde(default)]
    pub colour: u8,
    #[serde(default)]
    pub sheared: bool,
    #[serde(default)]
    pub growth: i32,
    #[serde(default)]
    pub breed_wait: u32,
    /// It sits on the chicken under it.
    #[serde(default)]
    pub rides: bool,
    /// A chicken that is or was ridden.
    #[serde(default)]
    pub ridden: bool,
    /// What it wears and holds; worlds of an older Mako do not say.
    #[serde(default)]
    pub gear: Option<Vec<SavedSlotV774>>,
}

impl SavedMobV774 {
    pub(super) fn is_valid(&self) -> bool {
        !self.kind.is_empty()
            && self.kind.len() <= 32
            && self
                .position
                .iter()
                .all(|v| v.is_finite() && v.abs() < 3.0e7)
            && self.yaw.is_finite()
            && self.health.is_finite()
            && (0.0..=1024.0).contains(&self.health)
            && self.age <= 100_000_000
            && self
                .gear
                .iter()
                .flatten()
                .all(|piece| piece.stack.is_valid())
    }
}

/// Experience on the ground.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedOrbV774 {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub value: i32,
    pub age: u32,
}

impl SavedOrbV774 {
    /// The real server saves the value as a short.
    pub(super) fn is_valid(&self) -> bool {
        let within = |list: &[f64; 3], most: f64| list.iter().all(|v| v.abs() < most);
        within(&self.position, 3.0e7)
            && within(&self.velocity, 100.0)
            && (1..=i32::from(i16::MAX)).contains(&self.value)
            && self.age < mobs::ORB_LIFETIME
    }
}

/// The mobs of a world, its experience and the chunks that already got their animals.
/// `mobs/file.rs` writes the file.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SavedMobsV774 {
    pub mobs: Vec<SavedMobV774>,
    /// Mobs that this version cannot read, as they stand in the file.
    #[serde(skip)]
    pub others: mobs::OtherMobs,
    /// Versions up to 0.2.1 do not know this field.
    pub orbs: Vec<SavedOrbV774>,
    pub populated: Vec<[i32; 2]>,
    /// The chunks that do not fit in `populated`. Versions up to 0.2.1 do not know this field.
    pub populated_far: Vec<SavedRegion>,
}

impl SavedMobsV774 {
    fn is_empty(&self) -> bool {
        self.mobs.is_empty()
            && self.others.is_empty()
            && self.orbs.is_empty()
            && self.populated.is_empty()
            && self.populated_far.is_empty()
    }
}

/// The state of the fire and the work of a furnace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedStoveV774 {
    pub lit_left: i32,
    pub lit_total: i32,
    pub cook: i32,
    pub cook_total: i32,
    pub experience_hundredths: i64,
}

/// The stored items of one container block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedContainerV774 {
    pub position: [i32; 3],
    pub items: Vec<SavedSlotV774>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub furnace: Option<SavedStoveV774>,
}

impl SavedContainerV774 {
    fn is_valid(&self) -> bool {
        self.position.iter().all(|v| v.abs() < 30_000_000)
            && self.items.len() <= MAX_INVENTORY_SLOTS
            && self.items.iter().all(|slot| slot.stack.is_valid())
    }
}

#[derive(Serialize, Deserialize)]
struct ContainerFileV774 {
    format: u32,
    containers: Vec<SavedContainerV774>,
}

#[derive(Serialize, Deserialize)]
struct EntityFileV774 {
    format: u32,
    items: Vec<SavedItemEntityV774>,
}

fn valid_item_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_STATE_NAME_CHARS
        && name.bytes().all(|b| {
            b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || matches!(b, b'_' | b'/' | b'.' | b':' | b'-')
        })
}

fn valid_state_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_STATE_NAME_CHARS
        && name.bytes().all(|b| {
            b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || matches!(
                    b,
                    b'_' | b'/' | b'.' | b':' | b'-' | b'[' | b']' | b'=' | b','
                )
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedChunkV774 {
    pub sections: Vec<(u8, Section)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChunkStoreV774 {
    chunks: BTreeMap<(i32, i32), SavedChunkV774>,
}

impl ChunkStoreV774 {
    pub fn get(&self, cx: i32, cz: i32) -> Option<&SavedChunkV774> {
        self.chunks.get(&(cx, cz))
    }

    pub fn insert(&mut self, cx: i32, cz: i32, chunk: SavedChunkV774) -> bool {
        let changed = self.chunks.get(&(cx, cz)) != Some(&chunk);
        self.chunks.insert((cx, cz), chunk);
        changed
    }

    pub fn remove(&mut self, cx: i32, cz: i32) -> bool {
        self.chunks.remove(&(cx, cz)).is_some()
    }

    pub fn positions(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.chunks.keys().copied()
    }

    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// The chunk file. `decode` reads whatever comes out of here.
    pub fn encode(&self, registry: &BlockRegistry) -> Result<Vec<u8>, SaveError> {
        // The size in front of the packed data has 32 bits.
        let check_size = |bytes: usize| match u32::try_from(bytes) {
            Ok(_) => Ok(()),
            Err(_) => Err(SaveError::damaged("chunk file", "it would be too large")),
        };
        let sections: usize = self.chunks.values().map(|c| c.sections.len()).sum();
        check_size(sections * 2 * SECTION_BLOCKS)?;
        let mut raw =
            Vec::with_capacity(4 + self.chunks.len() * 9 + sections * (2 * SECTION_BLOCKS + 256));
        let mut names = HashMap::new();
        raw.extend_from_slice(&(self.chunks.len() as u32).to_le_bytes());
        for ((cx, cz), chunk) in &self.chunks {
            raw.extend_from_slice(&cx.to_le_bytes());
            raw.extend_from_slice(&cz.to_le_bytes());
            raw.push(chunk.sections.len() as u8);
            for (y, section) in &chunk.sections {
                write_section(&mut raw, *y, section, registry, &mut names)?;
            }
        }
        check_size(raw.len())?;
        let mut out = Vec::with_capacity(raw.len() / 4 + 8);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(FORMAT_VERSION as u16).to_le_bytes());
        out.extend_from_slice(&lz4_flex::block::compress_prepend_size(&raw));
        Ok(out)
    }

    pub fn decode(bytes: &[u8], registry: &BlockRegistry) -> Result<Self, SaveError> {
        const WHAT: &str = "chunk file";
        if bytes.len() < 10 || &bytes[..4] != MAGIC {
            return Err(SaveError::damaged(WHAT, "it is not a world chunk file"));
        }
        let version = u32::from(u16::from_le_bytes([bytes[4], bytes[5]]));
        if version > FORMAT_VERSION {
            return Err(SaveError::Newer {
                what: WHAT,
                found: version,
            });
        }
        if version != FORMAT_VERSION {
            return Err(SaveError::Unknown {
                what: WHAT,
                found: version,
            });
        }
        let packed = &bytes[6..];
        let claimed = u32::from_le_bytes([packed[0], packed[1], packed[2], packed[3]]) as u64;
        let limit = (packed.len() as u64)
            .saturating_mul(LZ4_RATIO_LIMIT)
            .saturating_add(64);
        let most = 4 + MAX_CHUNK_COUNT as u64
            * (9 + MAX_SECTIONS_PER_CHUNK as u64
                * (3 + MAX_PALETTE as u64 * (2 + MAX_STATE_NAME_CHARS as u64)
                    + 2 * SECTION_BLOCKS as u64));
        if claimed > limit || claimed > most {
            return Err(SaveError::damaged(WHAT, "the size is not possible"));
        }
        let raw = lz4_flex::block::decompress_size_prepended(packed)
            .map_err(|_| SaveError::damaged(WHAT, "it cannot be unpacked"))?;
        Self::parse(&raw, registry)
    }

    fn parse(raw: &[u8], registry: &BlockRegistry) -> Result<Self, SaveError> {
        const WHAT: &str = "chunk file";
        let mut cursor = Cursor { bytes: raw, at: 0 };
        let count = cursor.u32()? as usize;
        if count > most_chunks(raw.len()) {
            return Err(SaveError::damaged(WHAT, "too many chunks"));
        }
        let mut store = Self::default();
        for _ in 0..count {
            let cx = cursor.u32()? as i32;
            let cz = cursor.u32()? as i32;
            let section_count = usize::from(cursor.u8()?);
            if section_count > MAX_SECTIONS_PER_CHUNK {
                return Err(SaveError::damaged(WHAT, "too many sections"));
            }
            let mut sections = Vec::with_capacity(section_count);
            let mut previous = None;
            for _ in 0..section_count {
                let y = cursor.u8()?;
                if previous.is_some_and(|p| p >= y) {
                    return Err(SaveError::damaged(WHAT, "the sections are out of order"));
                }
                previous = Some(y);
                sections.push((y, parse_section(&mut cursor, registry)?));
            }
            if store
                .chunks
                .insert((cx, cz), SavedChunkV774 { sections })
                .is_some()
            {
                return Err(SaveError::damaged(WHAT, "a chunk is listed twice"));
            }
        }
        if cursor.at != raw.len() {
            return Err(SaveError::damaged(WHAT, "there is extra data at the end"));
        }
        Ok(store)
    }
}

/// How many chunks a file of this size, unpacked, may have. More than `MAX_CHUNK_COUNT` are fine when
/// there is as much data as they need: then their number costs no memory that the data did not.
fn most_chunks(bytes: usize) -> usize {
    MAX_CHUNK_COUNT.max(bytes / MIN_CHUNK_BYTES)
}

/// The section's states in the order its cells first use them, and each cell's place in that list.
fn section_palette(section: &Section) -> (Vec<BlockState>, [u16; SECTION_BLOCKS]) {
    let mut cells = [0u16; SECTION_BLOCKS];
    match section {
        Section::Uniform(state) => (vec![*state], cells),
        Section::Palette {
            palette,
            cells: packed,
        } => {
            let mut indices = [0; SECTION_BLOCKS];
            packed.unpack(&mut indices);
            let (order, remap) = first_use_order(palette, &indices);
            for (cell, &index) in cells.iter_mut().zip(indices.iter()) {
                *cell = remap[usize::from(index)];
            }
            (order, cells)
        }
        Section::Direct(states) => {
            let mut palette = Vec::new();
            let mut lookup: HashMap<BlockState, u16> = HashMap::new();
            for (cell, &state) in cells.iter_mut().zip(states.iter()) {
                *cell = *lookup.entry(state).or_insert_with(|| {
                    palette.push(state);
                    (palette.len() - 1) as u16
                });
            }
            (palette, cells)
        }
    }
}

fn write_section(
    raw: &mut Vec<u8>,
    y: u8,
    section: &Section,
    registry: &BlockRegistry,
    names: &mut HashMap<BlockState, String>,
) -> Result<(), SaveError> {
    let (palette, indices) = section_palette(section);
    raw.push(y);
    raw.extend_from_slice(&(palette.len() as u16).to_le_bytes());
    for state in palette {
        let name = match names.entry(state) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let Some(name) = registry.state_name(state) else {
                    return Err(SaveError::damaged(
                        "chunk file",
                        "a block state has no name",
                    ));
                };
                if !valid_state_name(&name) || name.len() > u16::MAX as usize {
                    return Err(SaveError::damaged(
                        "chunk file",
                        "a block state name is not valid",
                    ));
                }
                entry.insert(name)
            }
        };
        raw.extend_from_slice(&(name.len() as u16).to_le_bytes());
        raw.extend_from_slice(name.as_bytes());
    }
    for index in indices {
        raw.extend_from_slice(&index.to_le_bytes());
    }
    Ok(())
}

fn parse_section(cursor: &mut Cursor, registry: &BlockRegistry) -> Result<Section, SaveError> {
    const WHAT: &str = "chunk file";
    let palette_len = usize::from(cursor.u16()?);
    if palette_len == 0 || palette_len > MAX_PALETTE {
        return Err(SaveError::damaged(WHAT, "the palette size is not possible"));
    }
    let mut palette = Vec::with_capacity(palette_len);
    for _ in 0..palette_len {
        let len = usize::from(cursor.u16()?);
        if len == 0 || len > MAX_STATE_NAME_CHARS {
            return Err(SaveError::damaged(WHAT, "a block state name is not valid"));
        }
        let bytes = cursor.take(len)?;
        let Ok(name) = std::str::from_utf8(bytes) else {
            return Err(SaveError::damaged(WHAT, "a block state name is not valid"));
        };
        if !valid_state_name(name) {
            return Err(SaveError::damaged(WHAT, "a block state name is not valid"));
        }
        let Some(state) = registry.state_by_name(name) else {
            return Err(SaveError::damaged(WHAT, "a block state is unknown"));
        };
        palette.push(state);
    }
    let mut states = [0u32; SECTION_BLOCKS];
    for slot in states.iter_mut() {
        let index = usize::from(cursor.u16()?);
        let Some(&state) = palette.get(index) else {
            return Err(SaveError::damaged(WHAT, "a palette index is out of range"));
        };
        *slot = state;
    }
    Ok(Section::from_states(&states))
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], SaveError> {
        let end = self
            .at
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len())
            .ok_or(SaveError::damaged("chunk file", "it is cut short"))?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, SaveError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, SaveError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, SaveError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

#[derive(Debug)]
pub struct WorldEntryV774 {
    pub folder: String,
    pub meta: Result<WorldMetaV774, String>,
}

#[derive(Debug)]
pub struct SaveTarget {
    dir: PathBuf,
    pub meta: WorldMetaV774,
    pub chunks: ChunkStoreV774,
    pub item_entities: Vec<SavedItemEntityV774>,
    pub mobs: SavedMobsV774,
    pub containers: Vec<SavedContainerV774>,
    pub blocks: Arc<BlockRegistry>,
    pub items: Arc<ItemRegistry>,
    pub vanilla: Option<VanillaFiles>,
    /// `chunks` has changes that are not in the file yet.
    chunks_unsaved: bool,
    _lock: SaveLock,
}

impl SaveTarget {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Players without an account were saved under the id 0 before they sent the id of their name.
    /// The owner of the world gets that file under its own id; a guest does not.
    pub fn hand_over_nameless_player(&self, owner: u128) {
        if player_path(&self.dir, owner).exists() {
            return;
        }
        let handed = self.load_player(0).and_then(|data| match data {
            Some(data) => self.write_player(owner, &data),
            None => Ok(()),
        });
        if let Err(error) = handed {
            log::error!("cannot hand the old player file over: {error}");
        }
    }

    /// The player file the world goes on with when `uuid` plays: real singleplayer keeps its one
    /// player in `level.dat`, whatever the account (Minecraft Wiki, "Java Edition level format").
    /// A world from before this was kept goes on with the only file it has.
    pub fn choose_player(&mut self, uuid: u128) -> u128 {
        let parse = |name: &str| u128::from_str_radix(name, 16).ok();
        if let Some(player) = self.owner() {
            return player;
        }
        let player = if player_path(&self.dir, uuid).is_file() {
            uuid
        } else {
            let files = fs::read_dir(self.dir.join(PLAYER_DIR));
            let mut players = files
                .into_iter()
                .flatten()
                .filter_map(|file| parse(file.ok()?.path().file_stem()?.to_str()?))
                .take(2);
            match (players.next(), players.next()) {
                (Some(only), None) => only,
                _ => uuid,
            }
        };
        self.meta.player = Some(format!("{player:032x}"));
        player
    }

    /// The player file of the one whose world this is, once `choose_player` found it.
    pub fn owner(&self) -> Option<u128> {
        u128::from_str_radix(self.meta.player.as_deref()?, 16).ok()
    }

    pub fn has_player(&self, uuid: u128) -> bool {
        player_path(&self.dir, uuid).is_file()
    }

    /// `None` for a player without a file, or with a damaged one, which is kept aside. After an
    /// error the player must not play: the next save would replace a file that may be fine.
    pub fn load_player(&self, uuid: u128) -> Result<Option<PlayerDataV774>, SaveError> {
        keep_damaged_aside(&player_path(&self.dir, uuid), read_player(&self.dir, uuid))
    }

    pub fn write_player(&self, uuid: u128, data: &PlayerDataV774) -> Result<(), SaveError> {
        write_player(&self.dir, uuid, data)
    }

    pub fn write_meta_now(&mut self, now: i64) -> Result<(), SaveError> {
        self.meta.last_played = now;
        write_meta(&self.dir, &self.meta)
    }

    pub fn write_chunks(&self) -> Result<(), SaveError> {
        write_chunks(&self.dir, &self.chunks, &self.blocks)
    }

    /// Writes the chunks if they `changed` now or before a save that failed.
    pub fn save_chunks(&mut self, changed: bool) -> Result<(), SaveError> {
        self.chunks_unsaved |= changed;
        if self.chunks_unsaved {
            self.write_chunks()?;
            self.chunks_unsaved = false;
        }
        Ok(())
    }

    pub fn write_item_entities(&self, items: &[SavedItemEntityV774]) -> Result<(), SaveError> {
        write_item_entities(&self.dir, items)
    }

    pub fn write_mobs(&self, mobs: &SavedMobsV774) -> Result<(), SaveError> {
        write_mobs(&self.dir, mobs)
    }

    pub fn write_containers(&self, containers: &[SavedContainerV774]) -> Result<(), SaveError> {
        write_containers(&self.dir, containers)
    }
}

/// What `path` holds. A damaged file is kept as `<name>.json.damaged` and the world goes on without
/// it. After any other error the file may be fine, and the next save would replace it.
fn keep_damaged_aside<T: Default>(path: &Path, read: Result<T, SaveError>) -> Result<T, SaveError> {
    match read {
        Err(error @ SaveError::Damaged { what, .. }) => {
            let aside = path.with_extension("json.damaged");
            log::error!(
                "{} is damaged ({error}); keeping it as {}",
                path.display(),
                aside.display()
            );
            fs::rename(path, &aside).map_err(SaveError::io(what))?;
            Ok(T::default())
        }
        other => other,
    }
}

#[derive(Debug, Clone)]
pub struct SavesV774 {
    root: Option<PathBuf>,
}

impl SavesV774 {
    pub fn new(root: Option<PathBuf>) -> Self {
        Self { root }
    }

    pub fn dir(&self, folder: &str) -> Result<PathBuf, SaveError> {
        let root = self.root.as_ref().ok_or(SaveError::NoRoot)?;
        if !valid_folder(folder) {
            return Err(SaveError::InvalidFolder);
        }
        Ok(root.join(folder))
    }

    pub fn list(&self) -> Vec<WorldEntryV774> {
        let Some(root) = &self.root else {
            return Vec::new();
        };
        let Ok(read) = fs::read_dir(root) else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        for item in read.flatten() {
            let Ok(kind) = item.file_type() else {
                continue;
            };
            let Some(folder) = item.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if !kind.is_dir() || !valid_folder(&folder) {
                continue;
            }
            let meta = read_meta(&item.path()).map_err(|error| error.to_string());
            entries.push(WorldEntryV774 { folder, meta });
            if entries.len() >= MAX_WORLDS {
                break;
            }
        }
        entries.sort_by(|a, b| match (&a.meta, &b.meta) {
            (Ok(x), Ok(y)) => y
                .last_played
                .cmp(&x.last_played)
                .then_with(|| a.folder.cmp(&b.folder)),
            (Ok(_), Err(_)) => std::cmp::Ordering::Less,
            (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
            (Err(_), Err(_)) => a.folder.cmp(&b.folder),
        });
        entries
    }

    pub fn create(
        &self,
        name: &str,
        seed: i64,
        game_mode: GameMode,
        world_type: WorldTypeV774,
        now: i64,
    ) -> Result<(String, WorldMetaV774), SaveError> {
        let root = self.root.as_ref().ok_or(SaveError::NoRoot)?;
        let mut meta = WorldMetaV774::new(name, seed, game_mode, world_type, now)?;
        if std::env::var_os(VANILLA_SWITCH).is_some_and(|value| value == "1") {
            meta.use_vanilla_generator();
        }
        fs::create_dir_all(root).map_err(SaveError::io("worlds folder"))?;
        let base = folder_name(&meta.name);
        for attempt in 0..FOLDER_ATTEMPTS {
            let folder = if attempt == 0 {
                base.clone()
            } else {
                format!("{base}-{attempt}")
            };
            match fs::create_dir(root.join(&folder)) {
                Ok(()) => {
                    if let Err(error) = write_meta(&root.join(&folder), &meta) {
                        let _ = fs::remove_dir_all(root.join(&folder));
                        return Err(error);
                    }
                    return Ok((folder, meta));
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(SaveError::io("world folder")(error)),
            }
        }
        Err(SaveError::InvalidFolder)
    }

    /// 0 peaceful to 3 hard.
    pub fn set_difficulty(&self, folder: &str, difficulty: u8) -> Result<(), SaveError> {
        let dir = self.dir(folder)?;
        let mut meta = read_meta(&dir)?;
        meta.difficulty = difficulty.min(3);
        write_meta(&dir, &meta)
    }

    pub fn set_commands(&self, folder: &str, commands: bool) -> Result<(), SaveError> {
        let dir = self.dir(folder)?;
        let mut meta = read_meta(&dir)?;
        meta.commands = Some(commands);
        write_meta(&dir, &meta)
    }

    /// Hardcore: always hard, and one life.
    pub fn set_hardcore(&self, folder: &str) -> Result<(), SaveError> {
        let dir = self.dir(folder)?;
        let mut meta = read_meta(&dir)?;
        meta.format = meta.format.max(HARDCORE_FORMAT);
        meta.hardcore = true;
        meta.difficulty = 3;
        write_meta(&dir, &meta)
    }

    /// Changes the name the list shows; the folder keeps its own.
    pub fn rename(&self, folder: &str, name: &str) -> Result<(), SaveError> {
        let dir = self.dir(folder)?;
        let _lock = SaveLock::acquire(&dir)?;
        let mut meta = read_meta(&dir)?;
        meta.name = clean_name(name)?;
        write_meta(&dir, &meta)
    }

    pub fn delete(&self, folder: &str) -> Result<(), SaveError> {
        let dir = self.dir(folder)?;
        fs::remove_dir_all(dir).map_err(SaveError::io("world folder"))
    }

    pub fn open(
        &self,
        folder: &str,
        registry: &BlockRegistry,
    ) -> Result<(WorldMetaV774, ChunkStoreV774), SaveError> {
        let dir = self.dir(folder)?;
        let meta = read_meta(&dir)?;
        let chunks = read_chunks(&dir, registry)?;
        Ok((meta, chunks))
    }

    pub fn open_locked(
        &self,
        folder: &str,
        blocks: Arc<BlockRegistry>,
        items: Arc<ItemRegistry>,
    ) -> Result<SaveTarget, SaveError> {
        let dir = self.dir(folder)?;
        // Before anything is read: another game may still be writing.
        let lock = SaveLock::acquire(&dir)?;
        let meta = read_meta(&dir)?;
        let chunks = read_chunks(&dir, &blocks)?;
        let item_entities = keep_damaged_aside(&dir.join(ENTITY_FILE), read_item_entities(&dir))?;
        let mobs = keep_damaged_aside(&dir.join(MOB_FILE), read_mobs(&dir))?;
        let containers = keep_damaged_aside(&dir.join(CONTAINER_FILE), read_containers(&dir))?;
        Ok(SaveTarget {
            dir,
            meta,
            chunks,
            item_entities,
            mobs,
            containers,
            blocks,
            items,
            vanilla: None,
            chunks_unsaved: false,
            _lock: lock,
        })
    }
}

pub fn read_meta(dir: &Path) -> Result<WorldMetaV774, SaveError> {
    const WHAT: &str = "world file";
    let path = dir.join(META_FILE);
    let file = fs::File::open(&path).map_err(SaveError::io(WHAT))?;
    let mut text = String::new();
    file.take(MAX_META_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|error| match error.kind() {
            io::ErrorKind::InvalidData => SaveError::damaged(WHAT, "it is not text"),
            _ => SaveError::Io {
                what: WHAT,
                source: error,
            },
        })?;
    if text.len() as u64 > MAX_META_BYTES {
        return Err(SaveError::damaged(WHAT, "it is too large"));
    }
    #[derive(Deserialize)]
    struct Header {
        format: u32,
    }
    let header: Header =
        serde_json::from_str(&text).map_err(|_| SaveError::damaged(WHAT, "it cannot be read"))?;
    if header.format > VANILLA_FORMAT {
        return Err(SaveError::Newer {
            what: WHAT,
            found: header.format,
        });
    }
    if !matches!(
        header.format,
        FORMAT_VERSION | HARDCORE_FORMAT | VANILLA_FORMAT
    ) {
        return Err(SaveError::Unknown {
            what: WHAT,
            found: header.format,
        });
    }
    let meta: WorldMetaV774 =
        serde_json::from_str(&text).map_err(|_| SaveError::damaged(WHAT, "it cannot be read"))?;
    meta.validate()?;
    Ok(meta)
}

pub fn write_meta(dir: &Path, meta: &WorldMetaV774) -> Result<(), SaveError> {
    let text = serde_json::to_vec_pretty(meta)
        .map_err(|_| SaveError::damaged("world file", "it cannot be written"))?;
    write_atomic(&dir.join(META_FILE), &text, "world file")
}

fn player_path(dir: &Path, uuid: u128) -> PathBuf {
    dir.join(PLAYER_DIR).join(format!("{uuid:032x}.json"))
}

pub fn read_player(dir: &Path, uuid: u128) -> Result<Option<PlayerDataV774>, SaveError> {
    const WHAT: &str = "player file";
    let file = match fs::File::open(player_path(dir, uuid)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(SaveError::io(WHAT)(error)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_PLAYER_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(SaveError::io(WHAT))?;
    if bytes.len() as u64 > MAX_PLAYER_BYTES {
        return Err(SaveError::damaged(WHAT, "it is too large"));
    }
    #[derive(Deserialize)]
    struct Header {
        format: u32,
    }
    let header: Header = serde_json::from_slice(&bytes)
        .map_err(|_| SaveError::damaged(WHAT, "it cannot be read"))?;
    if header.format > PLAYER_FORMAT {
        return Err(SaveError::Newer {
            what: WHAT,
            found: header.format,
        });
    }
    if header.format != PLAYER_FORMAT {
        return Err(SaveError::Unknown {
            what: WHAT,
            found: header.format,
        });
    }
    let mut data: PlayerDataV774 = serde_json::from_slice(&bytes)
        .map_err(|_| SaveError::damaged(WHAT, "it cannot be read"))?;
    data.validate()?;
    data.inventory.retain(|slot| {
        (0..MAX_INVENTORY_SLOTS as i64).contains(&slot.slot)
            && slot.stack.is_valid()
            && slot.stack.patch.version == PLAYER_FORMAT
    });
    Ok(Some(data))
}

pub fn write_player(dir: &Path, uuid: u128, data: &PlayerDataV774) -> Result<(), SaveError> {
    let players = dir.join(PLAYER_DIR);
    fs::create_dir_all(&players).map_err(SaveError::io("player folder"))?;
    let bytes = serde_json::to_vec(data)
        .map_err(|_| SaveError::damaged("player file", "it cannot be written"))?;
    write_atomic(&player_path(dir, uuid), &bytes, "player file")
}

pub fn read_item_entities(dir: &Path) -> Result<Vec<SavedItemEntityV774>, SaveError> {
    const WHAT: &str = "entity file";
    let file = match fs::File::open(dir.join(ENTITY_FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(SaveError::io(WHAT)(error)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_ENTITY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(SaveError::io(WHAT))?;
    if bytes.len() as u64 > MAX_ENTITY_BYTES {
        return Err(SaveError::damaged(WHAT, "it is too large"));
    }
    #[derive(Deserialize)]
    struct Header {
        format: u32,
    }
    let header: Header = serde_json::from_slice(&bytes)
        .map_err(|_| SaveError::damaged(WHAT, "it cannot be read"))?;
    if header.format > ENTITY_FORMAT {
        return Err(SaveError::Newer {
            what: WHAT,
            found: header.format,
        });
    }
    if header.format != ENTITY_FORMAT {
        return Err(SaveError::Unknown {
            what: WHAT,
            found: header.format,
        });
    }
    let file: EntityFileV774 = serde_json::from_slice(&bytes)
        .map_err(|_| SaveError::damaged(WHAT, "it cannot be read"))?;
    if file.items.len() > MAX_SAVED_ITEM_ENTITIES {
        return Err(SaveError::damaged(WHAT, "too many items"));
    }
    let mut items = file.items;
    items.retain(SavedItemEntityV774::is_valid);
    Ok(items)
}

pub fn write_item_entities(dir: &Path, items: &[SavedItemEntityV774]) -> Result<(), SaveError> {
    let path = dir.join(ENTITY_FILE);
    if items.is_empty() {
        return match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(SaveError::io("entity file")(error))
            }
            _ => Ok(()),
        };
    }
    let bytes = serde_json::to_vec(&EntityFileV774 {
        format: ENTITY_FORMAT,
        items: items.to_vec(),
    })
    .map_err(|_| SaveError::damaged("entity file", "it cannot be written"))?;
    write_atomic(&path, &bytes, "entity file")
}

/// Another format can look different altogether, so its number is read before the rest.
fn check_format(bytes: &[u8], known: u32, what: &'static str) -> Result<(), SaveError> {
    #[derive(Deserialize)]
    struct Header {
        format: u32,
    }
    let Header { format: found } =
        serde_json::from_slice(bytes).map_err(|_| SaveError::damaged(what, "it cannot be read"))?;
    match found {
        _ if found > known => Err(SaveError::Newer { what, found }),
        _ if found != known => Err(SaveError::Unknown { what, found }),
        _ => Ok(()),
    }
}

pub fn read_mobs(dir: &Path) -> Result<SavedMobsV774, SaveError> {
    const WHAT: &str = "mob file";
    let file = match fs::File::open(dir.join(MOB_FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(SavedMobsV774::default());
        }
        Err(error) => return Err(SaveError::io(WHAT)(error)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_MOB_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(SaveError::io(WHAT))?;
    if bytes.len() as u64 > MAX_MOB_BYTES {
        return Err(SaveError::damaged(WHAT, "it is too large"));
    }
    check_format(&bytes, MOB_FORMAT, WHAT)?;
    mobs::parse_file(&bytes).ok_or(SaveError::damaged(WHAT, "it cannot be read"))
}

pub fn write_mobs(dir: &Path, mobs: &SavedMobsV774) -> Result<(), SaveError> {
    let path = dir.join(MOB_FILE);
    if mobs.is_empty() {
        return match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(SaveError::io("mob file")(error))
            }
            _ => Ok(()),
        };
    }
    let text = mobs::file_text(MOB_FORMAT, mobs)
        .map_err(|_| SaveError::damaged("mob file", "it cannot be written"))?;
    // It would be taken for damaged at the next start, and all mobs would be gone.
    if text.len() as u64 > MAX_MOB_BYTES {
        return Err(SaveError::damaged("mob file", "it would be too large"));
    }
    write_atomic(&path, text.as_bytes(), "mob file")
}

pub fn read_containers(dir: &Path) -> Result<Vec<SavedContainerV774>, SaveError> {
    const WHAT: &str = "container file";
    let file = match fs::File::open(dir.join(CONTAINER_FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(SaveError::io(WHAT)(error)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_CONTAINER_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(SaveError::io(WHAT))?;
    if bytes.len() as u64 > MAX_CONTAINER_BYTES {
        return Err(SaveError::damaged(WHAT, "it is too large"));
    }
    check_format(&bytes, CONTAINER_FORMAT, WHAT)?;
    let file: ContainerFileV774 = serde_json::from_slice(&bytes)
        .map_err(|_| SaveError::damaged(WHAT, "it cannot be read"))?;
    if file.containers.len() > MAX_SAVED_CONTAINERS {
        return Err(SaveError::damaged(WHAT, "too many containers"));
    }
    let mut containers = file.containers;
    containers.retain(SavedContainerV774::is_valid);
    Ok(containers)
}

pub fn write_containers(dir: &Path, containers: &[SavedContainerV774]) -> Result<(), SaveError> {
    let path = dir.join(CONTAINER_FILE);
    if containers.is_empty() {
        return match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(SaveError::io("container file")(error))
            }
            _ => Ok(()),
        };
    }
    let bytes = serde_json::to_vec(&ContainerFileV774 {
        format: CONTAINER_FORMAT,
        containers: containers.to_vec(),
    })
    .map_err(|_| SaveError::damaged("container file", "it cannot be written"))?;
    // It would be taken for damaged at the next start, and all chests would be empty.
    if containers.len() > MAX_SAVED_CONTAINERS || bytes.len() as u64 > MAX_CONTAINER_BYTES {
        return Err(SaveError::damaged(
            "container file",
            "it would be too large",
        ));
    }
    write_atomic(&path, &bytes, "container file")
}

pub fn read_chunks(dir: &Path, registry: &BlockRegistry) -> Result<ChunkStoreV774, SaveError> {
    let path = dir.join(CHUNK_FILE);
    match fs::read(&path) {
        Ok(bytes) => ChunkStoreV774::decode(&bytes, registry),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(ChunkStoreV774::default()),
        Err(error) => Err(SaveError::io("chunk file")(error)),
    }
}

pub fn write_chunks(
    dir: &Path,
    store: &ChunkStoreV774,
    registry: &BlockRegistry,
) -> Result<(), SaveError> {
    let path = dir.join(CHUNK_FILE);
    if store.is_empty() {
        return match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(SaveError::io("chunk file")(error))
            }
            _ => Ok(()),
        };
    }
    write_atomic(&path, &store.encode(registry)?, "chunk file")
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCKS_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:grass_block": {"states": [{"id": 2, "default": true}]},
        "minecraft:dirt": {"states": [{"id": 3, "default": true}]},
        "minecraft:bedrock": {"states": [{"id": 4, "default": true}]},
        "minecraft:ladder": {"states": [
            {"id": 5, "default": true, "properties": {"facing": "north", "waterlogged": "false"}},
            {"id": 6, "properties": {"facing": "east", "waterlogged": "false"}}
        ]},
        "minecraft:water": {"states": [{"id": 7, "default": true, "properties": {"level": "0"}}]}
    }"#;

    fn registry() -> BlockRegistry {
        BlockRegistry::from_blocks_report(BLOCKS_REPORT).expect("registry")
    }

    fn section(fill: BlockState) -> Section {
        Section::from_states(&[fill; SECTION_BLOCKS])
    }

    fn edited_section() -> Section {
        let mut states = [0u32; SECTION_BLOCKS];
        states[0] = 1;
        states[7] = 6;
        states[4095] = 5;
        Section::from_states(&states)
    }

    fn store() -> ChunkStoreV774 {
        let mut store = ChunkStoreV774::default();
        store.insert(
            0,
            0,
            SavedChunkV774 {
                sections: vec![(0, section(4)), (3, edited_section())],
            },
        );
        store.insert(
            -3,
            9,
            SavedChunkV774 {
                sections: vec![(23, section(1))],
            },
        );
        store
    }

    fn saves() -> (tempfile::TempDir, SavesV774) {
        let dir = tempfile::tempdir().expect("temp dir");
        let saves = SavesV774::new(Some(dir.path().join("saves-1.21.11")));
        (dir, saves)
    }

    #[test]
    fn chunks_round_trip() {
        let registry = registry();
        let store = store();
        let bytes = store.encode(&registry).expect("encode");
        assert_eq!(
            ChunkStoreV774::decode(&bytes, &registry).expect("decode"),
            store
        );
        assert_eq!(store.encode(&registry).expect("encode"), bytes);
    }

    #[test]
    fn chunks_at_far_and_negative_coordinates_round_trip() {
        let registry = registry();
        let spots = [
            (1000, 1000),
            (-1000, 50),
            (-1_000_000, -1_000_000),
            (i32::MAX / 16, i32::MIN / 16),
            (i32::MIN, i32::MAX),
        ];
        let mut store = ChunkStoreV774::default();
        for (cx, cz) in spots {
            store.insert(
                cx,
                cz,
                SavedChunkV774 {
                    sections: vec![(1, edited_section())],
                },
            );
        }
        let loaded = ChunkStoreV774::decode(&store.encode(&registry).expect("encode"), &registry)
            .expect("decode");
        assert_eq!(loaded, store);
        assert!(loaded.get(1000, -1000).is_none());
    }

    #[test]
    fn truncated_and_flipped_chunk_files_are_errors() {
        let registry = registry();
        let bytes = store().encode(&registry).expect("encode");
        for cut in [0, 3, 9, 12, bytes.len() / 2, bytes.len() - 1] {
            assert!(
                ChunkStoreV774::decode(&bytes[..cut], &registry).is_err(),
                "cut {cut}"
            );
        }
        let mut bad_magic = bytes.clone();
        bad_magic[0] ^= 0xff;
        assert!(ChunkStoreV774::decode(&bad_magic, &registry).is_err());
        let mut lying = bytes.clone();
        lying[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(ChunkStoreV774::decode(&lying, &registry).is_err());
        for position in (6..bytes.len()).step_by(7) {
            let mut flipped = bytes.clone();
            flipped[position] ^= 0x5a;
            let _ = ChunkStoreV774::decode(&flipped, &registry);
        }
    }

    /// A world grows with everything that is built in it, and must open however large it is.
    #[test]
    fn a_file_may_have_as_many_chunks_as_it_has_data_for() {
        let registry = registry();
        let mut store = ChunkStoreV774::default();
        let sections = vec![(0, section(0))];
        store.insert(0, 0, SavedChunkV774 { sections });
        let bytes = store.encode(&registry).expect("encode");
        let unpacked = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]) as usize;
        for count in [70_000, 91_860, 500_000] {
            assert!(most_chunks(4 + count * (unpacked - 4)) >= count);
        }
        let empty = 70_001u32.to_le_bytes();
        assert!(matches!(
            ChunkStoreV774::parse(&empty, &registry),
            Err(SaveError::Damaged { reason, .. }) if reason == "too many chunks"
        ));
    }

    #[test]
    fn newer_chunk_format_is_named() {
        let registry = registry();
        let mut bytes = store().encode(&registry).expect("encode");
        bytes[4..6].copy_from_slice(&9u16.to_le_bytes());
        assert!(matches!(
            ChunkStoreV774::decode(&bytes, &registry),
            Err(SaveError::Newer { found: 9, .. })
        ));
    }

    #[test]
    fn unknown_state_names_are_rejected() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&1u32.to_le_bytes());
        raw.extend_from_slice(&0i32.to_le_bytes());
        raw.extend_from_slice(&0i32.to_le_bytes());
        raw.push(1);
        raw.push(0);
        raw.extend_from_slice(&1u16.to_le_bytes());
        let name = b"minecraft:missing_block";
        raw.extend_from_slice(&(name.len() as u16).to_le_bytes());
        raw.extend_from_slice(name);
        raw.extend_from_slice(&[0u8; SECTION_BLOCKS * 2]);
        assert!(matches!(
            ChunkStoreV774::parse(&raw, &registry()),
            Err(SaveError::Damaged { reason, .. }) if reason == "a block state is unknown"
        ));
    }

    #[test]
    fn bad_palettes_are_rejected() {
        let registry = registry();
        fn raw_with_palette(palette_len: u16, index: u16) -> Vec<u8> {
            let mut raw = Vec::new();
            raw.extend_from_slice(&1u32.to_le_bytes());
            raw.extend_from_slice(&0i32.to_le_bytes());
            raw.extend_from_slice(&0i32.to_le_bytes());
            raw.push(1);
            raw.push(0);
            raw.extend_from_slice(&palette_len.to_le_bytes());
            for _ in 0..palette_len {
                let name = b"minecraft:stone";
                raw.extend_from_slice(&(name.len() as u16).to_le_bytes());
                raw.extend_from_slice(name);
            }
            for i in 0..SECTION_BLOCKS {
                raw.extend_from_slice(&(if i == 0 { index } else { 0 }).to_le_bytes());
            }
            raw
        }
        assert!(ChunkStoreV774::parse(&raw_with_palette(0, 0), &registry).is_err());
        assert!(ChunkStoreV774::parse(&raw_with_palette(1, 1), &registry).is_err());
        assert!(ChunkStoreV774::parse(&raw_with_palette(1, 0), &registry).is_ok());
    }

    #[test]
    fn duplicate_and_unordered_sections_are_rejected() {
        let registry = registry();
        fn raw_with_sections(ys: [u8; 2]) -> Vec<u8> {
            let mut raw = Vec::new();
            raw.extend_from_slice(&1u32.to_le_bytes());
            raw.extend_from_slice(&0i32.to_le_bytes());
            raw.extend_from_slice(&0i32.to_le_bytes());
            raw.push(2);
            for y in ys {
                raw.push(y);
                raw.extend_from_slice(&1u16.to_le_bytes());
                let name = b"minecraft:stone";
                raw.extend_from_slice(&(name.len() as u16).to_le_bytes());
                raw.extend_from_slice(name);
                raw.extend_from_slice(&[0u8; SECTION_BLOCKS * 2]);
            }
            raw
        }
        assert!(ChunkStoreV774::parse(&raw_with_sections([3, 3]), &registry).is_err());
        assert!(ChunkStoreV774::parse(&raw_with_sections([4, 3]), &registry).is_err());
        assert!(ChunkStoreV774::parse(&raw_with_sections([3, 4]), &registry).is_ok());
    }

    #[test]
    fn a_cleared_chunk_compresses_within_the_ratio_limit() {
        let registry = registry();
        let mut store = ChunkStoreV774::default();
        store.insert(
            0,
            0,
            SavedChunkV774 {
                sections: (0..24).map(|y| (y, section(0))).collect(),
            },
        );
        let bytes = store.encode(&registry).expect("encode");
        assert_eq!(
            ChunkStoreV774::decode(&bytes, &registry).expect("decode"),
            store
        );
    }

    #[test]
    fn create_list_open_delete() {
        let (_guard, saves) = saves();
        let (folder, meta) = saves
            .create(
                "My World",
                42,
                GameMode::Survival,
                WorldTypeV774::Flat,
                1000,
            )
            .expect("create");
        assert_eq!(folder, "My World");
        assert_eq!(meta.seed, 42);
        assert_eq!(meta.game_mode, GameMode::Survival);
        assert_eq!(meta.time_of_day, 0, "dawn, see `tests/v774_time.rs`");
        assert_eq!(meta.generator, 2);
        let (second, _) = saves
            .create("My World", 1, GameMode::Creative, WorldTypeV774::Flat, 2000)
            .expect("second");
        assert_eq!(second, "My World-1");
        let listed = saves.list();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].folder, "My World-1");
        let (opened, chunks) = saves.open(&folder, &registry()).expect("open");
        assert_eq!(opened.name, "My World");
        assert_eq!(opened.game_mode, GameMode::Survival);
        assert!(chunks.is_empty());
        saves.delete(&folder).expect("delete");
        assert!(saves.open(&folder, &registry()).is_err());
    }

    #[test]
    fn only_a_generated_world_takes_the_vanilla_generator() {
        let root = tempfile::tempdir().expect("folder");
        let saves = SavesV774::new(Some(root.path().to_path_buf()));
        let new =
            |kind| WorldMetaV774::new("Vanilla", 7, GameMode::Survival, kind, 500).expect("meta");
        let mut flat = new(WorldTypeV774::Flat);
        flat.use_vanilla_generator();
        assert_eq!(flat.generator, NEW_GENERATOR);
        assert_eq!(flat.format, FORMAT_VERSION);
        let (folder, _) = saves
            .create(
                "Vanilla",
                7,
                GameMode::Survival,
                WorldTypeV774::Generated,
                500,
            )
            .expect("world");
        let dir = root.path().join(&folder);
        let mut meta = read_meta(&dir).expect("read");
        meta.use_vanilla_generator();
        write_meta(&dir, &meta).expect("write");
        saves.set_hardcore(&folder).expect("hardcore");
        let meta = read_meta(&dir).expect("read");
        assert_eq!(meta.generator, VANILLA_GENERATOR);
        assert_eq!(meta.format, VANILLA_FORMAT);
    }

    #[test]
    fn the_world_type_round_trips_and_defaults_to_flat() {
        let (_guard, saves) = saves();
        let (folder, meta) = saves
            .create(
                "Terrain",
                99,
                GameMode::Creative,
                WorldTypeV774::Generated,
                500,
            )
            .expect("create");
        assert_eq!(meta.world_type, WorldTypeV774::Generated);
        let dir = saves.dir(&folder).expect("dir");
        assert_eq!(
            read_meta(&dir).expect("read").world_type,
            WorldTypeV774::Generated
        );
        let text =
            String::from_utf8(std::fs::read(dir.join("world.json")).expect("file")).expect("text");
        assert!(text.contains("\"world_type\": \"generated\""), "{text}");
        let stripped = text.replace("  \"world_type\": \"generated\",\n", "");
        assert_ne!(stripped, text);
        std::fs::write(dir.join("world.json"), stripped).expect("write");
        assert_eq!(
            read_meta(&dir).expect("read").world_type,
            WorldTypeV774::Flat,
            "saves written before world types existed stay flat"
        );
    }

    /// A Mako without hardcore worlds reads format 1 only. It would let the dead player go on and
    /// write the world back without the mark.
    #[test]
    fn a_hardcore_world_is_too_new_for_an_older_version() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Hard", 7, GameMode::Survival, WorldTypeV774::Flat, 500)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        let format = || {
            let text = std::fs::read(dir.join("world.json")).expect("file");
            let file: serde_json::Value = serde_json::from_slice(&text).expect("json");
            file["format"].as_u64()
        };
        assert_eq!(format(), Some(1), "other worlds stay readable");
        saves.set_hardcore(&folder).expect("hardcore");
        assert_eq!(format(), Some(2));
        saves.rename(&folder, "Harder").expect("rename");
        assert_eq!(format(), Some(2));
        let meta = read_meta(&dir).expect("this version reads it");
        assert!(meta.hardcore);
    }

    #[test]
    fn meta_round_trip_and_version_guards() {
        let (_guard, saves) = saves();
        let (folder, meta) = saves
            .create("Meta", 7, GameMode::Creative, WorldTypeV774::Flat, 500)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        assert_eq!(read_meta(&dir).expect("read"), meta);
        let raw = std::fs::read(dir.join("world.json")).expect("file");
        let text = String::from_utf8(raw.clone())
            .expect("text")
            .replace("\"format\": 1", "\"format\": 9");
        std::fs::write(dir.join("world.json"), text).expect("write");
        assert!(matches!(
            read_meta(&dir),
            Err(SaveError::Newer { found: 9, .. })
        ));
        std::fs::write(dir.join("world.json"), raw).expect("restore");
        assert_eq!(read_meta(&dir).expect("read"), meta);
    }

    #[test]
    fn the_save_lock_excludes_a_second_open() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Locked", 1, GameMode::Survival, WorldTypeV774::Flat, 100)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        let lock = SaveLock::acquire(&dir).expect("first lock");
        assert!(matches!(SaveLock::acquire(&dir), Err(SaveError::Locked)));
        assert!(matches!(
            saves.open_locked(
                &folder,
                Arc::new(registry()),
                Arc::new(ItemRegistry::empty())
            ),
            Err(SaveError::Locked)
        ));
        // What the other game is still writing is not read before the lock is free.
        fs::write(dir.join(CHUNK_FILE), b"half").expect("write");
        assert!(matches!(
            saves.open_locked(
                &folder,
                Arc::new(registry()),
                Arc::new(ItemRegistry::empty())
            ),
            Err(SaveError::Locked)
        ));
        fs::remove_file(dir.join(CHUNK_FILE)).expect("remove");
        drop(lock);
        let target = saves
            .open_locked(
                &folder,
                Arc::new(registry()),
                Arc::new(ItemRegistry::empty()),
            )
            .expect("reacquire");
        assert_eq!(target.meta.name, "Locked");
        drop(target);
        assert!(
            SaveLock::acquire(&dir).is_ok(),
            "closing the world releases the lock"
        );
    }

    #[test]
    fn a_lock_file_left_by_a_crash_does_not_lock_the_world() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Crashed", 1, GameMode::Survival, WorldTypeV774::Flat, 100)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        fs::write(dir.join(crate::save::LOCK_FILE), "1796890499091").expect("stale lock");
        assert!(SaveLock::acquire(&dir).is_ok());
    }

    #[test]
    fn player_round_trip() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Player", 1, GameMode::Survival, WorldTypeV774::Flat, 100)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        let mut data = PlayerDataV774::new();
        data.dead = true;
        data.vitals = Some(SavedVitalsV774 {
            health: 3.5,
            food: 12,
            saturation: 1.5,
            exhaustion: 2.0,
            food_timer: 30,
            fall_distance: 4.5,
            air: 120,
            fire: 40,
        });
        data.position = Some(PlayerState {
            x: 12.5,
            y: -60.0,
            z: -3.25,
            yaw: 90.0,
            pitch: -15.0,
        });
        data.selected = 4;
        data.inventory = vec![SavedSlotV774 {
            slot: 2,
            stack: SavedItemV774 {
                item: "minecraft:stone".into(),
                count: 64,
                patch: ItemPatch::default(),
            },
        }];
        write_player(&dir, 42, &data).expect("write");
        assert_eq!(read_player(&dir, 42).expect("read"), Some(data));
        assert_eq!(read_player(&dir, 43).expect("missing"), None);
    }

    #[test]
    fn a_damaged_player_file_is_kept_aside_not_overwritten() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Aside", 1, GameMode::Survival, WorldTypeV774::Flat, 100)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        let players = dir.join("players");
        std::fs::create_dir_all(&players).expect("dir");
        let file = players.join(format!("{:032x}.json", 9));
        std::fs::write(&file, b"not json").expect("write");
        let target = saves
            .open_locked(
                &folder,
                Arc::new(registry()),
                Arc::new(ItemRegistry::empty()),
            )
            .expect("open");
        assert!(target.load_player(9).unwrap().is_none());
        let named = 0xe6fe_4328_f877_35aa_9a44_1529_4b77_b1e6;
        target.hand_over_nameless_player(named);
        assert!(target.load_player(named).unwrap().is_none());
        let mut old = PlayerDataV774::new();
        old.selected = 3;
        write_player(target.dir(), 0, &old).expect("write");
        assert!(target.load_player(named).unwrap().is_none(), "a guest");
        target.hand_over_nameless_player(named);
        assert_eq!(target.load_player(named).unwrap(), Some(old));
        let newer = PlayerDataV774::new();
        write_player(target.dir(), named, &newer).expect("write");
        target.hand_over_nameless_player(named);
        assert_eq!(target.load_player(named).unwrap(), Some(newer));
        assert!(!file.exists());
        assert_eq!(
            std::fs::read(file.with_extension("json.damaged")).expect("kept"),
            b"not json"
        );
    }

    /// Another program can hold a file for a moment, and a newer version can have written it.
    #[test]
    fn files_that_cannot_be_read_now_stay_where_they_are() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Busy", 1, GameMode::Survival, WorldTypeV774::Flat, 100)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        let open = || {
            let items = Arc::new(ItemRegistry::empty());
            saves.open_locked(&folder, Arc::new(registry()), items)
        };
        let newer: &[u8] = br#"{"format": 2, "packed": "eJwDAAAAAAE"}"#;
        for name in [CONTAINER_FILE, MOB_FILE, ENTITY_FILE] {
            let file = dir.join(name);
            fs::write(&file, newer).expect("write");
            let refused = open();
            assert!(
                matches!(refused, Err(SaveError::Newer { found: 2, .. })),
                "{name}"
            );
            assert_eq!(fs::read(&file).expect("kept"), newer);
            fs::remove_file(&file).expect("remove");
            // A folder opens or reads like a file that somebody else holds.
            fs::create_dir(&file).expect("folder");
            assert!(matches!(open(), Err(SaveError::Io { .. })), "{name}");
            assert!(file.is_dir());
            fs::remove_dir(&file).expect("remove");
        }
        let player = player_path(&dir, 9);
        fs::create_dir_all(&player).expect("folder");
        let target = open().expect("open");
        assert!(matches!(target.load_player(9), Err(SaveError::Io { .. })));
        assert!(player.is_dir());
    }

    #[test]
    fn damaged_player_files_error_but_bad_slots_are_dropped() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("PlayerBad", 1, GameMode::Survival, WorldTypeV774::Flat, 100)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        let players = dir.join("players");
        std::fs::create_dir_all(&players).expect("dir");
        std::fs::write(players.join(format!("{:032x}.json", 7)), b"not json").expect("write");
        assert!(matches!(
            read_player(&dir, 7),
            Err(SaveError::Damaged { .. })
        ));
        let mut data = PlayerDataV774::new();
        data.inventory = vec![
            SavedSlotV774 {
                slot: 1,
                stack: SavedItemV774 {
                    item: "minecraft:stone".into(),
                    count: 10,
                    patch: ItemPatch::default(),
                },
            },
            SavedSlotV774 {
                slot: 2,
                stack: SavedItemV774 {
                    item: "Not A Valid Name".into(),
                    count: 10,
                    patch: ItemPatch::default(),
                },
            },
            SavedSlotV774 {
                slot: 3,
                stack: SavedItemV774 {
                    item: "minecraft:stone".into(),
                    count: 0,
                    patch: ItemPatch::default(),
                },
            },
            SavedSlotV774 {
                slot: 4,
                stack: SavedItemV774 {
                    item: "minecraft:stone".into(),
                    count: 10,
                    patch: ItemPatch {
                        version: 99,
                        data: None,
                    },
                },
            },
        ];
        write_player(&dir, 8, &data).expect("write");
        let loaded = read_player(&dir, 8).expect("read").expect("some");
        assert_eq!(loaded.inventory.len(), 1);
        assert_eq!(loaded.inventory[0].slot, 1);
        let mut bad_vitals = PlayerDataV774::new();
        bad_vitals.vitals = Some(SavedVitalsV774 {
            health: 25.0,
            food: 20,
            saturation: 5.0,
            exhaustion: 0.0,
            food_timer: 0,
            fall_distance: 0.0,
            air: 300,
            fire: 0,
        });
        write_player(&dir, 9, &bad_vitals).expect("write");
        assert!(matches!(
            read_player(&dir, 9),
            Err(SaveError::Damaged { .. })
        ));
    }

    #[test]
    fn write_and_read_chunks_through_the_folder() {
        let (_guard, saves) = saves();
        let registry = registry();
        let (folder, _) = saves
            .create("Chunks", 1, GameMode::Survival, WorldTypeV774::Flat, 100)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        assert!(read_chunks(&dir, &registry).expect("empty").is_empty());
        write_chunks(&dir, &store(), &registry).expect("write");
        assert_eq!(read_chunks(&dir, &registry).expect("read"), store());
        write_chunks(&dir, &ChunkStoreV774::default(), &registry).expect("clear");
        assert!(read_chunks(&dir, &registry).expect("gone").is_empty());
        assert!(!dir.join("chunks.bin").exists());
    }

    fn dropped(item: &str, count: i64) -> SavedItemEntityV774 {
        SavedItemEntityV774 {
            position: [1.5, -60.0, -2.25],
            velocity: [0.0, -0.04, 0.1],
            age: 120,
            pickup_delay: 10,
            stack: SavedItemV774 {
                item: item.into(),
                count,
                patch: ItemPatch::default(),
            },
        }
    }

    #[test]
    fn mobs_round_trip_and_bad_entries_are_dropped() {
        let (_temp, saves) = saves();
        let dir = saves.dir("w").unwrap();
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_mobs(&dir).unwrap(), SavedMobsV774::default());
        let good = SavedMobV774 {
            kind: "minecraft:cow".into(),
            position: [1.0, 64.0, 2.0],
            yaw: 10.0,
            health: 7.5,
            age: 100,
            persistent: true,
            colour: 0,
            sheared: false,
            growth: 0,
            breed_wait: 0,
            rides: false,
            ridden: false,
            gear: None,
        };
        let data = SavedMobsV774 {
            mobs: vec![good.clone()],
            populated: vec![[0, 0], [1, -1]],
            ..SavedMobsV774::default()
        };
        write_mobs(&dir, &data).unwrap();
        assert_eq!(read_mobs(&dir).unwrap(), data);
        let mut bad = good.clone();
        bad.health = 5000.0;
        write_mobs(
            &dir,
            &SavedMobsV774 {
                mobs: vec![bad, good.clone()],
                ..SavedMobsV774::default()
            },
        )
        .unwrap();
        assert_eq!(read_mobs(&dir).unwrap().mobs, vec![good]);
        write_mobs(&dir, &SavedMobsV774::default()).unwrap();
        assert!(!dir.join(MOB_FILE).exists());
    }

    #[test]
    fn a_mob_file_that_could_not_be_read_again_is_not_written() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(MOB_FILE);
        let with_name = |length: usize| {
            let name = "x".repeat(length);
            format!(r#"{{"format":1,"mobs":[{{"kind":"wolf","name":"{name}"}}],"populated":[]}}"#)
        };
        fs::write(&path, with_name(5)).unwrap();
        let before = read_mobs(temp.path()).unwrap();
        write_mobs(temp.path(), &before).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), with_name(5));
        let large = mobs::parse_file(with_name(MAX_MOB_BYTES as usize).as_bytes()).unwrap();
        write_mobs(temp.path(), &large).unwrap_err();
        assert_eq!(read_mobs(temp.path()).unwrap(), before);
    }

    #[test]
    fn a_world_saved_before_difficulty_is_normal_and_the_level_round_trips() {
        let old = br#"{"format":1,"name":"w","seed":1,"created":1,"last_played":1,"game_mode":"survival"}"#;
        let meta: WorldMetaV774 = serde_json::from_slice(old).unwrap();
        assert_eq!(meta.difficulty, 2);
        let mut meta = meta;
        meta.difficulty = 3;
        let back: WorldMetaV774 =
            serde_json::from_slice(&serde_json::to_vec(&meta).unwrap()).unwrap();
        assert_eq!(back.difficulty, 3);
    }

    #[test]
    fn item_entities_round_trip_and_an_empty_list_removes_the_file() {
        let (_temp, saves) = saves();
        let dir = saves.dir("w").unwrap();
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_item_entities(&dir).unwrap(), Vec::new());
        let items = vec![dropped("minecraft:dirt", 3), dropped("minecraft:stone", 64)];
        write_item_entities(&dir, &items).unwrap();
        assert_eq!(read_item_entities(&dir).unwrap(), items);
        write_item_entities(&dir, &[]).unwrap();
        assert!(!dir.join(ENTITY_FILE).exists());
        write_item_entities(&dir, &[]).unwrap();
    }

    #[test]
    fn containers_round_trip_and_bad_ones_are_dropped() {
        let (_temp, saves) = saves();
        let dir = saves.dir("w").unwrap();
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_containers(&dir).unwrap(), Vec::new());
        let chest = SavedContainerV774 {
            position: [1, -60, 2],
            items: vec![SavedSlotV774 {
                slot: 3,
                stack: SavedItemV774 {
                    item: "minecraft:stone".into(),
                    count: 5,
                    patch: ItemPatch::default(),
                },
            }],
            furnace: Some(SavedStoveV774 {
                lit_left: 30,
                lit_total: 1600,
                cook: 7,
                cook_total: 200,
                experience_hundredths: 70,
            }),
        };
        let mut bad = chest.clone();
        bad.items[0].stack.count = 500;
        write_containers(&dir, &[chest.clone(), bad]).unwrap();
        assert_eq!(read_containers(&dir).unwrap(), vec![chest]);
        fs::write(
            dir.join(CONTAINER_FILE),
            br#"{"format": 9, "containers": []}"#,
        )
        .unwrap();
        assert!(matches!(
            read_containers(&dir),
            Err(SaveError::Newer { .. })
        ));
        fs::write(dir.join(CONTAINER_FILE), b"{ not json").unwrap();
        let kept = keep_damaged_aside(&dir.join(CONTAINER_FILE), read_containers(&dir));
        assert!(kept.unwrap().is_empty());
        assert!(dir.join("containers.json.damaged").exists());
        write_containers(&dir, &[]).unwrap();
        assert!(!dir.join(CONTAINER_FILE).exists());
    }

    #[test]
    fn damaged_and_newer_entity_files_are_errors_and_bad_items_are_dropped() {
        let (_temp, saves) = saves();
        let dir = saves.dir("w").unwrap();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(ENTITY_FILE);
        fs::write(&path, b"{ not json").unwrap();
        assert!(read_item_entities(&dir).is_err());
        fs::write(&path, br#"{"format": 9, "items": []}"#).unwrap();
        assert!(matches!(
            read_item_entities(&dir),
            Err(SaveError::Newer { .. })
        ));
        let mut far = dropped("minecraft:dirt", 1);
        far.position[0] = f64::MAX;
        let mut huge = dropped("minecraft:dirt", 1);
        huge.stack.count = 500;
        let good = dropped("minecraft:dirt", 2);
        let bytes = serde_json::to_vec(&EntityFileV774 {
            format: ENTITY_FORMAT,
            items: vec![far, huge, good.clone()],
        })
        .unwrap();
        fs::write(&path, bytes).unwrap();
        assert_eq!(read_item_entities(&dir).unwrap(), vec![good]);
    }
}
