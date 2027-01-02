use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mako_world::{BlockState, Section};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::flat::FlatTerrain;
use crate::overworld::{GENERATOR_VERSION, Terrain};

pub const FORMAT_VERSION: u32 = 1;
pub const MAX_NAME_CHARS: usize = 32;
pub const SECTION_BLOCKS: usize = 4096;
pub const SECTIONS_PER_CHUNK: usize = 16;

const META_FILE: &str = "world.json";
const CHUNK_FILE: &str = "chunks.bin";
const MAGIC: &[u8; 4] = b"MSVC";
const PLAYER_FILE: &str = "player.json";
const TILES_FILE: &str = "tiles.json";
pub(crate) const LOCK_FILE: &str = "session.lock";
const MAX_META_BYTES: u64 = 64 * 1024;
const MAX_PLAYER_BYTES: u64 = 128 * 1024 * 1024;
const MAX_TILES_BYTES: u64 = 128 * 1024 * 1024;
const CHUNK_HEAD_BYTES: usize = 9;
const SECTION_BYTES: usize = 1 + 2 * SECTION_BLOCKS;
/// So many chunks may be stored without a section. Every other one pays with its own data.
const MAX_EMPTY_CHUNKS: u64 = 70_000;
const MAX_WORLDS: usize = 256;
const MAX_COORD: f64 = 3.0e7;
const MAX_FOLDER_CHARS: usize = 32;
const FOLDER_ATTEMPTS: u32 = 1000;
const RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

#[derive(Debug, Error)]
pub enum SaveError {
    #[error("cannot access {what}: {source}")]
    Io {
        what: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("the {what} is damaged: {reason}")]
    Damaged {
        what: &'static str,
        reason: &'static str,
    },
    #[error("the {what} was written by a newer version of the game (format {found})")]
    Newer { what: &'static str, found: u32 },
    #[error("the {what} has an unknown format ({found})")]
    Unknown { what: &'static str, found: u32 },
    #[error("needs a newer Mako (terrain {found})")]
    NewerTerrain { found: u32 },
    #[error("the world name is not valid")]
    InvalidName,
    #[error("the world folder is not valid")]
    InvalidFolder,
    #[error("there is no folder for new worlds")]
    NoRoot,
    #[error("the world is already open")]
    Locked,
}

impl SaveError {
    pub(crate) fn io(what: &'static str) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Io { what, source }
    }

    pub(crate) fn damaged(what: &'static str, reason: &'static str) -> Self {
        Self::Damaged { what, reason }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GameMode {
    Survival,
    Creative,
}

impl GameMode {
    pub fn id(self) -> u8 {
        match self {
            Self::Survival => 0,
            Self::Creative => 1,
        }
    }

    pub fn from_id(id: u8) -> Self {
        if id == 1 {
            Self::Creative
        } else {
            Self::Survival
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Survival => Self::Creative,
            Self::Creative => Self::Survival,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Difficulty {
    Peaceful,
    Easy,
    #[default]
    Normal,
    Hard,
}

impl Difficulty {
    pub const ALL: [Self; 4] = [Self::Peaceful, Self::Easy, Self::Normal, Self::Hard];

    pub fn id(self) -> u8 {
        match self {
            Self::Peaceful => 0,
            Self::Easy => 1,
            Self::Normal => 2,
            Self::Hard => 3,
        }
    }

    pub fn from_id(id: u8) -> Option<Self> {
        Self::ALL.get(usize::from(id)).copied()
    }

    pub fn next(self) -> Self {
        Self::ALL[(usize::from(self.id()) + 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorldType {
    #[default]
    Default,
    Flat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldSettings {
    pub game_mode: GameMode,
    pub cheats: bool,
    pub difficulty: Difficulty,
    pub world_type: WorldType,
    pub structures: bool,
    pub bonus_chest: bool,
    pub generator_options: String,
}

impl Default for WorldSettings {
    fn default() -> Self {
        Self::from(GameMode::Survival)
    }
}

impl From<GameMode> for WorldSettings {
    fn from(game_mode: GameMode) -> Self {
        Self {
            game_mode,
            cheats: false,
            difficulty: Difficulty::Normal,
            world_type: WorldType::Default,
            structures: true,
            bonus_chest: false,
            generator_options: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameRules {
    #[serde(default)]
    pub keep_inventory: bool,
    #[serde(default = "yes")]
    pub daylight_cycle: bool,
    #[serde(default = "yes")]
    pub mob_spawning: bool,
}

impl Default for GameRules {
    fn default() -> Self {
        Self {
            keep_inventory: false,
            daylight_cycle: true,
            mob_spawning: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlayerState {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
}

impl PlayerState {
    pub(crate) fn is_valid(&self) -> bool {
        [self.x, self.y, self.z]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= MAX_COORD)
            && self.yaw.is_finite()
            && self.pitch.is_finite()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedEnchantment {
    pub id: i64,
    pub level: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedStack {
    pub item: i64,
    pub count: i64,
    pub damage: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enchantments: Vec<SavedEnchantment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dye: Option<i64>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tag_hash: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
}

fn is_zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSlot {
    pub slot: i64,
    #[serde(flatten)]
    pub stack: SavedStack,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedDrop {
    pub position: [f64; 3],
    pub motion: [f64; 3],
    pub age: i64,
    pub delay: i64,
    #[serde(flatten)]
    pub stack: SavedStack,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedVitals {
    pub health: f64,
    pub food: i64,
    pub saturation: f64,
    pub exhaustion: f64,
    pub food_timer: i64,
    pub air: i64,
    pub burning: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedMob {
    pub kind: i64,
    pub position: [f64; 3],
    pub yaw: f64,
    pub health: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub colour: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub burning: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub age: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub growing: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedMobs {
    #[serde(default)]
    pub mobs: Vec<SavedMob>,
    #[serde(default)]
    pub populated: Vec<[i32; 2]>,
    /// The chunks that do not fit in `populated`. Versions up to 0.1.35 do not know this field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub populated_far: Vec<SavedRegion>,
}

/// One bit for each of 32 x 32 chunks, as base64.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedRegion {
    pub x: i32,
    pub z: i32,
    pub chunks: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedContainer {
    pub position: [i32; 3],
    #[serde(default)]
    pub slots: Vec<SavedSlot>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedFurnace {
    pub position: [i32; 3],
    #[serde(default)]
    pub slots: Vec<SavedSlot>,
    #[serde(default)]
    pub burn_left: i64,
    #[serde(default)]
    pub burn_total: i64,
    #[serde(default)]
    pub cook: i64,
    #[serde(default)]
    pub experience: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSign {
    pub position: [i32; 3],
    #[serde(default)]
    pub lines: Vec<String>,
}

/// A command block; `output` is the JSON text of what it answered last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedCommand {
    pub position: [i32; 3],
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub output: String,
    #[serde(default = "output_is_tracked")]
    pub track_output: bool,
}

const fn output_is_tracked() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedTiles {
    #[serde(default)]
    pub chests: Vec<SavedContainer>,
    #[serde(default)]
    pub furnaces: Vec<SavedFurnace>,
    #[serde(default)]
    pub signs: Vec<SavedSign>,
    #[serde(default)]
    pub commands: Vec<SavedCommand>,
    #[serde(default)]
    pub ender: Vec<SavedSlot>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlayerData {
    #[serde(default)]
    pub dead: bool,
    #[serde(default)]
    pub vitals: Option<SavedVitals>,
    #[serde(default)]
    pub selected: i64,
    #[serde(default)]
    pub inventory: Vec<SavedSlot>,
    #[serde(default)]
    pub spawn: Option<[f64; 3]>,
    #[serde(default)]
    pub drops: Vec<SavedDrop>,
    #[serde(default)]
    pub mobs: Option<SavedMobs>,
    #[serde(default)]
    pub experience: Option<SavedExperience>,
    #[serde(default)]
    pub bed: Option<[i32; 3]>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedExperience {
    pub level: i64,
    pub bar: f64,
    pub total: i64,
    #[serde(default)]
    pub seed: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldMeta {
    pub format: u32,
    pub name: String,
    #[serde(default)]
    pub id: String,
    pub seed: i64,
    #[serde(default = "first_generator")]
    pub generator: u32,
    pub created: i64,
    pub last_played: i64,
    pub game_mode: GameMode,
    #[serde(default)]
    pub player: Option<PlayerState>,
    #[serde(default)]
    pub time_of_day: i64,
    #[serde(default)]
    pub cheats: bool,
    #[serde(default)]
    pub difficulty: Difficulty,
    #[serde(default)]
    pub world_type: WorldType,
    #[serde(default = "yes")]
    pub structures: bool,
    #[serde(default)]
    pub bonus_chest: bool,
    #[serde(default)]
    pub generator_options: String,
    #[serde(default)]
    pub rules: GameRules,
}

impl WorldMeta {
    pub fn new(
        name: &str,
        seed: i64,
        settings: impl Into<WorldSettings>,
        now_ms: i64,
    ) -> Result<Self, SaveError> {
        let settings = settings.into();
        Ok(Self {
            format: FORMAT_VERSION,
            name: clean_name(name)?,
            id: new_world_id(),
            seed,
            generator: GENERATOR_VERSION,
            created: now_ms,
            last_played: now_ms,
            game_mode: settings.game_mode,
            player: None,
            time_of_day: 0,
            cheats: settings.cheats,
            difficulty: settings.difficulty,
            world_type: settings.world_type,
            structures: settings.structures,
            bonus_chest: settings.bonus_chest,
            generator_options: match settings.world_type {
                WorldType::Flat => FlatTerrain::normalized(&settings.generator_options),
                WorldType::Default => String::new(),
            },
            rules: GameRules::default(),
        })
    }

    pub fn settings(&self) -> WorldSettings {
        WorldSettings {
            game_mode: self.game_mode,
            cheats: self.cheats,
            difficulty: self.difficulty,
            world_type: self.world_type,
            structures: self.structures,
            bonus_chest: self.bonus_chest,
            generator_options: self.generator_options.clone(),
        }
    }

    pub fn terrain(&self) -> Terrain {
        match self.world_type {
            WorldType::Flat => Terrain::flat(&self.generator_options),
            WorldType::Default => Terrain::with_generator(self.seed, self.generator),
        }
    }

    fn validate(&self) -> Result<(), SaveError> {
        if clean_name(&self.name).is_err() {
            return Err(SaveError::damaged("world file", "the name is not valid"));
        }
        if self.player.is_some_and(|player| !player.is_valid()) {
            return Err(SaveError::damaged(
                "world file",
                "the player position is not valid",
            ));
        }
        Ok(())
    }
}

const WORLD_ID_CHARS: usize = 32;

fn new_world_id() -> String {
    use std::hash::{BuildHasher, RandomState};
    let a = RandomState::new().hash_one(std::time::SystemTime::now());
    let b = RandomState::new().hash_one(std::process::id());
    format!("{a:016x}{b:016x}")
}

fn valid_world_id(id: &str) -> bool {
    id.len() == WORLD_ID_CHARS
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn first_generator() -> u32 {
    1
}

fn yes() -> bool {
    true
}

pub(crate) fn clean_name(name: &str) -> Result<String, SaveError> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(SaveError::InvalidName);
    }
    Ok(name.to_string())
}

#[derive(Debug, Clone)]
pub struct SavedChunk {
    pub sections: Vec<(u8, Section)>,
}

impl PartialEq for SavedChunk {
    fn eq(&self, other: &Self) -> bool {
        self.sections.len() == other.sections.len()
            && self
                .sections
                .iter()
                .zip(&other.sections)
                .all(|((y, a), (other_y, b))| y == other_y && a.same_blocks(b))
    }
}

impl Eq for SavedChunk {}

/// Copies of a store share the chunks that neither of them changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChunkStore {
    chunks: BTreeMap<(i32, i32), Arc<SavedChunk>>,
}

impl ChunkStore {
    pub fn get(&self, cx: i32, cz: i32) -> Option<&SavedChunk> {
        self.chunks.get(&(cx, cz)).map(Arc::as_ref)
    }

    pub fn insert(&mut self, cx: i32, cz: i32, chunk: SavedChunk) -> bool {
        let changed = self.get(cx, cz) != Some(&chunk);
        if changed {
            self.chunks.insert((cx, cz), Arc::new(chunk));
        }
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

    fn unpacked_size(&self) -> u64 {
        let sections: u64 = self.chunks.values().map(|c| c.sections.len() as u64).sum();
        4 + self.chunks.len() as u64 * CHUNK_HEAD_BYTES as u64 + sections * SECTION_BYTES as u64
    }

    /// The size in the file has 32 bits. Above that it would be wrong and the world lost.
    fn fits_the_file(&self) -> bool {
        let size = self.unpacked_size();
        u32::try_from(size).is_ok() && self.chunks.len() as u64 <= most_chunks(size)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut raw = Vec::with_capacity(self.unpacked_size() as usize);
        raw.extend_from_slice(&(self.chunks.len() as u32).to_le_bytes());
        let mut states = [BlockState::AIR; SECTION_BLOCKS];
        for ((cx, cz), chunk) in &self.chunks {
            raw.extend_from_slice(&cx.to_le_bytes());
            raw.extend_from_slice(&cz.to_le_bytes());
            raw.push(chunk.sections.len() as u8);
            for (y, section) in &chunk.sections {
                raw.push(*y);
                section.copy_states(&mut states);
                let at = raw.len();
                raw.resize(at + 2 * SECTION_BLOCKS, 0);
                let pairs = raw[at..].as_chunks_mut::<2>().0;
                for (pair, state) in pairs.iter_mut().zip(&states) {
                    *pair = state.0.to_le_bytes();
                }
            }
        }
        let packed = lz4_flex::block::compress_prepend_size(&raw);
        drop(raw);
        let mut out = Vec::with_capacity(packed.len() + 6);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(FORMAT_VERSION as u16).to_le_bytes());
        out.extend_from_slice(&packed);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, SaveError> {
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
        let limit = (packed.len() as u64).saturating_mul(255).saturating_add(64);
        if claimed > limit {
            return Err(SaveError::damaged(WHAT, "the size is not possible"));
        }
        let raw = lz4_flex::block::decompress_size_prepended(packed)
            .map_err(|_| SaveError::damaged(WHAT, "it cannot be unpacked"))?;
        Self::parse(&raw)
    }

    fn parse(raw: &[u8]) -> Result<Self, SaveError> {
        const WHAT: &str = "chunk file";
        let mut cursor = Cursor { bytes: raw, at: 0 };
        let count = cursor.u32()?;
        if u64::from(count) > most_chunks(raw.len() as u64) {
            return Err(SaveError::damaged(WHAT, "too many chunks"));
        }
        let mut store = Self::default();
        for _ in 0..count {
            let cx = cursor.u32()? as i32;
            let cz = cursor.u32()? as i32;
            let section_count = usize::from(cursor.u8()?);
            if section_count > SECTIONS_PER_CHUNK {
                return Err(SaveError::damaged(WHAT, "too many sections"));
            }
            let mut sections = Vec::with_capacity(section_count);
            let mut previous = None;
            for _ in 0..section_count {
                let y = cursor.u8()?;
                if usize::from(y) >= SECTIONS_PER_CHUNK || previous.is_some_and(|p| p >= y) {
                    return Err(SaveError::damaged(WHAT, "the sections are out of order"));
                }
                previous = Some(y);
                let data = cursor
                    .take(SECTION_BLOCKS * 2)?
                    .try_into()
                    .map_err(|_| SaveError::damaged(WHAT, "it is cut short"))?;
                sections.push((y, Section::from_wire(data)));
            }
            if store
                .chunks
                .insert((cx, cz), Arc::new(SavedChunk { sections }))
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

/// How many chunks a file of this size, unpacked, may have.
fn most_chunks(unpacked: u64) -> u64 {
    MAX_EMPTY_CHUNKS + unpacked / (CHUNK_HEAD_BYTES + SECTION_BYTES) as u64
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

    fn u32(&mut self) -> Result<u32, SaveError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

#[derive(Debug)]
pub struct SaveLock {
    _file: fs::File,
}

/// Holds an operating-system lock on `session.lock` while a world is open.
/// The lock goes away with the process, so a crash or a killed game never
/// leaves the world locked; the file itself stays, like vanilla's.
impl SaveLock {
    pub fn acquire(dir: &Path) -> Result<Self, SaveError> {
        let path = dir.join(LOCK_FILE);
        let mut file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(SaveError::io("lock file"))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Err(SaveError::Locked),
            Err(fs::TryLockError::Error(error)) => return Err(SaveError::io("lock file")(error)),
        }
        file.set_len(0).map_err(SaveError::io("lock file"))?;
        write!(file, "{}", now_ms()).map_err(SaveError::io("lock file"))?;
        Ok(Self { _file: file })
    }
}

#[derive(Debug)]
pub struct WorldEntry {
    pub folder: String,
    pub meta: Result<WorldMeta, String>,
}

#[derive(Debug, Clone)]
pub struct Saves {
    root: Option<PathBuf>,
}

impl Saves {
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

    pub fn list(&self) -> Vec<WorldEntry> {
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
            entries.push(WorldEntry { folder, meta });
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
        settings: impl Into<WorldSettings>,
        now_ms: i64,
    ) -> Result<(String, WorldMeta), SaveError> {
        let root = self.root.as_ref().ok_or(SaveError::NoRoot)?;
        let meta = WorldMeta::new(name, seed, settings, now_ms)?;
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

    pub fn folder_for(&self, name: &str) -> String {
        let base = folder_name(name.trim());
        let Some(root) = &self.root else {
            return base;
        };
        (0..FOLDER_ATTEMPTS)
            .map(|attempt| {
                if attempt == 0 {
                    base.clone()
                } else {
                    format!("{base}-{attempt}")
                }
            })
            .find(|folder| !root.join(folder).exists())
            .unwrap_or(base)
    }

    /// For as long as somebody may write to the world. A second game that has the same world open
    /// would replace all that this one built, so only one gets it. Where the lock file cannot be
    /// made, for example on a disk without locks, the world opens without one, as it did before.
    pub fn lock(&self, folder: &str) -> Result<Option<SaveLock>, SaveError> {
        match SaveLock::acquire(&self.dir(folder)?) {
            Ok(lock) => Ok(Some(lock)),
            Err(SaveError::Locked) => Err(SaveError::Locked),
            Err(error) => {
                log::warn!("the world {folder} is not locked: {error}");
                Ok(None)
            }
        }
    }

    pub fn edit(&self, folder: &str, name: &str, settings: WorldSettings) -> Result<(), SaveError> {
        let _lock = self.lock(folder)?;
        let dir = self.dir(folder)?;
        let mut meta = read_meta(&dir)?;
        meta.name = clean_name(name)?;
        meta.game_mode = settings.game_mode;
        meta.cheats = settings.cheats;
        meta.difficulty = settings.difficulty;
        write_meta(&dir, &meta)
    }

    pub fn delete(&self, folder: &str) -> Result<(), SaveError> {
        // Windows does not remove a folder with an open file in it, so the lock is only tried.
        drop(self.lock(folder)?);
        let dir = self.dir(folder)?;
        fs::remove_dir_all(dir).map_err(SaveError::io("world folder"))
    }

    pub fn open(&self, folder: &str) -> Result<(WorldMeta, ChunkStore), SaveError> {
        self.open_assigning_id(folder)
            .map(|(meta, chunks, _)| (meta, chunks))
    }

    pub fn open_assigning_id(
        &self,
        folder: &str,
    ) -> Result<(WorldMeta, ChunkStore, bool), SaveError> {
        let dir = self.dir(folder)?;
        let mut meta = read_meta(&dir)?;
        let chunks = read_chunks(&dir)?;
        let mut assigned = false;
        if meta.id.is_empty() {
            meta.id = new_world_id();
            assigned = write_meta(&dir, &meta).is_ok();
            if !assigned {
                meta.id.clear();
            }
        }
        Ok((meta, chunks, assigned))
    }
}

pub(crate) fn valid_folder(folder: &str) -> bool {
    !folder.is_empty()
        && folder.chars().count() <= 64
        && folder != "."
        && folder != ".."
        && !folder.starts_with('.')
        && !folder.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
}

pub(crate) fn folder_name(name: &str) -> String {
    let mut folder: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .take(MAX_FOLDER_CHARS)
        .collect();
    folder = folder
        .trim_matches(|c: char| c == '.' || c == ' ')
        .to_string();
    if folder.is_empty() {
        folder = "New World".into();
    }
    if RESERVED.contains(&folder.to_lowercase().as_str()) {
        folder.insert(0, '_');
    }
    folder
}

pub fn read_meta(dir: &Path) -> Result<WorldMeta, SaveError> {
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
    if header.format > FORMAT_VERSION {
        return Err(SaveError::Newer {
            what: WHAT,
            found: header.format,
        });
    }
    if header.format != FORMAT_VERSION {
        return Err(SaveError::Unknown {
            what: WHAT,
            found: header.format,
        });
    }
    let mut meta: WorldMeta =
        serde_json::from_str(&text).map_err(|_| SaveError::damaged(WHAT, "it cannot be read"))?;
    if !valid_world_id(&meta.id) {
        meta.id.clear();
    }
    if meta.generator > GENERATOR_VERSION {
        return Err(SaveError::Newer {
            what: "terrain",
            found: meta.generator,
        });
    }
    meta.validate()?;
    Ok(meta)
}

pub fn write_meta(dir: &Path, meta: &WorldMeta) -> Result<(), SaveError> {
    meta.validate()?;
    let text = serde_json::to_vec_pretty(meta)
        .map_err(|_| SaveError::damaged("world file", "it cannot be written"))?;
    write_atomic(&dir.join(META_FILE), &text, "world file")
}

pub fn read_player(dir: &Path) -> Result<PlayerData, SaveError> {
    const WHAT: &str = "player file";
    let file = match fs::File::open(dir.join(PLAYER_FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(PlayerData::default()),
        Err(error) => return Err(SaveError::io(WHAT)(error)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_PLAYER_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(SaveError::io(WHAT))?;
    if bytes.len() as u64 > MAX_PLAYER_BYTES {
        return Err(SaveError::damaged(WHAT, "it is too large"));
    }
    serde_json::from_slice(&bytes).map_err(|_| SaveError::damaged(WHAT, "it cannot be read"))
}

pub fn write_player(dir: &Path, player: &PlayerData) -> Result<(), SaveError> {
    PlayerBytes::new(player)?.write(dir)
}

/// A player file that can be read again, ready to be written.
pub struct PlayerBytes(Vec<u8>);

impl PlayerBytes {
    pub fn new(player: &PlayerData) -> Result<Self, SaveError> {
        json_bytes(player, MAX_PLAYER_BYTES, "player file").map(Self)
    }

    pub fn write(&self, dir: &Path) -> Result<(), SaveError> {
        write_atomic(&dir.join(PLAYER_FILE), &self.0, "player file")
    }
}

fn json_bytes(value: &impl Serialize, most: u64, what: &'static str) -> Result<Vec<u8>, SaveError> {
    let bytes =
        serde_json::to_vec(value).map_err(|_| SaveError::damaged(what, "it cannot be written"))?;
    if bytes.len() as u64 > most {
        return Err(SaveError::damaged(what, "it would be too large"));
    }
    Ok(bytes)
}

pub fn read_tiles(dir: &Path) -> Result<SavedTiles, SaveError> {
    const WHAT: &str = "tile file";
    let file = match fs::File::open(dir.join(TILES_FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(SavedTiles::default()),
        Err(error) => return Err(SaveError::io(WHAT)(error)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_TILES_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(SaveError::io(WHAT))?;
    if bytes.len() as u64 > MAX_TILES_BYTES {
        return Err(SaveError::damaged(WHAT, "it is too large"));
    }
    serde_json::from_slice(&bytes).map_err(|_| SaveError::damaged(WHAT, "it cannot be read"))
}

pub fn write_tiles(dir: &Path, tiles: &SavedTiles) -> Result<(), SaveError> {
    TileBytes::new(tiles)?.write(dir)
}

/// A tile file that can be read again, ready to be written. `None` when there is nothing to keep.
pub struct TileBytes(Option<Vec<u8>>);

impl TileBytes {
    pub fn new(tiles: &SavedTiles) -> Result<Self, SaveError> {
        if *tiles == SavedTiles::default() {
            return Ok(Self(None));
        }
        json_bytes(tiles, MAX_TILES_BYTES, "tile file").map(|bytes| Self(Some(bytes)))
    }

    pub fn write(&self, dir: &Path) -> Result<(), SaveError> {
        let path = dir.join(TILES_FILE);
        match &self.0 {
            Some(bytes) => write_atomic(&path, bytes, "tile file"),
            None => remove_if_there(&path, "tile file"),
        }
    }
}

fn remove_if_there(path: &Path, what: &'static str) -> Result<(), SaveError> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(SaveError::io(what)(error)),
        _ => Ok(()),
    }
}

pub fn read_chunks(dir: &Path) -> Result<ChunkStore, SaveError> {
    let path = dir.join(CHUNK_FILE);
    match fs::read(&path) {
        Ok(bytes) => ChunkStore::decode(&bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(ChunkStore::default()),
        Err(error) => Err(SaveError::io("chunk file")(error)),
    }
}

pub fn write_chunks(dir: &Path, store: &ChunkStore) -> Result<(), SaveError> {
    let path = dir.join(CHUNK_FILE);
    if store.is_empty() {
        return remove_if_there(&path, "chunk file");
    }
    if !store.fits_the_file() {
        return Err(SaveError::damaged("chunk file", "it would be too large"));
    }
    write_atomic(&path, &store.encode(), "chunk file")
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8], what: &'static str) -> Result<(), SaveError> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
    let result = (|| {
        let mut file = fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();
    if let Err(source) = result {
        let _ = fs::remove_file(&temp);
        return Err(SaveError::Io { what, source });
    }
    Ok(())
}

pub fn seed_from_text(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(text.parse::<i64>().unwrap_or_else(|_| {
        let mut hash: i32 = 0;
        for unit in text.encode_utf16() {
            hash = hash.wrapping_mul(31).wrapping_add(i32::from(unit));
        }
        i64::from(hash)
    }))
}

pub fn random_seed() -> i64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mut z = nanos ^ (u64::from(std::process::id()) << 32);
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z ^ (z >> 31)) as i64
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(fill: u16) -> SavedChunk {
        let mut blocks = [BlockState::AIR; SECTION_BLOCKS];
        blocks[7] = BlockState(fill);
        blocks[4095] = BlockState(fill + 1);
        let section = Section::pack(&blocks);
        SavedChunk {
            sections: vec![(0, section.clone()), (5, section)],
        }
    }

    fn store() -> ChunkStore {
        let mut store = ChunkStore::default();
        store.insert(0, 0, chunk(16));
        store.insert(-3, 9, chunk(32));
        store
    }

    fn saves() -> (tempfile::TempDir, Saves) {
        let dir = tempfile::tempdir().expect("temp dir");
        let saves = Saves::new(Some(dir.path().join("singleplayer")));
        (dir, saves)
    }

    #[test]
    fn chunks_round_trip() {
        let store = store();
        let bytes = store.encode();
        assert_eq!(ChunkStore::decode(&bytes).expect("decode"), store);
        assert_eq!(store.encode(), bytes);
    }

    #[test]
    fn sections_of_any_variety_keep_their_blocks_through_the_file() {
        for kinds in [1, 2, 16, 17, 256, 257, 4096] {
            let blocks: [BlockState; SECTION_BLOCKS] =
                std::array::from_fn(|i| BlockState((i % kinds) as u16 + 16));
            let mut store = ChunkStore::default();
            let sections = vec![(2, Section::pack(&blocks))];
            store.insert(1, -1, SavedChunk { sections });
            let loaded = ChunkStore::decode(&store.encode()).expect("decode");
            assert_eq!(loaded, store, "{kinds}");
            let mut read = [BlockState::AIR; SECTION_BLOCKS];
            loaded.get(1, -1).expect("the chunk").sections[0]
                .1
                .copy_states(&mut read);
            assert_eq!(read, blocks, "{kinds}");
        }
    }

    #[test]
    fn chunks_are_equal_by_their_blocks_however_they_are_packed() {
        let mut edited = chunk(16);
        let section = &mut edited.sections[0].1;
        section.set(1, 2, 3, BlockState(99));
        assert_ne!(edited, chunk(16));
        edited.sections[0].1.set(1, 2, 3, BlockState::AIR);
        assert_eq!(edited, chunk(16));
    }

    #[test]
    fn a_copy_of_a_store_shares_its_chunks_and_keeps_them_when_the_store_changes() {
        let mut store = store();
        let copy = store.clone();
        let (cx, cz) = store.positions().next().expect("a chunk");
        let before = copy.get(cx, cz).expect("the chunk").clone();
        assert!(std::ptr::eq(
            store.get(cx, cz).expect("the chunk"),
            copy.get(cx, cz).expect("the chunk")
        ));
        assert!(!store.insert(cx, cz, before.clone()));
        let sections = Vec::new();
        assert!(store.insert(cx, cz, SavedChunk { sections }));
        assert_eq!(copy.get(cx, cz), Some(&before));
        assert_ne!(store, copy);
    }

    #[test]
    fn chunks_at_far_and_negative_coordinates_round_trip() {
        let spots = [
            (1000, 1000),
            (-1000, 50),
            (-1_000_000, -1_000_000),
            (i32::MAX / 16, i32::MIN / 16),
            (i32::MIN, i32::MAX),
        ];
        let mut store = ChunkStore::default();
        for (index, (cx, cz)) in spots.into_iter().enumerate() {
            store.insert(cx, cz, chunk(16 + index as u16));
        }
        let loaded = ChunkStore::decode(&store.encode()).expect("decode");
        assert_eq!(loaded, store);
        for (index, (cx, cz)) in spots.into_iter().enumerate() {
            assert_eq!(loaded.get(cx, cz), Some(&chunk(16 + index as u16)));
        }
        assert!(loaded.get(1000, -1000).is_none());
    }

    #[test]
    fn truncated_and_flipped_chunk_files_are_errors() {
        let bytes = store().encode();
        for cut in [0, 3, 9, 12, bytes.len() / 2, bytes.len() - 1] {
            assert!(ChunkStore::decode(&bytes[..cut]).is_err(), "cut {cut}");
        }
        let mut bad_magic = bytes.clone();
        bad_magic[0] ^= 0xff;
        assert!(ChunkStore::decode(&bad_magic).is_err());
        let mut lying = bytes.clone();
        lying[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(ChunkStore::decode(&lying).is_err());
        for position in (6..bytes.len()).step_by(7) {
            let mut flipped = bytes.clone();
            flipped[position] ^= 0x5a;
            let _ = ChunkStore::decode(&flipped);
        }
    }

    #[test]
    fn newer_chunk_format_is_named() {
        let mut bytes = store().encode();
        bytes[4..6].copy_from_slice(&9u16.to_le_bytes());
        assert!(matches!(
            ChunkStore::decode(&bytes),
            Err(SaveError::Newer { found: 9, .. })
        ));
    }

    #[test]
    fn duplicate_and_unordered_sections_are_rejected() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&1u32.to_le_bytes());
        raw.extend_from_slice(&0i32.to_le_bytes());
        raw.extend_from_slice(&0i32.to_le_bytes());
        raw.push(2);
        for y in [3u8, 3] {
            raw.push(y);
            raw.extend_from_slice(&[0u8; SECTION_BLOCKS * 2]);
        }
        assert!(ChunkStore::parse(&raw).is_err());
    }

    #[test]
    fn create_list_edit_delete() {
        let (_guard, saves) = saves();
        let (folder, meta) = saves
            .create("My World", 42, GameMode::Creative, 1000)
            .expect("create");
        assert_eq!(folder, "My World");
        assert_eq!(meta.seed, 42);
        let (second, _) = saves
            .create("My World", 1, GameMode::Survival, 2000)
            .expect("second");
        assert_eq!(second, "My World-1");
        let listed = saves.list();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].folder, "My World-1");
        let edited = WorldSettings {
            game_mode: GameMode::Survival,
            cheats: true,
            difficulty: Difficulty::Peaceful,
            world_type: WorldType::Flat,
            structures: false,
            bonus_chest: true,
            generator_options: crate::CLASSIC_FLAT.into(),
        };
        saves
            .edit(&folder, "Renamed", edited.clone())
            .expect("edit");
        let (opened, chunks) = saves.open(&folder).expect("open");
        assert_eq!(opened.name, "Renamed");
        assert_eq!(opened.seed, 42);
        assert_eq!(
            opened.settings(),
            WorldSettings {
                world_type: WorldType::Default,
                structures: true,
                bonus_chest: false,
                generator_options: String::new(),
                ..edited.clone()
            },
            "only name, game mode, cheats and difficulty change after creation"
        );
        assert!(chunks.is_empty());
        assert!(matches!(
            saves.edit(&folder, "  ", edited),
            Err(SaveError::InvalidName)
        ));
        saves.delete(&folder).expect("delete");
        assert_eq!(saves.list().len(), 1);
    }

    #[test]
    fn meta_and_chunks_survive_a_write() {
        let (_guard, saves) = saves();
        let (folder, mut meta) = saves
            .create("Round", -7, GameMode::Survival, 5)
            .expect("create");
        meta.player = Some(PlayerState {
            x: 1.5,
            y: 70.0,
            z: -3.25,
            yaw: 90.0,
            pitch: -10.0,
        });
        meta.time_of_day = 6000;
        let dir = saves.dir(&folder).expect("dir");
        write_meta(&dir, &meta).expect("meta");
        write_chunks(&dir, &store()).expect("chunks");
        let (read, chunks) = saves.open(&folder).expect("open");
        assert_eq!(read, meta);
        assert_eq!(chunks, store());
        assert!(!dir.join("world.json.tmp").exists());
        assert!(!dir.join("chunks.bin.tmp").exists());
    }

    #[test]
    fn damaged_world_files_show_an_error_in_the_list() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Bad", 1, GameMode::Survival, 5)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        for text in [
            "",
            "{",
            "not json",
            "{\"format\":1}",
            "{\"format\":1,\"name\":\"\",\"seed\":1,\"created\":0,\"last_played\":0,\"game_mode\":\"survival\"}",
            "{\"format\":1,\"name\":\"x\",\"seed\":1,\"created\":0,\"last_played\":0,\"game_mode\":\"survival\",\"player\":{\"x\":1e300,\"y\":0,\"z\":0,\"yaw\":0,\"pitch\":0}}",
        ] {
            fs::write(dir.join("world.json"), text).expect("write");
            let listed = saves.list();
            assert!(listed[0].meta.is_err(), "{text}");
            assert!(saves.open(&folder).is_err());
        }
        fs::write(dir.join("world.json"), vec![b' '; 70_000]).expect("write");
        assert!(saves.list()[0].meta.is_err());
        fs::write(dir.join("world.json"), [0xff, 0xfe, 0x00]).expect("write");
        assert!(saves.list()[0].meta.is_err());
    }

    #[test]
    fn worlds_get_a_stable_id_and_old_worlds_get_one_on_open() {
        let (_guard, saves) = saves();
        let (first, a) = saves.create("Same", 1, GameMode::Survival, 5).expect("a");
        let (second, b) = saves.create("same", 1, GameMode::Survival, 5).expect("b");
        assert!(valid_world_id(&a.id) && valid_world_id(&b.id));
        assert_ne!(a.id, b.id);
        let (opened, _, assigned) = saves.open_assigning_id(&first).expect("open");
        assert_eq!(opened.id, a.id);
        assert!(!assigned);

        let dir = saves.dir(&second).expect("dir");
        let mut old: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("world.json")).expect("read")).expect("json");
        old.as_object_mut().expect("object").remove("id");
        fs::write(dir.join("world.json"), old.to_string()).expect("write");
        let (migrated, _, assigned) = saves.open_assigning_id(&second).expect("open");
        assert!(assigned);
        assert!(valid_world_id(&migrated.id));
        assert_ne!(migrated.id, b.id);
        let (reopened, _, assigned) = saves.open_assigning_id(&second).expect("open");
        assert_eq!(reopened.id, migrated.id);
        assert!(!assigned);

        old["id"] = serde_json::Value::from("../not-an-id");
        fs::write(dir.join("world.json"), old.to_string()).expect("write");
        let (fixed, _, assigned) = saves.open_assigning_id(&second).expect("open");
        assert!(assigned);
        assert!(valid_world_id(&fixed.id));
    }

    #[test]
    fn a_newer_world_file_is_named_and_not_opened() {
        let (_guard, saves) = saves();
        let (folder, meta) = saves
            .create("Future", 1, GameMode::Survival, 5)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        let text = serde_json::to_string(&WorldMeta {
            format: 2,
            ..meta.clone()
        })
        .expect("json");
        fs::write(dir.join("world.json"), text).expect("write");
        let error = saves.open(&folder).expect_err("newer");
        assert!(matches!(error, SaveError::Newer { found: 2, .. }));
        assert!(error.to_string().contains("newer version"));
        let text = serde_json::to_string(&WorldMeta {
            generator: GENERATOR_VERSION + 1,
            ..meta.clone()
        })
        .expect("json");
        fs::write(dir.join("world.json"), text).expect("write");
        assert!(matches!(
            saves.open(&folder),
            Err(SaveError::Newer {
                what: "terrain",
                ..
            })
        ));
        let text = r#"{"format":0,"name":"x","seed":1,"created":0,"last_played":0,"game_mode":"survival"}"#;
        fs::write(dir.join("world.json"), text).expect("write");
        assert!(matches!(
            saves.open(&folder),
            Err(SaveError::Unknown { .. })
        ));
    }

    #[test]
    fn a_damaged_chunk_file_blocks_only_that_world() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Cut", 1, GameMode::Survival, 5)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        write_chunks(&dir, &store()).expect("chunks");
        let bytes = fs::read(dir.join("chunks.bin")).expect("read");
        fs::write(dir.join("chunks.bin"), &bytes[..bytes.len() / 2]).expect("cut");
        assert!(saves.list()[0].meta.is_ok());
        assert!(saves.open(&folder).is_err());
    }

    #[test]
    fn names_and_folders_are_cleaned() {
        assert!(WorldMeta::new("   ", 1, GameMode::Survival, 0).is_err());
        assert!(WorldMeta::new(&"x".repeat(33), 1, GameMode::Survival, 0).is_err());
        assert_eq!(folder_name("a/b:c"), "a_b_c");
        assert_eq!(folder_name("..."), "New World");
        assert_eq!(folder_name("CON"), "_CON");
        let (_guard, saves) = saves();
        for bad in ["", ".", "..", "../x", "a/b", ".hidden"] {
            assert!(saves.dir(bad).is_err(), "{bad}");
        }
        assert!(
            Saves::new(None)
                .create("x", 1, GameMode::Survival, 0)
                .is_err()
        );
        assert!(Saves::new(None).list().is_empty());
    }

    #[test]
    fn seed_text_matches_java_string_hash() {
        assert_eq!(seed_from_text(""), None);
        assert_eq!(seed_from_text("  "), None);
        assert_eq!(seed_from_text("12345"), Some(12345));
        assert_eq!(seed_from_text("-42"), Some(-42));
        assert_eq!(seed_from_text("hello"), Some(99_162_322));
        assert_eq!(seed_from_text("Mako Client"), Some(1_897_513_715));
        assert_eq!(seed_from_text("a"), Some(97));
    }

    #[test]
    fn the_tile_file_round_trips_may_be_missing_and_may_be_broken() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Hero", 1, GameMode::Survival, 5)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        assert_eq!(read_tiles(&dir).expect("missing"), SavedTiles::default());
        let tiles = SavedTiles {
            chests: vec![SavedContainer {
                position: [1, 2, 3],
                slots: vec![SavedSlot {
                    slot: 4,
                    stack: SavedStack {
                        item: 1,
                        count: 3,
                        ..SavedStack::default()
                    },
                }],
            }],
            signs: vec![SavedSign {
                position: [9, 9, 9],
                lines: vec!["hi".into()],
            }],
            commands: vec![SavedCommand {
                position: [7, 8, 9],
                command: "say \"hi\"".into(),
                output: "\"done\"".into(),
                track_output: false,
            }],
            ..SavedTiles::default()
        };
        write_tiles(&dir, &tiles).expect("write");
        assert_eq!(read_tiles(&dir).expect("read"), tiles);
        write_tiles(&dir, &SavedTiles::default()).expect("clear");
        assert!(!dir.join("tiles.json").exists());
        fs::write(dir.join("tiles.json"), b"{\"chests\": [").expect("write");
        assert!(read_tiles(&dir).is_err());
        fs::write(dir.join("tiles.json"), b"{\"furnaces\": []}").expect("write");
        assert_eq!(read_tiles(&dir).expect("sparse"), SavedTiles::default());
        let sparse = br#"{"commands": [{"position": [1, 2, 3]}]}"#;
        fs::write(dir.join("tiles.json"), sparse).expect("write");
        let read = read_tiles(&dir).expect("sparse command");
        assert_eq!(read.commands[0].command, "");
        assert!(read.commands[0].track_output);
    }

    #[test]
    fn the_player_file_round_trips_and_may_be_missing() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Hero", 1, GameMode::Survival, 5)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        assert_eq!(read_player(&dir).expect("missing"), PlayerData::default());
        let data = PlayerData {
            dead: false,
            vitals: Some(SavedVitals {
                health: 13.5,
                food: 11,
                saturation: 2.5,
                exhaustion: 1.25,
                food_timer: 4,
                air: 280,
                burning: 0,
            }),
            selected: 4,
            inventory: vec![SavedSlot {
                slot: 36,
                stack: SavedStack {
                    item: 276,
                    count: 1,
                    damage: 3,
                    enchantments: vec![SavedEnchantment { id: 16, level: 2 }],
                    ..SavedStack::default()
                },
            }],
            spawn: Some([1.5, 70.0, -2.5]),
            drops: vec![SavedDrop {
                position: [0.5, 64.0, 0.5],
                motion: [0.0, 0.25, 0.0],
                age: 12,
                delay: 3,
                stack: SavedStack {
                    item: 4,
                    count: 9,
                    ..SavedStack::default()
                },
            }],
            mobs: Some(SavedMobs {
                mobs: vec![SavedMob {
                    kind: 90,
                    position: [4.5, 64.0, -2.5],
                    yaw: 90.0,
                    health: 7.0,
                    colour: 0,
                    burning: 0,
                    age: 33,
                    growing: -120,
                }],
                populated: vec![[0, 0], [-1, 2]],
                populated_far: vec![SavedRegion {
                    x: -40,
                    z: 7,
                    chunks: "AQ==".into(),
                }],
            }),
            experience: Some(SavedExperience {
                level: 12,
                bar: 0.25,
                total: 300,
                seed: Some(-7),
            }),
            bed: Some([3, 65, -7]),
        };
        write_player(&dir, &data).expect("write");
        assert_eq!(read_player(&dir).expect("read"), data);
        assert!(saves.open(&folder).is_ok());
    }

    #[test]
    fn a_world_saved_before_player_data_still_opens() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Old", 1, GameMode::Survival, 5)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        let text = r#"{"format":1,"name":"Old","seed":1,"created":0,"last_played":0,"game_mode":"survival","time_of_day":42}"#;
        fs::write(dir.join("world.json"), text).expect("write");
        let (meta, _) = saves.open(&folder).expect("open");
        assert_eq!(meta.time_of_day, 42);
        assert_eq!(read_player(&dir).expect("player"), PlayerData::default());
    }

    #[test]
    fn a_world_saved_before_world_settings_gets_the_defaults() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Old", 1, GameMode::Creative, 5)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        let text = r#"{"format":1,"name":"Old","seed":1,"generator":2,"created":0,"last_played":0,"game_mode":"creative","time_of_day":7}"#;
        fs::write(dir.join("world.json"), text).expect("write");
        let (meta, _) = saves.open(&folder).expect("open");
        assert_eq!(
            meta.settings(),
            WorldSettings {
                game_mode: GameMode::Creative,
                ..WorldSettings::default()
            }
        );
        assert!(!meta.cheats);
        assert_eq!(meta.difficulty, Difficulty::Normal);
        assert_eq!(meta.world_type, WorldType::Default);
        assert!(meta.structures);
        assert!(!meta.bonus_chest);
        assert_eq!(meta.rules, GameRules::default());
    }

    #[test]
    fn game_rules_round_trip_and_missing_ones_get_vanilla_defaults() {
        let (_guard, saves) = saves();
        let (folder, mut meta) = saves
            .create("Rules", 1, GameMode::Survival, 5)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        meta.rules = GameRules {
            keep_inventory: true,
            daylight_cycle: false,
            mob_spawning: false,
        };
        write_meta(&dir, &meta).expect("write");
        assert_eq!(read_meta(&dir).expect("read").rules, meta.rules);
        let text = r#"{"format":1,"name":"Rules","seed":1,"created":0,"last_played":0,"game_mode":"survival","rules":{"keep_inventory":true}}"#;
        fs::write(dir.join("world.json"), text).expect("write");
        assert_eq!(
            read_meta(&dir).expect("read").rules,
            GameRules {
                keep_inventory: true,
                ..GameRules::default()
            }
        );
    }

    #[test]
    fn world_settings_round_trip_through_the_world_file() {
        let (_guard, saves) = saves();
        let settings = WorldSettings {
            game_mode: GameMode::Creative,
            cheats: true,
            difficulty: Difficulty::Hard,
            world_type: WorldType::Flat,
            structures: false,
            bonus_chest: true,
            generator_options: crate::FLAT_PRESETS[2].1.into(),
        };
        let (folder, created) = saves.create("New", 9, settings.clone(), 5).expect("create");
        assert_eq!(created.settings(), settings);
        let dir = saves.dir(&folder).expect("dir");
        let text = fs::read_to_string(dir.join("world.json")).expect("read");
        for field in [
            r#""cheats": true"#,
            r#""difficulty": "hard""#,
            r#""world_type": "flat""#,
            r#""structures": false"#,
            r#""bonus_chest": true"#,
            r#""generator_options": "3;minecraft:bedrock,5*minecraft:stone"#,
        ] {
            assert!(text.contains(field), "{field} missing in {text}");
        }
        let (meta, _) = saves.open(&folder).expect("open");
        assert_eq!(meta, created);
        let bad = text.replace(r#""difficulty": "hard""#, r#""difficulty": "extreme""#);
        fs::write(dir.join("world.json"), bad).expect("write");
        assert!(matches!(
            saves.open(&folder),
            Err(SaveError::Damaged { .. })
        ));
    }

    #[test]
    fn difficulties_cycle_and_map_to_vanilla_ids() {
        assert_eq!(Difficulty::from_id(0), Some(Difficulty::Peaceful));
        assert_eq!(Difficulty::from_id(3), Some(Difficulty::Hard));
        assert_eq!(Difficulty::from_id(4), None);
        let mut difficulty = Difficulty::Normal;
        let mut seen = Vec::new();
        for _ in 0..4 {
            difficulty = difficulty.next();
            seen.push(difficulty.id());
        }
        assert_eq!(seen, [3, 0, 1, 2]);
    }

    #[test]
    fn a_player_file_from_before_mobs_loads_without_them() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Quiet", 1, GameMode::Survival, 5)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        let old = r#"{"dead":false,"selected":2,"inventory":[],"drops":[]}"#;
        fs::write(dir.join("player.json"), old).expect("write");
        let data = read_player(&dir).expect("read");
        assert_eq!(data.selected, 2);
        assert_eq!(data.mobs, None);
        let sparse =
            r#"{"mobs":{"mobs":[{"kind":92,"position":[1.0,64.0,2.0],"yaw":0.0,"health":10.0}]}}"#;
        fs::write(dir.join("player.json"), sparse).expect("write");
        let mobs = read_player(&dir).expect("read").mobs.expect("mobs");
        assert_eq!(mobs.mobs.len(), 1);
        assert_eq!(mobs.mobs[0].colour, 0);
        assert!(mobs.populated.is_empty());
        assert!(mobs.populated_far.is_empty());
    }

    #[test]
    fn a_player_file_with_thousands_of_animals_opens_again() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Zoo", 1, GameMode::Survival, 5)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        let cow = |i: i32| SavedMob {
            kind: 92,
            position: [f64::from(i) + 0.5, 64.0, f64::from(-i) + 0.5],
            yaw: 0.5,
            health: 10.0,
            age: 100_000,
            ..SavedMob::default()
        };
        let data = PlayerData {
            mobs: Some(SavedMobs {
                mobs: (0..20_000).map(cow).collect(),
                ..SavedMobs::default()
            }),
            ..PlayerData::default()
        };
        write_player(&dir, &data).expect("write");
        let size = fs::metadata(dir.join("player.json")).expect("file").len();
        assert!(size > 1024 * 1024, "{size}");
        assert_eq!(read_player(&dir).expect("read"), data);
    }

    #[test]
    fn a_broken_player_file_is_an_error_that_does_not_block_the_world() {
        let (_guard, saves) = saves();
        let (folder, _) = saves
            .create("Bad", 1, GameMode::Survival, 5)
            .expect("create");
        let dir = saves.dir(&folder).expect("dir");
        fs::write(dir.join("player.json"), b"{\"inventory\": [{\"slot\": ").expect("write");
        assert!(read_player(&dir).is_err());
        assert!(saves.open(&folder).is_ok());
        fs::write(dir.join("player.json"), vec![b' '; 2 * 1024 * 1024]).expect("write");
        assert!(read_player(&dir).is_err());
    }

    #[test]
    fn a_flat_world_keeps_a_valid_preset_and_builds_flat_terrain() {
        let (_guard, saves) = saves();
        let flat = |code: &str| WorldSettings {
            world_type: WorldType::Flat,
            generator_options: code.into(),
            ..WorldSettings::default()
        };
        let (_, broken) = saves
            .create("Broken", 3, flat("3;nope"), 1)
            .expect("create");
        assert_eq!(broken.generator_options, crate::CLASSIC_FLAT);
        let (_, desert) = saves
            .create("Desert", 3, flat(crate::FLAT_PRESETS[6].1), 1)
            .expect("create");
        assert_eq!(desert.generator_options, crate::FLAT_PRESETS[6].1);
        let terrain = desert.terrain();
        assert_eq!(terrain.spawn_pos(), [0.5, 64.0, 0.5]);
        assert_eq!(terrain.chunk(4, -4).get(70, 63, -60) >> 4, 12);
        assert_eq!(terrain.biome_at(1000, 1000), Some(2));
        let (_, normal) = saves
            .create(
                "Normal",
                3,
                WorldSettings {
                    generator_options: "3;minecraft:stone".into(),
                    ..WorldSettings::default()
                },
                1,
            )
            .expect("create");
        assert!(normal.generator_options.is_empty());
        assert_eq!(
            normal.terrain(),
            Terrain::with_generator(3, GENERATOR_VERSION)
        );
    }

    fn flat_chunk(sections: u8) -> SavedChunk {
        let stone = Section::pack(&[BlockState(16); SECTION_BLOCKS]);
        SavedChunk {
            sections: (0..sections).map(|y| (y, stone.clone())).collect(),
        }
    }

    fn world_of(chunks: i32, sections: u8) -> ChunkStore {
        let mut store = ChunkStore::default();
        for at in 0..chunks {
            store.insert(at % 300, at / 300, flat_chunk(sections));
        }
        store
    }

    fn chest_of_books(x: i32) -> SavedContainer {
        let tag = "A".repeat(40_000);
        let book = |slot| SavedSlot {
            slot,
            stack: SavedStack {
                item: 387,
                count: 1,
                tag: Some(tag.clone()),
                ..SavedStack::default()
            },
        };
        SavedContainer {
            position: [x, 64, 0],
            slots: (0..27).map(book).collect(),
        }
    }

    fn tiles_with(chests: i32) -> SavedTiles {
        SavedTiles {
            chests: (0..chests).map(chest_of_books).collect(),
            ..SavedTiles::default()
        }
    }

    fn player_with(chests: i32) -> PlayerData {
        PlayerData {
            inventory: (0..chests).flat_map(|x| chest_of_books(x).slots).collect(),
            ..PlayerData::default()
        }
    }

    /// Whatever was written must open again. What cannot be opened must be refused, and then the
    /// file from before stays.
    fn opens_or_keeps_the_old<T: PartialEq>(
        old: &T,
        new: &T,
        write: impl Fn(&T) -> Result<(), SaveError>,
        read: impl Fn() -> Result<T, SaveError>,
    ) {
        write(old).expect("a small file");
        let expected = if write(new).is_ok() { new } else { old };
        let found = read().unwrap_or_else(|error| panic!("the file is lost: {error}"));
        assert!(found == *expected, "something else was read");
    }

    #[test]
    fn a_world_with_more_than_seventy_thousand_changed_chunks_opens_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = world_of(70_001, 1);
        write_chunks(dir.path(), &store).expect("write");
        let loaded = read_chunks(dir.path())
            .unwrap_or_else(|error| panic!("the world does not open: {error}"));
        assert!(loaded == store, "other chunks were read");
    }

    #[test]
    fn a_chunk_file_cannot_claim_more_chunks_than_it_has_data_for() {
        let mut claims = u32::MAX.to_le_bytes().to_vec();
        claims.extend_from_slice(&[0; 100]);
        assert!(ChunkStore::parse(&claims).is_err());
        let count = 1_000_000u32;
        let mut empty = count.to_le_bytes().to_vec();
        for cx in 0..count {
            empty.extend_from_slice(&cx.to_le_bytes());
            empty.extend_from_slice(&[0; 5]);
        }
        assert!(
            ChunkStore::parse(&empty).is_err(),
            "nine bytes in the file must not become a stored chunk a million times"
        );
    }

    #[test]
    fn more_sections_than_the_chunk_file_can_hold_never_replace_the_good_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        // The size in the file has 32 bits, and this is 800 KB more than they can say.
        let store = world_of(32_768, 16);
        opens_or_keeps_the_old(
            &world_of(1, 1),
            &store,
            |store| write_chunks(dir.path(), store),
            || read_chunks(dir.path()),
        );
    }

    #[test]
    fn a_tile_file_with_many_written_books_opens_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let tiles = tiles_with(16);
        write_tiles(dir.path(), &tiles).expect("write");
        let loaded =
            read_tiles(dir.path()).unwrap_or_else(|error| panic!("the chests are lost: {error}"));
        assert!(loaded == tiles, "other chests were read");
    }

    #[test]
    fn a_player_file_with_many_written_books_opens_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let player = player_with(16);
        write_player(dir.path(), &player).expect("write");
        let loaded =
            read_player(dir.path()).unwrap_or_else(|error| panic!("the player is lost: {error}"));
        assert!(loaded == player, "another player was read");
    }

    #[test]
    fn a_tile_or_player_file_too_large_to_read_never_replaces_the_good_one() {
        let dir = tempfile::tempdir().expect("temp dir");
        opens_or_keeps_the_old(
            &tiles_with(1),
            &tiles_with(130),
            |tiles| write_tiles(dir.path(), tiles),
            || read_tiles(dir.path()),
        );
        opens_or_keeps_the_old(
            &player_with(1),
            &player_with(130),
            |player| write_player(dir.path(), player),
            || read_player(dir.path()),
        );
    }

    #[test]
    fn a_world_file_that_could_not_be_opened_never_replaces_the_good_one() {
        let dir = tempfile::tempdir().expect("temp dir");
        let good = WorldMeta::new("Far", 1, GameMode::Survival, 5).expect("meta");
        for x in [f64::NAN, f64::INFINITY, 2.0 * MAX_COORD] {
            let player = Some(PlayerState {
                x,
                y: 64.0,
                z: 0.0,
                yaw: 0.0,
                pitch: 0.0,
            });
            let far = WorldMeta {
                player,
                ..good.clone()
            };
            opens_or_keeps_the_old(
                &good,
                &far,
                |meta| write_meta(dir.path(), meta),
                || read_meta(dir.path()),
            );
        }
    }
}
