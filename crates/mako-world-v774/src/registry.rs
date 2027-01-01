use crate::environment::{self, Attributes, BiomeInfo};
use crate::hanging::{PAINTING_VARIANTS, Painting};
use std::borrow::{Borrow, Cow};
use std::collections::BTreeMap;
use std::fmt;
use std::hash::Hash;
use std::io::Read;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::SystemTime;

use rustc_hash::FxHashMap;
use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};

use mako_protocol::v774::ConfiguredSession;
use mako_protocol::v774::configuration::{
    MAX_REGISTRIES, MAX_REGISTRY_ENTRIES, MAX_TAG_ENTRIES, Registry, RegistryEntry, RegistryTags,
};
use mako_protocol::v774::nbt::Nbt;

use crate::tool::Tool;
use crate::{AIR, BlockState};

pub const MAX_REPORT_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_BLOCKS: usize = 8192;
pub const MAX_STATE_ID: u32 = 65_536;
pub const MAX_ITEMS: usize = 8192;
pub const MAX_ENTITY_TYPES: usize = 4096;
pub const MAX_ENTITY_TYPE_ID: u32 = 65_536;
pub const MAX_SOUND_EVENTS: usize = 4096;
pub const MAX_SOUND_EVENT_ID: u32 = 65_536;

pub const REGISTRY_BLOCK: &str = "minecraft:block";
pub const REGISTRY_ITEM: &str = "minecraft:item";
pub const REGISTRY_ENTITY_TYPE: &str = "minecraft:entity_type";
pub const REGISTRY_SOUND_EVENT: &str = "minecraft:sound_event";

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("registry report too large: {0} bytes")]
    FileTooLarge(u64),
    #[error("registry report json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("too many blocks: {0}")]
    TooManyBlocks(usize),
    #[error("block state id {0} out of range")]
    StateOutOfRange(u32),
    #[error("duplicate block state id {0}")]
    DuplicateState(u32),
    #[error("too many items: {0}")]
    TooManyItems(usize),
    #[error("too many entity types: {0}")]
    TooManyEntityTypes(usize),
    #[error("entity type id {0} out of range")]
    EntityTypeIdOutOfRange(u32),
    #[error("duplicate entity type id {0}")]
    DuplicateEntityType(u32),
    #[error("too many sound events: {0}")]
    TooManySoundEvents(usize),
    #[error("sound event id {0} out of range")]
    SoundEventIdOutOfRange(u32),
    #[error("duplicate sound event id {0}")]
    DuplicateSoundEvent(u32),
    #[error("too many registries: {0}")]
    TooManyRegistries(usize),
    #[error("too many registry entries: {0}")]
    TooManyEntries(usize),
    #[error("too many tags: {0}")]
    TooManyTags(usize),
    #[error("registry entry id {0} out of range")]
    ProtocolIdOutOfRange(u32),
}

fn read_report_bytes(path: &Path) -> Result<Vec<u8>, RegistryError> {
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    if len > MAX_REPORT_BYTES as u64 {
        return Err(RegistryError::FileTooLarge(len));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(MAX_REPORT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_REPORT_BYTES {
        return Err(RegistryError::FileTooLarge(bytes.len() as u64));
    }
    Ok(bytes)
}

/// A report as it was when it was read, so a changed one is read again.
#[derive(PartialEq, Eq)]
struct Stamp {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
}

impl Stamp {
    fn of(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        Some(Self {
            path: path.to_path_buf(),
            len: metadata.len(),
            modified: metadata.modified().ok()?,
        })
    }
}

/// The tables read from report files that are still in use. The game, its player and the world it
/// hosts each ask for the same reports: they get one table.
struct SharedTables<T>(Mutex<Vec<(Vec<Stamp>, Weak<T>)>>);

impl<T> SharedTables<T> {
    const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn get(
        &self,
        paths: &[&Path],
        read: impl FnOnce() -> Result<T, RegistryError>,
    ) -> Result<Arc<T>, RegistryError> {
        let stamps: Option<Vec<Stamp>> = paths.iter().map(|path| Stamp::of(path)).collect();
        let Some(stamps) = stamps else {
            return read().map(Arc::new);
        };
        // Held while reading: who asks meanwhile waits for this table instead of making another.
        let mut tables = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let known = tables
            .iter()
            .find(|(known, _)| *known == stamps)
            .and_then(|(_, table)| table.upgrade());
        if let Some(table) = known {
            return Ok(table);
        }
        let table = Arc::new(read()?);
        tables.retain(|(_, table)| table.strong_count() > 0);
        tables.push((stamps, Arc::downgrade(&table)));
        Ok(table)
    }
}

const NAMESPACE: &str = "minecraft:";

/// Looks up `name` as it is and, when it names no namespace, in `minecraft:`.
fn find<'a, K, V>(map: &'a FxHashMap<K, V>, name: &str) -> Option<&'a V>
where
    K: Borrow<str> + Eq + Hash,
{
    if let Some(value) = map.get(name) {
        return Some(value);
    }
    if name.contains(':') {
        return None;
    }
    let len = NAMESPACE.len() + name.len();
    let mut buffer = [0u8; 64];
    match buffer.get_mut(..len) {
        Some(full) => {
            full[..NAMESPACE.len()].copy_from_slice(NAMESPACE.as_bytes());
            full[NAMESPACE.len()..].copy_from_slice(name.as_bytes());
            map.get(std::str::from_utf8(full).ok()?)
        }
        None => map.get(format!("{NAMESPACE}{name}").as_str()),
    }
}

fn strip_minecraft_prefix(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// Waterlogged blocks and the plants that always grow in water hold a water source.
pub fn holds_water(short_name: &str, properties: &[(Box<str>, Box<str>)]) -> bool {
    holds_water_by(short_name, |key| {
        properties
            .iter()
            .find(|(name, _)| name.as_ref() == key)
            .map(|(_, value)| value.as_ref())
    })
}

/// `holds_water` for a state whose properties `property` answers.
pub fn holds_water_by<'a>(short_name: &str, property: impl Fn(&str) -> Option<&'a str>) -> bool {
    matches!(
        short_name,
        "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass"
    ) || property("waterlogged") == Some("true")
}

/// The items that place a block of another name, all of them (`placement_support_1211.rs`).
const PLACES_OTHER_BLOCK: [(&str, &str); 14] = [
    ("beetroot_seeds", "beetroots"),
    ("carrot", "carrots"),
    ("cocoa_beans", "cocoa"),
    ("glow_berries", "cave_vines"),
    ("melon_seeds", "melon_stem"),
    ("pitcher_pod", "pitcher_crop"),
    ("potato", "potatoes"),
    ("powder_snow_bucket", "powder_snow"),
    ("pumpkin_seeds", "pumpkin_stem"),
    ("redstone", "redstone_wire"),
    ("string", "tripwire"),
    ("sweet_berries", "sweet_berry_bush"),
    ("torchflower_seeds", "torchflower_crop"),
    ("wheat_seeds", "wheat"),
];

/// The block an item places.
pub fn placed_block_name(item_name: &str) -> &str {
    let short = strip_minecraft_prefix(item_name);
    PLACES_OTHER_BLOCK
        .iter()
        .find(|(item, _)| *item == short)
        .map_or(short, |(_, block)| block)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockRenderClass {
    Air,
    Opaque,
    Cutout,
    Translucent,
    Liquid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEntry {
    pub name: String,
    pub short_name: String,
    pub default_state: BlockState,
    pub render_class: BlockRenderClass,
}

/// The properties of a block state by name. States of different blocks share equal lists.
type Properties = Arc<[(Box<str>, Box<str>)]>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockStateInfo {
    pub block: u16,
    pub properties: Properties,
    pub variant_key: Arc<str>,
}

/// The blocks and their states. A clone shares the tables.
#[derive(Debug, Clone, Default)]
pub struct BlockRegistry {
    /// By state id, beside the table because the mesher asks for every block.
    classes: Arc<[BlockRenderClass]>,
    table: Arc<BlockTable>,
}

#[derive(Debug, Default)]
struct BlockTable {
    blocks: Vec<BlockEntry>,
    states: Vec<Option<BlockStateInfo>>,
    classes: Arc<[BlockRenderClass]>,
    by_name: FxHashMap<String, u16>,
    /// The states of the first block, then those of the second and so on, by variant key.
    by_variant: Vec<BlockState>,
    /// Where each block's states end in `by_variant`.
    variants_end: Vec<u32>,
    protocol_ids: Vec<i32>,
}

#[derive(Deserialize)]
struct RawBlock<'a> {
    #[serde(borrow, default)]
    states: Vec<RawState<'a>>,
}

#[derive(Deserialize)]
struct RawState<'a> {
    id: u32,
    #[serde(default)]
    default: bool,
    #[serde(borrow, default)]
    properties: RawProperties<'a>,
}

/// A string of the report itself, copied only when it has escapes.
#[derive(Deserialize)]
struct RawText<'a>(#[serde(borrow)] Cow<'a, str>);

/// Sorted by name, a repeated name with its last value.
#[derive(Default)]
struct RawProperties<'a>(Vec<(Cow<'a, str>, Cow<'a, str>)>);

impl<'de: 'a, 'a> Deserialize<'de> for RawProperties<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Pairs<'a>(PhantomData<&'a str>);

        impl<'de: 'a, 'a> Visitor<'de> for Pairs<'a> {
            type Value = RawProperties<'a>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map of block state properties")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut pairs: Vec<(Cow<'a, str>, Cow<'a, str>)> = Vec::new();
                while let Some((name, value)) = map.next_entry::<RawText<'a>, RawText<'a>>()? {
                    match pairs.binary_search_by(|(known, _)| known.cmp(&name.0)) {
                        Ok(at) => pairs[at].1 = value.0,
                        Err(at) => pairs.insert(at, (name.0, value.0)),
                    }
                }
                Ok(RawProperties(pairs))
            }
        }

        deserializer.deserialize_map(Pairs(PhantomData))
    }
}

impl BlockRegistry {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Reads the block report. Two registries of the same unchanged file share their tables.
    pub fn from_file(path: &Path) -> Result<Self, RegistryError> {
        static TABLES: SharedTables<BlockTable> = SharedTables::new();
        TABLES
            .get(&[path], || {
                BlockTable::from_report(&read_report_bytes(path)?)
            })
            .map(Self::from_table)
    }

    pub fn from_blocks_report(bytes: &[u8]) -> Result<Self, RegistryError> {
        BlockTable::from_report(bytes).map(|table| Self::from_table(Arc::new(table)))
    }

    fn from_table(table: Arc<BlockTable>) -> Self {
        Self {
            classes: table.classes.clone(),
            table,
        }
    }
}

impl BlockTable {
    fn from_report(bytes: &[u8]) -> Result<Self, RegistryError> {
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(RegistryError::FileTooLarge(bytes.len() as u64));
        }
        let raw: BTreeMap<String, RawBlock<'_>> = serde_json::from_slice(bytes)?;
        if raw.len() > MAX_BLOCKS {
            return Err(RegistryError::TooManyBlocks(raw.len()));
        }

        let mut max_id = 0u32;
        let mut any_state = false;
        for block in raw.values() {
            for state in &block.states {
                if state.id >= MAX_STATE_ID {
                    return Err(RegistryError::StateOutOfRange(state.id));
                }
                max_id = max_id.max(state.id);
                any_state = true;
            }
        }

        let mut blocks = Vec::with_capacity(raw.len());
        let mut by_name = FxHashMap::default();
        let mut by_variant = Vec::new();
        let mut variants_end = Vec::with_capacity(raw.len());
        let mut states: Vec<Option<BlockStateInfo>> = if any_state {
            vec![None; max_id as usize + 1]
        } else {
            Vec::new()
        };
        let mut shared: FxHashMap<Arc<str>, Properties> = FxHashMap::default();
        let mut variant = String::new();

        for (name, raw_block) in raw {
            let Some(default_raw) = raw_block
                .states
                .iter()
                .find(|s| s.default)
                .or_else(|| raw_block.states.first())
            else {
                continue;
            };
            let block_index = blocks.len() as u16;
            let short_name = strip_minecraft_prefix(&name).to_string();
            let render_class = classify_render_class(&short_name);
            by_name.insert(name.clone(), block_index);
            blocks.push(BlockEntry {
                name,
                short_name,
                default_state: default_raw.id,
                render_class,
            });

            let first = by_variant.len();
            for state in raw_block.states {
                let slot = &mut states[state.id as usize];
                if slot.is_some() {
                    return Err(RegistryError::DuplicateState(state.id));
                }
                write_variant_key(&mut variant, &state.properties);
                let known = shared.get_key_value(variant.as_str());
                let (variant_key, properties) = match known {
                    Some((key, properties)) => (key.clone(), properties.clone()),
                    None => {
                        let key: Arc<str> = variant.as_str().into();
                        let properties: Properties = state
                            .properties
                            .0
                            .iter()
                            .map(|(k, v)| (Box::<str>::from(&**k), Box::<str>::from(&**v)))
                            .collect();
                        shared.insert(key.clone(), properties.clone());
                        (key, properties)
                    }
                };
                by_variant.push(state.id);
                *slot = Some(BlockStateInfo {
                    block: block_index,
                    properties,
                    variant_key,
                });
            }
            by_variant[first..]
                .sort_by(|&a, &b| variant_key(&states, a).cmp(variant_key(&states, b)));
            variants_end.push(by_variant.len() as u32);
        }

        let classes = states
            .iter()
            .enumerate()
            .map(|(id, info)| {
                let entry = info
                    .as_ref()
                    .and_then(|info| blocks.get(usize::from(info.block)));
                entry.map_or_else(
                    || unknown_render_class(id as BlockState),
                    |entry: &BlockEntry| entry.render_class,
                )
            })
            .collect();

        // Block state ids are handed out in block registry order, so a
        // block's network id is its rank by lowest state id.
        let mut first_state: Vec<(u32, usize)> = vec![(u32::MAX, 0); blocks.len()];
        for (index, entry) in first_state.iter_mut().enumerate() {
            entry.1 = index;
        }
        for (state, info) in states.iter().enumerate() {
            if let Some(info) = info
                && let Some(entry) = first_state.get_mut(usize::from(info.block))
            {
                entry.0 = entry.0.min(state as u32);
            }
        }
        first_state.sort_unstable();
        let mut protocol_ids = vec![0; blocks.len()];
        for (rank, (_, index)) in first_state.into_iter().enumerate() {
            protocol_ids[index] = rank as i32;
        }

        Ok(Self {
            blocks,
            states,
            classes,
            by_name,
            by_variant,
            variants_end,
            protocol_ids,
        })
    }

    /// The states of a block, sorted by variant key.
    fn variants(&self, block: usize) -> Option<&[BlockState]> {
        let end = *self.variants_end.get(block)? as usize;
        let start = match block.checked_sub(1) {
            Some(before) => *self.variants_end.get(before)? as usize,
            None => 0,
        };
        self.by_variant.get(start..end)
    }
}

fn variant_key(states: &[Option<BlockStateInfo>], id: BlockState) -> &str {
    states
        .get(id as usize)
        .and_then(Option::as_ref)
        .map_or("", |info| &*info.variant_key)
}

/// The class of a state id the report does not have.
fn unknown_render_class(id: BlockState) -> BlockRenderClass {
    if id == AIR {
        BlockRenderClass::Air
    } else {
        BlockRenderClass::Opaque
    }
}

impl BlockRegistry {
    pub fn state(&self, id: BlockState) -> Option<&BlockStateInfo> {
        self.table.states.get(id as usize)?.as_ref()
    }

    pub fn property(&self, id: BlockState, key: &str) -> Option<&str> {
        self.state(id)?
            .properties
            .iter()
            .find(|(name, _)| name.as_ref() == key)
            .map(|(_, value)| value.as_ref())
    }

    pub fn block(&self, id: BlockState) -> Option<&BlockEntry> {
        let info = self.state(id)?;
        self.table.blocks.get(usize::from(info.block))
    }

    pub fn block_protocol_id(&self, id: BlockState) -> Option<i32> {
        let block = self.state(id)?.block;
        self.table.protocol_ids.get(usize::from(block)).copied()
    }

    pub fn block_name(&self, id: BlockState) -> Option<&str> {
        self.block(id).map(|b| b.name.as_str())
    }

    pub fn short_name(&self, id: BlockState) -> Option<&str> {
        self.block(id).map(|b| b.short_name.as_str())
    }

    #[inline]
    pub fn render_class(&self, id: BlockState) -> BlockRenderClass {
        match self.classes.get(id as usize) {
            Some(&class) => class,
            None => unknown_render_class(id),
        }
    }

    #[inline]
    pub fn is_air(&self, id: BlockState) -> bool {
        self.render_class(id) == BlockRenderClass::Air
    }

    /// Whether placement into this state replaces it rather than using the adjacent cell.
    /// minecraft.wiki/w/Block_properties and minecraft.wiki/w/Block_tag list these
    /// replaceable blocks; the 1.21.11 oracle pins short grass and one-layer snow in
    /// `replace_short_grass_stone` and `replace_snow_layer_stone`.
    pub fn is_replaceable(&self, id: BlockState) -> bool {
        if self.is_air(id) {
            return true;
        }
        match self.short_name(id) {
            Some(
                "water" | "lava" | "bubble_column" | "bush" | "dead_bush" | "fern" | "large_fern"
                | "fire" | "soul_fire" | "glow_lichen" | "hanging_roots" | "leaf_litter" | "light"
                | "nether_sprouts" | "red_shrub" | "resin_clump" | "sculk_vein" | "crimson_roots"
                | "warped_roots" | "seagrass" | "tall_seagrass" | "short_dry_grass" | "short_grass"
                | "tall_dry_grass" | "structure_void" | "tall_grass" | "vine",
            ) => true,
            Some("snow") => self.state(id).is_some_and(|info| {
                info.properties
                    .iter()
                    .any(|(name, value)| name.as_ref() == "layers" && value.as_ref() == "1")
            }),
            _ => false,
        }
    }

    /// `state` with one property changed.
    pub fn with_property(&self, state: BlockState, key: &str, value: &str) -> Option<BlockState> {
        self.with_properties(state, &[(key, value)])
    }

    /// `state` with these properties changed.
    pub fn with_properties(
        &self,
        state: BlockState,
        changes: &[(&str, &str)],
    ) -> Option<BlockState> {
        let info = self.state(state)?;
        let mut name = self.block_name(state)?.to_string();
        for (index, (name_of, old)) in info.properties.iter().enumerate() {
            let value = changes
                .iter()
                .find(|(key, _)| *key == name_of.as_ref())
                .map_or(old.as_ref(), |(_, value)| value);
            name.push(if index == 0 { '[' } else { ',' });
            name.push_str(name_of);
            name.push('=');
            name.push_str(value);
        }
        if !info.properties.is_empty() {
            name.push(']');
        }
        self.state_by_name(&name)
    }

    /// Whether placing `placed` replaces `current`. A plant does not replace its own kind.
    pub fn can_replace(&self, current: BlockState, placed: BlockState) -> bool {
        self.is_replaceable(current)
            && (self.is_air(current) || self.block_name(current) != self.block_name(placed))
    }

    pub fn default_state(&self, name: &str) -> Option<BlockState> {
        let block = *find(&self.table.by_name, name)?;
        Some(self.table.blocks[usize::from(block)].default_state)
    }

    pub fn state_name(&self, id: BlockState) -> Option<String> {
        let info = self.state(id)?;
        let name = &self.table.blocks[usize::from(info.block)].name;
        if info.variant_key.is_empty() {
            Some(name.clone())
        } else {
            Some(format!("{name}[{}]", info.variant_key))
        }
    }

    pub fn state_by_name(&self, name: &str) -> Option<BlockState> {
        let (block, variant) = match name.split_once('[') {
            Some((block, rest)) => (block, rest.strip_suffix(']').filter(|v| !v.is_empty())?),
            None => (name, ""),
        };
        let states = &self.table.states;
        let block = *find(&self.table.by_name, block)?;
        let variants = self.table.variants(usize::from(block))?;
        let after = variants.partition_point(|&id| variant_key(states, id) <= variant);
        let id = *variants.get(after.checked_sub(1)?)?;
        (variant_key(states, id) == variant).then_some(id)
    }

    pub fn state_count(&self) -> usize {
        self.table.states.len()
    }

    pub fn block_count(&self) -> usize {
        self.table.blocks.len()
    }
}

/// Writes `a=1,b=2` for the properties to `out`, in place of what it held.
fn write_variant_key(out: &mut String, properties: &RawProperties<'_>) {
    out.clear();
    for (i, (name, value)) in properties.0.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(name);
        out.push('=');
        out.push_str(value);
    }
}

fn classify_render_class(short_name: &str) -> BlockRenderClass {
    if matches!(short_name, "air" | "cave_air" | "void_air") {
        return BlockRenderClass::Air;
    }
    if matches!(short_name, "water" | "lava" | "bubble_column") {
        return BlockRenderClass::Liquid;
    }
    if matches!(
        short_name,
        "ice" | "frosted_ice" | "slime_block" | "honey_block" | "nether_portal" | "tinted_glass"
    ) || short_name.ends_with("_stained_glass")
        || short_name.ends_with("_stained_glass_pane")
    {
        return BlockRenderClass::Translucent;
    }
    // Full cubes that stop light in the real client (oracle run 52352274960), whatever their names
    // end with.
    if matches!(
        short_name,
        "jack_o_lantern" | "muddy_mangrove_roots" | "sea_lantern"
    ) {
        return BlockRenderClass::Opaque;
    }
    if short_name.starts_with("potted_")
        || [
            "_leaves",
            "_sapling",
            "_door",
            "_trapdoor",
            "_bars",
            "_rail",
            "_torch",
            "_lantern",
            "_flower",
            "_tulip",
            "_mushroom",
            "_coral",
            "_coral_fan",
            "_vine",
            "_vines",
            "_vines_plant",
            "_bush",
            "_fern",
            "_grass",
            "_roots",
            "_sprouts",
            "_blossom",
            "_carpet",
            "_copper_grate",
            "_amethyst_bud",
        ]
        .iter()
        .any(|suffix| short_name.ends_with(suffix))
        || matches!(
            short_name,
            "glass"
                | "glass_pane"
                | "iron_bars"
                | "vine"
                | "ladder"
                | "cobweb"
                | "sugar_cane"
                | "cactus"
                | "rail"
                | "torch"
                | "soul_torch"
                | "redstone_torch"
                | "redstone_wire"
                | "tripwire"
                | "fire"
                | "soul_fire"
                | "lily_pad"
                | "wheat"
                | "carrots"
                | "potatoes"
                | "beetroots"
                | "nether_wart"
                | "sweet_berry_bush"
                | "glow_lichen"
                | "sculk_vein"
                | "tall_grass"
                | "short_grass"
                | "fern"
                | "large_fern"
                | "dead_bush"
                | "dandelion"
                | "poppy"
                | "blue_orchid"
                | "allium"
                | "azure_bluet"
                | "oxeye_daisy"
                | "cornflower"
                | "lily_of_the_valley"
                | "wither_rose"
                | "sunflower"
                | "lilac"
                | "rose_bush"
                | "peony"
                | "spawner"
                | "trial_spawner"
                | "vault"
                | "chain"
                | "iron_chain"
                | "barrier"
                | "light"
                | "scaffolding"
                | "bamboo"
                | "bamboo_sapling"
                | "seagrass"
                | "tall_seagrass"
                | "kelp"
                | "kelp_plant"
                | "beacon"
                | "end_rod"
                | "amethyst_cluster"
                | "pointed_dripstone"
                | "big_dripleaf"
                | "small_dripleaf"
                | "mangrove_propagule"
                | "chorus_plant"
                | "chorus_flower"
                | "copper_grate"
        )
    {
        return BlockRenderClass::Cutout;
    }
    BlockRenderClass::Opaque
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemEntry {
    pub name: String,
    pub short_name: String,
    pub max_stack_size: i32,
    pub max_damage: i32,
    pub is_food: bool,
    pub is_equippable: bool,
    pub is_damageable: bool,
    pub tool: Option<Tool>,
    pub components: serde_json::Map<String, serde_json::Value>,
}

impl ItemEntry {
    /// Whether the report describes the item form of a block. The generated item report
    /// names most of those translations `block.minecraft.*`; wheat shows why the registry-name
    /// match alone is not enough, because its crop block is also `minecraft:wheat` while
    /// the item translation is `item.minecraft.wheat`. Nether wart and resin clumps are
    /// pinned exceptions with item translations that place their same-named blocks, and
    /// [`placed_block_name`] knows the items that place a block of another name.
    pub fn is_block_item(&self) -> bool {
        matches!(self.short_name.as_str(), "nether_wart" | "resin_clump")
            || placed_block_name(&self.short_name) != self.short_name
            || self
                .components
                .get("minecraft:item_name")
                .and_then(|name| name.get("translate"))
                .and_then(serde_json::Value::as_str)
                .is_some_and(|key| key.starts_with("block.minecraft."))
    }
}

/// The items and their components. A clone shares the table.
#[derive(Debug, Clone, Default)]
pub struct ItemRegistry {
    table: Arc<ItemTable>,
}

#[derive(Debug, Clone, Default)]
struct ItemTable {
    items: Vec<ItemEntry>,
    by_name: FxHashMap<String, u16>,
}

#[derive(Deserialize)]
struct RawItem {
    #[serde(default)]
    components: serde_json::Value,
}

fn components_map(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => map,
        serde_json::Value::Array(list) => list
            .into_iter()
            .filter_map(|entry| {
                let kind = entry.get("type")?.as_str()?.to_string();
                let value = entry.get("value").cloned()?;
                Some((kind, value))
            })
            .collect(),
        _ => serde_json::Map::new(),
    }
}

fn component_i64(
    components: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Option<i64> {
    components.get(key)?.as_i64()
}

impl ItemRegistry {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Reads `items.json` and, when `registries.json` sits next to it, puts
    /// the items in network id order. Without it the order is alphabetical.
    /// Two registries of the same unchanged files share their table.
    pub fn from_file(path: &Path) -> Result<Self, RegistryError> {
        static TABLES: SharedTables<ItemTable> = SharedTables::new();
        let registries = path.with_file_name("registries.json");
        let table = if registries.is_file() {
            TABLES.get(&[path, &registries], || {
                let items = ItemTable::from_report(&read_report_bytes(path)?)?;
                let names = ReportNames::from_file(&registries, &[REGISTRY_ITEM])?;
                Ok(match names.first() {
                    Some(order) if !order.is_empty() => items.in_network_order(order),
                    _ => items,
                })
            })
        } else {
            TABLES.get(&[path], || {
                ItemTable::from_report(&read_report_bytes(path)?)
            })
        };
        table.map(|table| Self { table })
    }

    pub fn in_network_order(self, order: &ReportNames) -> Self {
        Self {
            table: Arc::new(Arc::unwrap_or_clone(self.table).in_network_order(order)),
        }
    }

    pub fn from_items_report(bytes: &[u8]) -> Result<Self, RegistryError> {
        let table = Arc::new(ItemTable::from_report(bytes)?);
        Ok(Self { table })
    }

    /// Builds a registry from `(name, max stack size, components)` in network id order.
    pub fn from_listing(
        listing: impl IntoIterator<Item = (String, i32, serde_json::Map<String, serde_json::Value>)>,
    ) -> Self {
        let mut items = Vec::new();
        let mut by_name = FxHashMap::default();
        for (name, max_stack_size, components) in listing {
            by_name.insert(name.clone(), items.len() as u16);
            items.push(ItemEntry {
                short_name: strip_minecraft_prefix(&name).to_string(),
                name,
                max_stack_size,
                max_damage: component_i64(&components, "minecraft:max_damage")
                    .and_then(|v| i32::try_from(v).ok())
                    .unwrap_or(0),
                is_food: false,
                is_equippable: components.contains_key("minecraft:equippable"),
                is_damageable: components.contains_key("minecraft:max_damage"),
                tool: None,
                components,
            });
        }
        Self {
            table: Arc::new(ItemTable { items, by_name }),
        }
    }

    pub fn item(&self, index: u16) -> Option<&ItemEntry> {
        self.table.items.get(usize::from(index))
    }

    pub fn name(&self, index: u16) -> Option<&str> {
        self.item(index).map(|i| i.name.as_str())
    }

    pub fn index(&self, name: &str) -> Option<u16> {
        find(&self.table.by_name, name).copied()
    }

    pub fn by_name(&self, name: &str) -> Option<&ItemEntry> {
        self.item(self.index(name)?)
    }

    pub fn item_count(&self) -> usize {
        self.table.items.len()
    }

    /// The item an item leaves behind when it is used up in a recipe (a
    /// bucket for milk, a bowl for stew), from its `use_remainder` component.
    pub fn use_remainder(&self, index: u16) -> Option<u16> {
        let name = self
            .item(index)?
            .components
            .get("minecraft:use_remainder")?
            .get("id")?
            .as_str()?;
        self.index(name)
    }
}

impl ItemTable {
    fn in_network_order(self, order: &ReportNames) -> Self {
        let mut slots: Vec<Option<ItemEntry>> = self.items.into_iter().map(Some).collect();
        let mut items = Vec::with_capacity(slots.len());
        for name in order.names.iter().flatten() {
            if let Some(slot) = self.by_name.get(name.as_ref())
                && let Some(entry) = slots[usize::from(*slot)].take()
            {
                items.push(entry);
            }
        }
        items.extend(slots.into_iter().flatten());
        let by_name = items
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.name.clone(), index as u16))
            .collect();
        Self { items, by_name }
    }

    fn from_report(bytes: &[u8]) -> Result<Self, RegistryError> {
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(RegistryError::FileTooLarge(bytes.len() as u64));
        }
        let raw: BTreeMap<String, RawItem> = serde_json::from_slice(bytes)?;
        if raw.len() > MAX_ITEMS {
            return Err(RegistryError::TooManyItems(raw.len()));
        }

        let mut items = Vec::with_capacity(raw.len());
        let mut by_name = FxHashMap::default();
        for (name, raw_item) in raw {
            let components = components_map(raw_item.components);
            let max_stack_size = component_i64(&components, "minecraft:max_stack_size")
                .map(|v| v.clamp(1, 99) as i32)
                .unwrap_or(64);
            let max_damage = component_i64(&components, "minecraft:max_damage")
                .map(|v| v.clamp(0, i64::from(i32::MAX)) as i32)
                .unwrap_or(0);
            by_name.insert(name.clone(), items.len() as u16);
            items.push(ItemEntry {
                short_name: strip_minecraft_prefix(&name).to_string(),
                name,
                max_stack_size,
                max_damage,
                is_food: components.contains_key("minecraft:consumable")
                    || components.contains_key("minecraft:food"),
                is_equippable: components.contains_key("minecraft:equippable"),
                is_damageable: components.contains_key("minecraft:max_damage"),
                tool: components.get("minecraft:tool").map(Tool::from_component),
                components,
            });
        }
        Ok(Self { items, by_name })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EntityTypeEntry {
    pub name: String,
    pub short_name: String,
    pub id: u32,
    pub width: Option<f32>,
    pub height: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct EntityTypeRegistry {
    types: Vec<Option<EntityTypeEntry>>,
    by_name: FxHashMap<String, u32>,
}

#[derive(Deserialize, Default)]
struct RawRegistrySection {
    #[serde(default)]
    entries: BTreeMap<String, RawEntityType>,
}

#[derive(Deserialize)]
struct RawEntityType {
    protocol_id: u32,
    #[serde(default)]
    width: Option<f32>,
    #[serde(default)]
    height: Option<f32>,
}

#[derive(Deserialize)]
struct RawRegistries {
    #[serde(default, rename = "minecraft:entity_type")]
    entity_type: RawRegistrySection,
}

impl EntityTypeRegistry {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_file(path: &Path) -> Result<Self, RegistryError> {
        Self::from_registries_report(&read_report_bytes(path)?)
    }

    pub fn from_registries_report(bytes: &[u8]) -> Result<Self, RegistryError> {
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(RegistryError::FileTooLarge(bytes.len() as u64));
        }
        let raw: RawRegistries = serde_json::from_slice(bytes)?;
        let entries = raw.entity_type.entries;
        if entries.len() > MAX_ENTITY_TYPES {
            return Err(RegistryError::TooManyEntityTypes(entries.len()));
        }

        let mut max_id = 0u32;
        let mut any = false;
        for entry in entries.values() {
            if entry.protocol_id >= MAX_ENTITY_TYPE_ID {
                return Err(RegistryError::EntityTypeIdOutOfRange(entry.protocol_id));
            }
            max_id = max_id.max(entry.protocol_id);
            any = true;
        }

        let mut types = if any {
            vec![None; max_id as usize + 1]
        } else {
            Vec::new()
        };
        let mut by_name = FxHashMap::default();
        for (name, raw) in entries {
            let slot = &mut types[raw.protocol_id as usize];
            if slot.is_some() {
                return Err(RegistryError::DuplicateEntityType(raw.protocol_id));
            }
            by_name.insert(name.clone(), raw.protocol_id);
            *slot = Some(EntityTypeEntry {
                short_name: strip_minecraft_prefix(&name).to_string(),
                name,
                id: raw.protocol_id,
                width: raw.width,
                height: raw.height,
            });
        }
        Ok(Self { types, by_name })
    }

    pub fn entity_type(&self, id: u32) -> Option<&EntityTypeEntry> {
        self.types.get(id as usize)?.as_ref()
    }

    pub fn name(&self, id: u32) -> Option<&str> {
        self.entity_type(id).map(|e| e.name.as_str())
    }

    pub fn short_name(&self, id: u32) -> Option<&str> {
        self.entity_type(id).map(|e| e.short_name.as_str())
    }

    pub fn size(&self, id: u32) -> Option<(f32, f32)> {
        let entry = self.entity_type(id)?;
        Some((entry.width?, entry.height?))
    }

    pub fn id(&self, name: &str) -> Option<u32> {
        find(&self.by_name, name).copied()
    }

    pub fn by_name(&self, name: &str) -> Option<&EntityTypeEntry> {
        self.entity_type(self.id(name)?)
    }

    pub fn entity_type_count(&self) -> usize {
        self.types.len()
    }
}

#[derive(Debug, Clone, Default)]
pub struct SoundEventRegistry {
    names: Vec<Option<Box<str>>>,
}

#[derive(Deserialize, Default)]
struct RawSoundEventSection {
    #[serde(default)]
    entries: BTreeMap<String, RawSoundEvent>,
}

#[derive(Deserialize)]
struct RawSoundEvent {
    protocol_id: u32,
}

#[derive(Deserialize)]
struct RawSoundRegistries {
    #[serde(default, rename = "minecraft:sound_event")]
    sound_event: RawSoundEventSection,
}

impl SoundEventRegistry {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_file(path: &Path) -> Result<Self, RegistryError> {
        Self::from_registries_report(&read_report_bytes(path)?)
    }

    pub fn from_registries_report(bytes: &[u8]) -> Result<Self, RegistryError> {
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(RegistryError::FileTooLarge(bytes.len() as u64));
        }
        let raw: RawSoundRegistries = serde_json::from_slice(bytes)?;
        let entries = raw.sound_event.entries;
        if entries.len() > MAX_SOUND_EVENTS {
            return Err(RegistryError::TooManySoundEvents(entries.len()));
        }

        let mut max_id = 0u32;
        let mut any = false;
        for entry in entries.values() {
            if entry.protocol_id >= MAX_SOUND_EVENT_ID {
                return Err(RegistryError::SoundEventIdOutOfRange(entry.protocol_id));
            }
            max_id = max_id.max(entry.protocol_id);
            any = true;
        }

        let mut names = if any {
            vec![None; max_id as usize + 1]
        } else {
            Vec::new()
        };
        for (name, raw) in entries {
            let slot = &mut names[raw.protocol_id as usize];
            if slot.is_some() {
                return Err(RegistryError::DuplicateSoundEvent(raw.protocol_id));
            }
            *slot = Some(name.into_boxed_str());
        }
        Ok(Self { names })
    }

    pub fn name(&self, id: i32) -> Option<&str> {
        let index = usize::try_from(id).ok()?;
        self.names.get(index)?.as_deref()
    }

    pub fn sound_event_count(&self) -> usize {
        self.names.len()
    }
}

/// Names by network id of built-in registries the server never sends, read
/// from the player's own `registries.json`.
#[derive(Debug, Clone, Default)]
pub struct ReportNames {
    names: Vec<Option<Box<str>>>,
}

#[derive(Deserialize, Default)]
struct RawNamesSection {
    #[serde(default)]
    entries: BTreeMap<String, RawSoundEvent>,
}

/// Reads these registries of a report and skips the others.
struct NamesOf<'r>(&'r [&'r str]);

impl<'de> Visitor<'de> for NamesOf<'_> {
    type Value = BTreeMap<String, RawNamesSection>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a map of registries")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut sections = BTreeMap::new();
        while let Some(name) = map.next_key::<String>()? {
            if self.0.contains(&name.as_str()) {
                sections.insert(name, map.next_value::<RawNamesSection>()?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(sections)
    }
}

impl ReportNames {
    pub fn from_file(path: &Path, registries: &[&str]) -> Result<Vec<Self>, RegistryError> {
        Self::from_registries_report(&read_report_bytes(path)?, registries)
    }

    pub fn from_registries_report(
        bytes: &[u8],
        registries: &[&str],
    ) -> Result<Vec<Self>, RegistryError> {
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(RegistryError::FileTooLarge(bytes.len() as u64));
        }
        let mut report = serde_json::Deserializer::from_slice(bytes);
        let mut raw = Deserializer::deserialize_map(&mut report, NamesOf(registries))?;
        report.end()?;
        registries
            .iter()
            .map(|registry| {
                let entries = raw.remove(*registry).unwrap_or_default().entries;
                if entries.len() > MAX_REGISTRY_ENTRIES {
                    return Err(RegistryError::TooManyEntries(entries.len()));
                }
                let mut names = vec![None; entries.len()];
                for (name, entry) in entries {
                    let slot = usize::try_from(entry.protocol_id)
                        .ok()
                        .and_then(|id| names.get_mut(id))
                        .ok_or(RegistryError::ProtocolIdOutOfRange(entry.protocol_id))?;
                    *slot = Some(name.into_boxed_str());
                }
                Ok(Self { names })
            })
            .collect()
    }

    pub fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            names: names.into_iter().map(|name| Some(name.into())).collect(),
        }
    }

    pub fn name(&self, id: i32) -> Option<&str> {
        let index = usize::try_from(id).ok()?;
        self.names.get(index)?.as_deref()
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
struct RegistryOrder {
    names: Vec<Box<str>>,
    by_name: FxHashMap<Box<str>, u32>,
}

#[derive(Debug, Clone, Default)]
pub struct RegistryLookups {
    songs: Vec<JukeboxSong>,
    /// By instrument registry id; `None` where the server sent no data.
    instruments: Vec<Option<Instrument>>,
    orders: FxHashMap<String, RegistryOrder>,
    /// The names of the entity types once more: they are asked for all entities in every frame.
    entity_types: Vec<Box<str>>,
    tags: FxHashMap<String, FxHashMap<String, Box<[i32]>>>,
    /// Highest level of each enchantment, by registry id, from the server's registry data.
    enchantment_max_levels: Vec<i32>,
    /// The name of each enchantment as a text, by registry id; `None` where the server sent no data.
    enchantment_names: Vec<Option<Nbt>>,
    /// What each enchantment adds to its wearer's attributes, by registry id.
    enchantment_attributes: Vec<Box<[EnchantmentAttribute]>>,
    /// What an anvil needs to know of each enchantment, by registry id.
    enchantment_rules: Vec<EnchantmentRule>,
    /// By biome registry id; `None` where the server sent no data.
    biomes: Vec<Option<BiomeInfo>>,
    /// By dimension type registry id.
    dimension_types: Vec<Attributes>,
    /// By dialog registry id; `None` where the server sent no data.
    dialogs: Vec<Option<Nbt>>,
    /// By painting variant registry id.
    paintings: Vec<Painting>,
}

const REGISTRY_BIOME: &str = "minecraft:worldgen/biome";
pub const REGISTRY_DIALOG: &str = "minecraft:dialog";

pub const REGISTRY_JUKEBOX_SONG: &str = "minecraft:jukebox_song";

/// A jukebox song from the server's registry: the sound it plays and the title shown.
#[derive(Debug, Clone, PartialEq)]
pub struct JukeboxSong {
    pub sound_event: String,
    pub description: Nbt,
}

fn jukebox_song(data: &Nbt) -> Option<JukeboxSong> {
    let sound = data.get("sound_event")?;
    let sound_event = match sound {
        Nbt::String(name) => name.as_str(),
        other => other.get("sound_id")?.as_str()?,
    };
    Some(JukeboxSong {
        sound_event: strip_minecraft_prefix(sound_event).to_string(),
        description: data.get("description")?.clone(),
    })
}

/// What an enchantment costs in an anvil, and what it goes on and not together with (Minecraft
/// Wiki, "Enchantment definition").
#[derive(Debug, Clone, Default)]
struct EnchantmentRule {
    anvil_cost: i32,
    supported_items: Members,
    exclusive_set: Members,
}

impl EnchantmentRule {
    fn read(data: &Nbt) -> Self {
        let members = |key: &str| data.get(key).map(Members::read).unwrap_or_default();
        Self {
            anvil_cost: data.get("anvil_cost").and_then(whole).unwrap_or(0),
            supported_items: members("supported_items"),
            exclusive_set: members("exclusive_set"),
        }
    }
}

/// Entries of a registry as data files name them: a tag, or names.
#[derive(Debug, Clone)]
enum Members {
    Tag(Box<str>),
    Names(Box<[Box<str>]>),
}

impl Default for Members {
    fn default() -> Self {
        Self::Names(Box::default())
    }
}

impl Members {
    fn read(value: &Nbt) -> Self {
        let name = |value: &Nbt| {
            let name = value.as_str()?;
            Some(if name.contains(':') {
                name.into()
            } else {
                format!("minecraft:{name}").into()
            })
        };
        match value {
            Nbt::String(text) => match text.strip_prefix('#') {
                Some(tag) if tag.contains(':') => Self::Tag(tag.into()),
                Some(tag) => Self::Tag(format!("minecraft:{tag}").into()),
                None => Self::Names(name(value).into_iter().collect()),
            },
            Nbt::List(list) => Self::Names(list.iter().filter_map(name).collect()),
            _ => Self::default(),
        }
    }
}

fn whole(value: &Nbt) -> Option<i32> {
    match value {
        Nbt::Int(v) => Some(*v),
        Nbt::Byte(v) => Some(i32::from(*v)),
        Nbt::Short(v) => Some(i32::from(*v)),
        _ => None,
    }
}

const REGISTRY_INSTRUMENT: &str = "minecraft:instrument";

/// What a goat horn plays, from the server's registry, and how many blocks away it is heard.
#[derive(Debug, Clone, PartialEq)]
pub struct Instrument {
    pub sound_event: String,
    pub range: f32,
}

fn instrument(data: &Nbt) -> Option<Instrument> {
    let sound = data.get("sound_event")?;
    let sound_event = match sound {
        Nbt::String(name) => name.as_str(),
        other => other.get("sound_id")?.as_str()?,
    };
    let range = match data.get("range")? {
        Nbt::Float(range) => *range,
        Nbt::Double(range) => *range as f32,
        Nbt::Int(range) => *range as f32,
        _ => return None,
    };
    Some(Instrument {
        sound_event: strip_minecraft_prefix(sound_event).to_string(),
        range,
    })
}

/// One entry of an enchantment's `minecraft:attributes` effect.
#[derive(Debug, Clone, PartialEq)]
pub struct EnchantmentAttribute {
    /// With its namespace.
    pub attribute: String,
    /// 0 adds the amount, 1 and 2 multiply.
    pub operation: i32,
    /// The equipment slot groups the enchantment works in (`mainhand`, `armor`, ...).
    pub slots: Box<[String]>,
    amount: LevelValue,
}

impl EnchantmentAttribute {
    pub fn amount(&self, level: i32) -> f32 {
        self.amount.at(level)
    }
}

/// A value that depends on the level (Minecraft Wiki, "Enchantment definition", level-based
/// values).
#[derive(Debug, Clone, PartialEq)]
enum LevelValue {
    Constant(f32),
    Linear {
        base: f32,
        more: f32,
    },
    Squared {
        added: f32,
    },
    Clamped {
        value: Box<Self>,
        low: f32,
        high: f32,
    },
    Fraction {
        top: Box<Self>,
        bottom: Box<Self>,
    },
    Exponent {
        base: Box<Self>,
        power: Box<Self>,
    },
    Lookup {
        values: Box<[f32]>,
        otherwise: Box<Self>,
    },
}

impl LevelValue {
    const MAX_DEPTH: u32 = 8;

    fn read(value: &Nbt, depth: u32) -> Option<Self> {
        if depth > Self::MAX_DEPTH {
            return None;
        }
        if let Some(constant) = float(value) {
            return Some(Self::Constant(constant));
        }
        let number = |key: &str| float(value.get(key)?);
        let inner = |key: &str| Some(Box::new(Self::read(value.get(key)?, depth + 1)?));
        Some(match strip_minecraft_prefix(value.get("type")?.as_str()?) {
            "linear" => Self::Linear {
                base: number("base")?,
                more: number("per_level_above_first")?,
            },
            "levels_squared" => Self::Squared {
                added: number("added")?,
            },
            "clamped" => Self::Clamped {
                value: inner("value")?,
                low: number("min")?,
                high: number("max")?,
            },
            "fraction" => Self::Fraction {
                top: inner("numerator")?,
                bottom: inner("denominator")?,
            },
            "exponent" => Self::Exponent {
                base: inner("base")?,
                power: inner("power")?,
            },
            "lookup" => Self::Lookup {
                values: match value.get("values")? {
                    Nbt::List(list) => list.iter().filter_map(float).collect(),
                    _ => return None,
                },
                otherwise: inner("fallback")?,
            },
            _ => return None,
        })
    }

    fn at(&self, level: i32) -> f32 {
        match self {
            Self::Constant(value) => *value,
            Self::Linear { base, more } => base + more * level.saturating_sub(1) as f32,
            Self::Squared { added } => level.saturating_mul(level) as f32 + added,
            Self::Clamped { value, low, high } => value.at(level).min(*high).max(*low),
            Self::Fraction { top, bottom } => match bottom.at(level) {
                0.0 => 0.0,
                bottom => top.at(level) / bottom,
            },
            Self::Exponent { base, power } => base.at(level).powf(power.at(level)),
            Self::Lookup { values, otherwise } => usize::try_from(level.saturating_sub(1))
                .ok()
                .and_then(|index| values.get(index).copied())
                .unwrap_or_else(|| otherwise.at(level)),
        }
    }
}

fn float(value: &Nbt) -> Option<f32> {
    Some(match value {
        Nbt::Byte(v) => f32::from(*v),
        Nbt::Short(v) => f32::from(*v),
        Nbt::Int(v) => *v as f32,
        Nbt::Long(v) => *v as f32,
        Nbt::Float(v) => *v,
        Nbt::Double(v) => *v as f32,
        _ => return None,
    })
}

fn enchantment_attributes_of(data: &Nbt) -> Box<[EnchantmentAttribute]> {
    let slots: Box<[String]> = match data.get("slots") {
        Some(Nbt::List(list)) => list
            .iter()
            .filter_map(|slot| slot.as_str().map(str::to_owned))
            .collect(),
        Some(Nbt::String(slot)) => Box::new([slot.clone()]),
        _ => Box::default(),
    };
    let effects = data.get("effects");
    let Some(Nbt::List(list)) = effects.and_then(|e| e.get("minecraft:attributes")) else {
        return Box::default();
    };
    list.iter()
        .filter_map(|entry| {
            let attribute = entry.get("attribute")?.as_str()?;
            Some(EnchantmentAttribute {
                attribute: if attribute.contains(':') {
                    attribute.to_owned()
                } else {
                    format!("minecraft:{attribute}")
                },
                operation: match entry.get("operation")?.as_str()? {
                    "add_multiplied_base" => 1,
                    "add_multiplied_total" => 2,
                    _ => 0,
                },
                slots: slots.clone(),
                amount: LevelValue::read(entry.get("amount")?, 0)?,
            })
        })
        .collect()
}

impl RegistryLookups {
    /// What the server said about the biome with registry id `id`.
    pub fn biome_info(&self, id: i32) -> Option<&BiomeInfo> {
        self.biomes.get(usize::try_from(id).ok()?)?.as_ref()
    }

    pub fn dimension_attributes(&self, id: i32) -> Option<&Attributes> {
        self.dimension_types.get(usize::try_from(id).ok()?)
    }

    /// The dialog with registry id `id`, as the server sent it.
    pub fn dialog(&self, id: i32) -> Option<&Nbt> {
        self.dialogs.get(usize::try_from(id).ok()?)?.as_ref()
    }

    /// The song with registry id `id`, `None` for an unknown id.
    pub fn jukebox_song(&self, id: i32) -> Option<&JukeboxSong> {
        self.songs.get(usize::try_from(id).ok()?)
    }

    /// The horn sound with registry id `id`.
    pub fn instrument(&self, id: i32) -> Option<&Instrument> {
        self.instruments.get(usize::try_from(id).ok()?)?.as_ref()
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_session(session: &ConfiguredSession) -> Result<Self, RegistryError> {
        Self::from_registries(&session.registries, &session.tags)
    }

    pub fn from_registries(
        registries: &[Registry],
        tags: &[RegistryTags],
    ) -> Result<Self, RegistryError> {
        if registries.len() > MAX_REGISTRIES {
            return Err(RegistryError::TooManyRegistries(registries.len()));
        }
        let mut orders = FxHashMap::default();
        let mut entity_types = Vec::new();
        let mut songs = Vec::new();
        let mut instruments = Vec::new();
        let mut enchantment_max_levels = Vec::new();
        let mut enchantment_names = Vec::new();
        let mut enchantment_attributes = Vec::new();
        let mut enchantment_rules = Vec::new();
        let mut biomes = Vec::new();
        let mut dimension_types = Vec::new();
        let mut dialogs = Vec::new();
        let mut paintings = Vec::new();
        for registry in registries {
            if registry.id == "minecraft:enchantment" {
                for entry in &registry.entries {
                    let max = entry
                        .data
                        .as_ref()
                        .and_then(|data| data.get("max_level"))
                        .and_then(whole);
                    enchantment_max_levels.push(max.unwrap_or(1));
                    let name = entry.data.as_ref().and_then(|data| data.get("description"));
                    enchantment_names.push(name.cloned());
                    let rule = entry.data.as_ref().map(EnchantmentRule::read);
                    enchantment_rules.push(rule.unwrap_or_default());
                    let attributes = entry.data.as_ref().map(enchantment_attributes_of);
                    enchantment_attributes.push(attributes.unwrap_or_default());
                }
            }
            if registry.entries.len() > MAX_REGISTRY_ENTRIES {
                return Err(RegistryError::TooManyEntries(registry.entries.len()));
            }
            if registry.id == REGISTRY_BIOME {
                biomes = registry
                    .entries
                    .iter()
                    .map(|entry| entry.data.as_ref().and_then(environment::biome_info))
                    .collect();
            }
            if registry.id == "minecraft:dimension_type" {
                dimension_types = registry
                    .entries
                    .iter()
                    .map(|entry| {
                        entry
                            .data
                            .as_ref()
                            .map(environment::attributes)
                            .unwrap_or_default()
                    })
                    .collect();
            }
            if registry.id == PAINTING_VARIANTS {
                paintings = registry.entries.iter().map(Painting::of_entry).collect();
            }
            if registry.id == REGISTRY_DIALOG {
                dialogs = registry
                    .entries
                    .iter()
                    .map(|entry| entry.data.clone())
                    .collect();
            }
            if registry.id == REGISTRY_INSTRUMENT {
                instruments = registry
                    .entries
                    .iter()
                    .map(|entry| entry.data.as_ref().and_then(instrument))
                    .collect();
            }
            if registry.id == REGISTRY_JUKEBOX_SONG {
                for entry in &registry.entries {
                    songs.push(
                        entry
                            .data
                            .as_ref()
                            .and_then(jukebox_song)
                            .unwrap_or(JukeboxSong {
                                sound_event: String::new(),
                                description: Nbt::String(String::new()),
                            }),
                    );
                }
            }
            let mut order = RegistryOrder {
                names: Vec::with_capacity(registry.entries.len()),
                by_name: FxHashMap::default(),
            };
            for entry in &registry.entries {
                let id = order.names.len() as u32;
                order.by_name.insert(entry.id.as_str().into(), id);
                order.names.push(entry.id.as_str().into());
            }
            if registry.id == REGISTRY_ENTITY_TYPE {
                entity_types.clone_from(&order.names);
            }
            orders.insert(registry.id.clone(), order);
        }
        if tags.len() > MAX_REGISTRIES {
            return Err(RegistryError::TooManyRegistries(tags.len()));
        }
        let mut tag_map: FxHashMap<String, FxHashMap<String, Box<[i32]>>> = FxHashMap::default();
        for registry in tags {
            if registry.tags.len() > MAX_REGISTRY_ENTRIES {
                return Err(RegistryError::TooManyTags(registry.tags.len()));
            }
            let mut sets = FxHashMap::default();
            for tag in &registry.tags {
                if tag.entries.len() > MAX_TAG_ENTRIES {
                    return Err(RegistryError::TooManyEntries(tag.entries.len()));
                }
                sets.insert(tag.name.clone(), tag.entries.as_slice().into());
            }
            tag_map.insert(registry.registry.clone(), sets);
        }
        Ok(Self {
            songs,
            instruments,
            orders,
            entity_types,
            tags: tag_map,
            enchantment_max_levels,
            enchantment_names,
            enchantment_attributes,
            enchantment_rules,
            biomes,
            dimension_types,
            dialogs,
            paintings,
        })
    }

    /// The dev shot harness gives a hosted world the paintings with it.
    pub fn set_paintings(&mut self, entries: &[RegistryEntry]) {
        let names: Vec<String> = entries.iter().map(|entry| entry.id.clone()).collect();
        self.set_names(PAINTING_VARIANTS, &names);
        self.paintings = entries.iter().map(Painting::of_entry).collect();
    }

    /// The biomes alone, for the worlds of the threads that build meshes.
    pub fn only_biomes(&self) -> Self {
        let biomes = self.orders.get_key_value(REGISTRY_BIOME);
        Self {
            orders: biomes
                .map(|(id, order)| (id.clone(), order.clone()))
                .into_iter()
                .collect(),
            biomes: self.biomes.clone(),
            ..Self::default()
        }
    }

    /// The dev shot harness gives a hosted world the biomes of a scene's own data pack. One the
    /// server has already is described anew, the others come after them.
    pub fn put_biomes(&mut self, entries: &[RegistryEntry]) {
        let order = self.orders.entry(REGISTRY_BIOME.into()).or_default();
        self.biomes.resize(order.names.len(), None);
        for entry in entries {
            let info = entry.data.as_ref().and_then(environment::biome_info);
            match order.by_name.get(entry.id.as_str()) {
                Some(&id) => self.biomes[id as usize] = info,
                None => {
                    let id = order.names.len() as u32;
                    order.by_name.insert(entry.id.as_str().into(), id);
                    order.names.push(entry.id.as_str().into());
                    self.biomes.push(info);
                }
            }
        }
    }

    pub fn painting(&self, variant: i32) -> Option<&Painting> {
        self.paintings.get(usize::try_from(variant).ok()?)
    }

    /// Replaces the names of one registry, in id order. The dev shot harness uses it to give a
    /// hosted world the whole entity type list, which the small integrated server does not send.
    pub fn set_names(&mut self, registry: &str, names: &[String]) {
        let order = RegistryOrder {
            names: names.iter().map(|n| n.as_str().into()).collect(),
            by_name: names
                .iter()
                .enumerate()
                .map(|(id, n)| (n.as_str().into(), id as u32))
                .collect(),
        };
        if registry == REGISTRY_ENTITY_TYPE {
            self.entity_types.clone_from(&order.names);
        }
        self.orders.insert(registry.to_string(), order);
    }

    /// Update Tags during play: the tags of each registry in it replace the ones it had.
    pub fn update_tags(&mut self, registries: &[RegistryTags]) {
        for registry in registries.iter().take(MAX_REGISTRIES) {
            // A registry nobody has heard of would only be kept forever.
            if !self.tags.contains_key(&registry.registry)
                && !self.orders.contains_key(&registry.registry)
            {
                continue;
            }
            let sets = registry
                .tags
                .iter()
                .take(MAX_REGISTRY_ENTRIES)
                .filter(|tag| tag.entries.len() <= MAX_TAG_ENTRIES)
                .map(|tag| (tag.name.clone(), tag.entries.as_slice().into()))
                .collect();
            self.tags.insert(registry.registry.clone(), sets);
        }
    }

    /// The one song the dev shot harness plays; the small integrated server sends none.
    pub fn set_song(&mut self, song: JukeboxSong) {
        self.songs = vec![song];
    }

    /// Sets the contents of one tag (registry ids, in the tag's order). The dev shot harness
    /// uses it to give a hosted world the tags the small integrated server does not send.
    pub fn set_tag(&mut self, registry: &str, tag: &str, ids: &[i32]) {
        self.tags
            .entry(registry.to_string())
            .or_default()
            .insert(tag.to_string(), ids.into());
    }

    pub fn entries(&self, registry: &str) -> usize {
        self.orders.get(registry).map_or(0, |o| o.names.len())
    }

    pub fn name(&self, registry: &str, id: i32) -> Option<&str> {
        let index = usize::try_from(id).ok()?;
        self.orders
            .get(registry)?
            .names
            .get(index)
            .map(|n| n.as_ref())
    }

    pub fn id(&self, registry: &str, name: &str) -> Option<u32> {
        find(&self.orders.get(registry)?.by_name, name).copied()
    }

    /// What the enchantment with registry id `id` adds to attributes.
    pub fn enchantment_attributes(&self, id: i32) -> &[EnchantmentAttribute] {
        usize::try_from(id)
            .ok()
            .and_then(|id| self.enchantment_attributes.get(id))
            .map_or(&[], |list| list)
    }

    /// The name of enchantment `id` as the server's text, if it sent it.
    pub fn enchantment_text(&self, id: i32) -> Option<&Nbt> {
        self.enchantment_names
            .get(usize::try_from(id).ok()?)?
            .as_ref()
    }

    /// The highest level of enchantment `id`, if the server sent it.
    pub fn enchantment_max_level(&self, id: i32) -> Option<i32> {
        self.enchantment_max_levels
            .get(usize::try_from(id).ok()?)
            .copied()
    }

    fn enchantment_rule(&self, id: i32) -> Option<&EnchantmentRule> {
        self.enchantment_rules.get(usize::try_from(id).ok()?)
    }

    fn is_member(&self, registry: &str, members: &Members, id: i32) -> bool {
        match members {
            Members::Tag(tag) => self.tag(registry, tag).is_some_and(|ids| ids.contains(&id)),
            Members::Names(names) => self
                .name(registry, id)
                .is_some_and(|name| names.iter().any(|listed| &**listed == name)),
        }
    }

    /// Levels an anvil asks for one level of the enchantment.
    pub fn enchantment_anvil_cost(&self, id: i32) -> i32 {
        self.enchantment_rule(id).map_or(0, |rule| rule.anvil_cost)
    }

    /// Whether the enchantment goes on the item.
    pub fn enchantment_supports(&self, id: i32, item: i32) -> bool {
        self.enchantment_rule(id)
            .is_some_and(|rule| self.is_member("minecraft:item", &rule.supported_items, item))
    }

    /// Whether the two enchantments exclude each other.
    pub fn enchantments_exclude(&self, a: i32, b: i32) -> bool {
        let excludes = |a: i32, b: i32| {
            self.enchantment_rule(a)
                .is_some_and(|rule| self.is_member("minecraft:enchantment", &rule.exclusive_set, b))
        };
        excludes(a, b) || excludes(b, a)
    }

    pub fn item_name(&self, id: i32) -> Option<&str> {
        self.name(REGISTRY_ITEM, id)
    }

    pub fn block_name(&self, id: i32) -> Option<&str> {
        self.name(REGISTRY_BLOCK, id)
    }

    pub fn entity_type_name(&self, id: i32) -> Option<&str> {
        self.entity_types
            .get(usize::try_from(id).ok()?)
            .map(AsRef::as_ref)
    }

    pub fn item_id(&self, name: &str) -> Option<u32> {
        self.id(REGISTRY_ITEM, name)
    }

    pub fn block_id(&self, name: &str) -> Option<u32> {
        self.id(REGISTRY_BLOCK, name)
    }

    pub fn entity_type_id(&self, name: &str) -> Option<u32> {
        self.id(REGISTRY_ENTITY_TYPE, name)
    }

    pub fn tag(&self, registry: &str, name: &str) -> Option<&[i32]> {
        find(self.tags.get(registry)?, name).map(AsRef::as_ref)
    }

    /// Every tag of a registry with the ids it holds.
    pub fn tags(&self, registry: &str) -> impl Iterator<Item = (&str, &[i32])> {
        let sets = self.tags.get(registry).into_iter().flatten();
        sets.map(|(name, ids)| (name.as_str(), ids.as_ref()))
    }

    /// The names of the tags of `registry` that hold `id`, sorted.
    pub fn tags_of(&self, registry: &str, id: i32) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .tags
            .get(registry)
            .into_iter()
            .flatten()
            .filter(|(_, ids)| ids.contains(&id))
            .map(|(name, _)| name.as_str())
            .collect();
        names.sort_unstable();
        names
    }

    pub fn item_tag(&self, name: &str) -> Option<&[i32]> {
        self.tag(REGISTRY_ITEM, name)
    }

    pub fn block_tag(&self, name: &str) -> Option<&[i32]> {
        self.tag(REGISTRY_BLOCK, name)
    }

    pub fn entity_type_tag(&self, name: &str) -> Option<&[i32]> {
        self.tag(REGISTRY_ENTITY_TYPE, name)
    }

    pub fn item_in_tag(&self, name: &str, id: i32) -> bool {
        self.item_tag(name).is_some_and(|ids| ids.contains(&id))
    }

    pub fn block_in_tag(&self, name: &str, id: i32) -> bool {
        self.block_tag(name).is_some_and(|ids| ids.contains(&id))
    }

    pub fn entity_type_in_tag(&self, name: &str, id: i32) -> bool {
        self.entity_type_tag(name)
            .is_some_and(|ids| ids.contains(&id))
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::configuration::TagSet;

    use super::*;

    const SAMPLE_REPORT: &[u8] = br#"{
        "minecraft:air": {
            "states": [{"id": 0, "default": true}]
        },
        "minecraft:stone": {
            "states": [{"id": 1, "default": true}]
        },
        "minecraft:oak_stairs": {
            "states": [
                {"id": 10, "properties": {"waterlogged": "false", "facing": "north", "half": "bottom"}},
                {"id": 11, "default": true, "properties": {"half": "top", "facing": "east", "waterlogged": "true"}}
            ]
        },
        "minecraft:oak_leaves": {
            "states": [{"id": 20, "default": true}]
        },
        "minecraft:blue_stained_glass": {
            "states": [{"id": 21, "default": true}]
        },
        "minecraft:water": {
            "states": [{"id": 22, "default": true, "properties": {"level": "0"}}]
        }
    }"#;

    /// The threads that build meshes colour a biome of the server's own like everybody else.
    #[test]
    fn the_biomes_alone_keep_their_ids_and_their_looks() {
        let grey = serde_json::json!({
            "temperature": 0.0, "effects": {"foliage_color": "#a8aca8"}
        });
        let entry = |id: &str, data| RegistryEntry {
            id: id.into(),
            data,
        };
        let all = RegistryLookups::from_registries(
            &[
                Registry {
                    id: REGISTRY_BIOME.into(),
                    entries: vec![
                        entry("minecraft:plains", None),
                        entry("lobby:winter", Nbt::from_json(&grey)),
                    ],
                },
                Registry {
                    id: "minecraft:chat_type".into(),
                    entries: vec![entry("minecraft:chat", None)],
                },
            ],
            &[],
        )
        .unwrap();
        let biomes = all.only_biomes();
        assert_eq!(biomes.name(REGISTRY_BIOME, 1), Some("lobby:winter"));
        assert_eq!(biomes.biome_info(0), None);
        assert_eq!(biomes.biome_info(1), all.biome_info(1));
        let winter = biomes.biome_info(1).unwrap();
        assert_eq!(winter.look.foliage, Some([0xA8, 0xAC, 0xA8]));
        assert_eq!(biomes.name("minecraft:chat_type", 0), None);
    }

    #[test]
    fn a_full_cube_is_opaque_though_it_is_called_a_lantern_or_roots() {
        for name in ["jack_o_lantern", "muddy_mangrove_roots", "sea_lantern"] {
            assert_eq!(classify_render_class(name), BlockRenderClass::Opaque);
        }
        for name in ["soul_lantern", "mangrove_roots", "warped_roots"] {
            assert_eq!(
                classify_render_class(name),
                BlockRenderClass::Cutout,
                "{name}"
            );
        }
    }

    #[test]
    fn parses_blocks_report_and_sorts_variant_keys() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        assert_eq!(reg.block_count(), 6);
        assert_eq!(reg.state_count(), 23);

        assert!(reg.is_air(0));
        assert!(!reg.is_air(1));
        assert_eq!(reg.block_name(1), Some("minecraft:stone"));
        assert_eq!(reg.short_name(1), Some("stone"));
        assert_eq!(reg.default_state("minecraft:oak_stairs"), Some(11));
        assert_eq!(reg.default_state("oak_stairs"), Some(11));
        assert_eq!(reg.default_state("minecraft:missing"), None);

        let stair = reg.state(10).unwrap();
        assert_eq!(
            stair.variant_key.as_ref(),
            "facing=north,half=bottom,waterlogged=false"
        );
        let stair_def = reg.state(11).unwrap();
        assert_eq!(
            stair_def.variant_key.as_ref(),
            "facing=east,half=top,waterlogged=true"
        );
        assert_eq!(reg.state(1).unwrap().variant_key.as_ref(), "");

        assert_eq!(reg.render_class(0), BlockRenderClass::Air);
        assert_eq!(reg.render_class(1), BlockRenderClass::Opaque);
        assert_eq!(reg.render_class(20), BlockRenderClass::Cutout);
        assert_eq!(reg.render_class(21), BlockRenderClass::Translucent);
        assert_eq!(reg.render_class(22), BlockRenderClass::Liquid);
    }

    #[test]
    fn state_names_round_trip() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        assert_eq!(reg.state_name(0).as_deref(), Some("minecraft:air"));
        assert_eq!(reg.state_name(1).as_deref(), Some("minecraft:stone"));
        assert_eq!(
            reg.state_name(10).as_deref(),
            Some("minecraft:oak_stairs[facing=north,half=bottom,waterlogged=false]")
        );
        assert_eq!(
            reg.state_name(11).as_deref(),
            Some("minecraft:oak_stairs[facing=east,half=top,waterlogged=true]")
        );
        assert_eq!(
            reg.state_name(22).as_deref(),
            Some("minecraft:water[level=0]")
        );
        assert_eq!(reg.state_name(9999), None);

        assert_eq!(reg.state_by_name("minecraft:stone"), Some(1));
        assert_eq!(reg.state_by_name("stone"), Some(1));
        assert_eq!(
            reg.state_by_name("minecraft:oak_stairs[facing=north,half=bottom,waterlogged=false]"),
            Some(10)
        );
        assert_eq!(
            reg.state_by_name("oak_stairs[facing=east,half=top,waterlogged=true]"),
            Some(11)
        );
        assert_eq!(reg.state_by_name("minecraft:water[level=0]"), Some(22));
        assert_eq!(reg.state_by_name("minecraft:water"), None);
        assert_eq!(reg.state_by_name("minecraft:oak_stairs"), None);
        assert_eq!(reg.state_by_name("minecraft:missing"), None);
        assert_eq!(reg.state_by_name("minecraft:stone[x=y]"), None);
        for id in [0, 1, 10, 11, 20, 21, 22] {
            let name = reg.state_name(id).unwrap();
            assert_eq!(reg.state_by_name(&name), Some(id));
        }
    }

    #[test]
    fn equal_property_lists_are_stored_once_whatever_their_order() {
        let reg = BlockRegistry::from_blocks_report(
            br#"{
                "minecraft:oak_slab": {"states": [
                    {"id": 1, "properties": {"type": "top", "waterlogged": "true"}},
                    {"id": 2, "default": true, "properties": {"type": "bottom", "waterlogged": "true"}}
                ]},
                "minecraft:stone_slab": {"states": [
                    {"id": 3, "properties": {"waterlogged": "true", "type": "t\u006fp"}},
                    {"id": 4, "properties": {"type": "bottom", "waterlogged": "true"}}
                ]}
            }"#,
        )
        .unwrap();
        let info = |id| reg.state(id).unwrap();
        assert_eq!(info(3).properties, info(1).properties);
        assert!(Arc::ptr_eq(&info(1).properties, &info(3).properties));
        assert!(Arc::ptr_eq(&info(2).variant_key, &info(4).variant_key));
        assert_eq!(reg.property(3, "type"), Some("top"));
        assert_eq!(
            reg.state_by_name("stone_slab[type=bottom,waterlogged=true]"),
            Some(4)
        );
        assert_eq!(
            reg.state_by_name("oak_slab[type=top,waterlogged=true]"),
            Some(1)
        );
        assert_eq!(
            reg.state_by_name("oak_slab[type=left,waterlogged=true]"),
            None
        );
        assert_eq!(reg.state_by_name("oak_slab[]"), None);
        assert_eq!(reg.default_state("stone_slab"), Some(3));
    }

    #[test]
    fn registries_of_one_unchanged_file_share_their_tables() {
        let path = std::env::temp_dir().join(format!("mako-blocks-{}.json", std::process::id()));
        std::fs::write(&path, SAMPLE_REPORT).unwrap();
        let first = BlockRegistry::from_file(&path).unwrap();
        let second = BlockRegistry::from_file(&path).unwrap();
        assert!(Arc::ptr_eq(&first.table, &second.table));
        std::fs::write(&path, br#"{"minecraft:air": {"states": [{"id": 0}]}}"#).unwrap();
        let changed = BlockRegistry::from_file(&path).unwrap();
        assert_eq!(changed.block_count(), 1);
        assert_eq!(first.block_count(), 6);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn rejects_duplicate_out_of_range_and_bad_json() {
        let dup = br#"{
            "minecraft:a": {"states": [{"id": 5}]},
            "minecraft:b": {"states": [{"id": 5}]}
        }"#;
        assert!(matches!(
            BlockRegistry::from_blocks_report(dup),
            Err(RegistryError::DuplicateState(5))
        ));

        let big = format!(r#"{{"minecraft:a": {{"states": [{{"id": {MAX_STATE_ID}}}]}}}}"#);
        assert!(matches!(
            BlockRegistry::from_blocks_report(big.as_bytes()),
            Err(RegistryError::StateOutOfRange(MAX_STATE_ID))
        ));

        assert!(matches!(
            BlockRegistry::from_blocks_report(b"not json"),
            Err(RegistryError::Json(_))
        ));
    }

    #[test]
    fn block_network_ids_follow_the_lowest_state_id() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        assert_eq!(reg.block_protocol_id(0), Some(0));
        assert_eq!(reg.block_protocol_id(1), Some(1));
        assert_eq!(reg.block_protocol_id(10), Some(2));
        assert_eq!(reg.block_protocol_id(11), Some(2));
        assert_eq!(reg.block_protocol_id(20), Some(3));
        assert_eq!(reg.block_protocol_id(22), Some(5));
        assert_eq!(reg.block_protocol_id(5), None);
    }

    const ITEM_ORDER_REPORT: &[u8] = br#"{
        "minecraft:item": {"entries": {
            "minecraft:air": {"protocol_id": 0},
            "minecraft:stick": {"protocol_id": 2},
            "minecraft:diamond_pickaxe": {"protocol_id": 1}
        }},
        "minecraft:attribute": {"entries": {
            "minecraft:block_break_speed": {"protocol_id": 0}
        }}
    }"#;

    #[test]
    fn report_names_index_by_network_id() {
        let [items, attributes, missing] = &ReportNames::from_registries_report(
            ITEM_ORDER_REPORT,
            &[REGISTRY_ITEM, "minecraft:attribute", "minecraft:mob_effect"],
        )
        .unwrap()[..] else {
            panic!("expected three registries");
        };
        assert_eq!(items.name(1), Some("minecraft:diamond_pickaxe"));
        assert_eq!(items.name(3), None);
        assert_eq!(items.name(-1), None);
        assert_eq!(attributes.name(0), Some("minecraft:block_break_speed"));
        assert!(missing.is_empty());

        let gap = br#"{"minecraft:item": {"entries": {"minecraft:air": {"protocol_id": 4}}}}"#;
        assert!(matches!(
            ReportNames::from_registries_report(gap, &[REGISTRY_ITEM]),
            Err(RegistryError::ProtocolIdOutOfRange(4))
        ));
    }

    #[test]
    fn use_remainder_names_the_item_left_behind() {
        let reg = ItemRegistry::from_items_report(
            br#"{
                "minecraft:bucket": {},
                "minecraft:milk_bucket": {"components": {"minecraft:use_remainder": {"count": 1, "id": "minecraft:bucket"}}},
                "minecraft:lost": {"components": {"minecraft:use_remainder": {"id": "minecraft:nothing"}}},
                "minecraft:stick": {}
            }"#,
        )
        .unwrap();
        let id = |name| reg.index(name).unwrap();
        assert_eq!(
            reg.use_remainder(id("minecraft:milk_bucket")),
            Some(id("minecraft:bucket"))
        );
        assert_eq!(reg.use_remainder(id("minecraft:stick")), None);
        assert_eq!(reg.use_remainder(id("minecraft:lost")), None);
        assert_eq!(reg.use_remainder(999), None);
    }

    #[test]
    fn items_move_to_network_order_and_keep_unlisted_ones_last() {
        let reg = ItemRegistry::from_items_report(ITEMS_REPORT).unwrap();
        let order =
            ReportNames::from_names(["minecraft:air", "minecraft:stick", "minecraft:apple"]);
        let reg = reg.in_network_order(&order);
        assert_eq!(reg.item_count(), 5);
        assert_eq!(reg.name(0), Some("minecraft:air"));
        assert_eq!(reg.name(1), Some("minecraft:stick"));
        assert_eq!(reg.name(2), Some("minecraft:apple"));
        assert_eq!(reg.index("diamond_pickaxe"), Some(3));
        assert_eq!(reg.index("minecraft:iron_chestplate"), Some(4));
    }

    #[test]
    fn items_read_from_disk_use_the_registries_report_beside_them() {
        let dir = std::env::temp_dir().join(format!("mako-items-order-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("items.json"), ITEMS_REPORT).unwrap();
        let alphabetical = ItemRegistry::from_file(&dir.join("items.json")).unwrap();
        assert_eq!(alphabetical.name(0), Some("minecraft:air"));
        assert_eq!(alphabetical.name(1), Some("minecraft:apple"));
        std::fs::write(dir.join("registries.json"), ITEM_ORDER_REPORT).unwrap();
        let ordered = ItemRegistry::from_file(&dir.join("items.json")).unwrap();
        assert_eq!(ordered.name(1), Some("minecraft:diamond_pickaxe"));
        assert_eq!(ordered.name(2), Some("minecraft:stick"));
        assert!(ordered.by_name("diamond_pickaxe").unwrap().tool.is_some());
        let again = ItemRegistry::from_file(&dir.join("items.json")).unwrap();
        assert!(Arc::ptr_eq(&again.table, &ordered.table));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_are_read_from_the_registries_asked_for() {
        let report = br#"{
            "minecraft:block": {"entries": {"minecraft:air": {"protocol_id": 0}}},
            "minecraft:potion": {"default": "x", "entries": {"minecraft:b": {"protocol_id": 1},
                "minecraft:a": {"protocol_id": 0}}, "protocol_id": 4}
        }"#;
        let names = ReportNames::from_registries_report(report, &["minecraft:potion", "a:b"]);
        let names = names.unwrap();
        assert_eq!(names[0].name(1), Some("minecraft:b"));
        assert_eq!(names[0].len(), 2);
        assert!(names[1].is_empty());
        assert!(ReportNames::from_registries_report(b"{} x", &[]).is_err());
    }

    #[test]
    fn long_and_foreign_names_are_found_as_they_are() {
        let long = "a".repeat(90);
        let map: FxHashMap<String, u8> = [
            (format!("minecraft:{long}"), 1),
            ("minecraft:stone".to_string(), 2),
            ("other:stone".to_string(), 3),
        ]
        .into_iter()
        .collect();
        assert_eq!(find(&map, &long), Some(&1));
        assert_eq!(find(&map, "stone"), Some(&2));
        assert_eq!(find(&map, "other:stone"), Some(&3));
        assert_eq!(find(&map, "mod:dirt"), None);
        assert_eq!(find(&map, ""), None);
    }

    const ITEMS_REPORT: &[u8] = br#"{
        "minecraft:stick": {
            "components": {"minecraft:max_stack_size": 64}
        },
        "minecraft:diamond_pickaxe": {
            "components": {
                "minecraft:max_stack_size": 1,
                "minecraft:max_damage": 1561,
                "minecraft:tool": {"rules": []}
            }
        },
        "minecraft:apple": {
            "components": {
                "minecraft:max_stack_size": 64,
                "minecraft:consumable": {},
                "minecraft:food": {"nutrition": 4}
            }
        },
        "minecraft:iron_chestplate": {
            "components": {
                "minecraft:max_stack_size": 1,
                "minecraft:max_damage": 240,
                "minecraft:equippable": {"slot": "chest"}
            }
        },
        "minecraft:air": {}
    }"#;

    #[test]
    fn parses_items_report_components_and_flags() {
        let reg = ItemRegistry::from_items_report(ITEMS_REPORT).unwrap();
        assert_eq!(reg.item_count(), 5);

        let pickaxe = reg.by_name("minecraft:diamond_pickaxe").unwrap();
        assert_eq!(pickaxe.short_name, "diamond_pickaxe");
        assert_eq!(pickaxe.max_stack_size, 1);
        assert_eq!(pickaxe.max_damage, 1561);
        assert!(pickaxe.is_damageable);
        assert!(!pickaxe.is_food);
        assert!(!pickaxe.is_equippable);
        assert_eq!(
            pickaxe.components.get("minecraft:tool"),
            Some(&serde_json::json!({"rules": []}))
        );

        let apple = reg.by_name("apple").unwrap();
        assert!(apple.is_food);
        assert_eq!(apple.max_stack_size, 64);
        assert_eq!(apple.max_damage, 0);

        let chest = reg.by_name("minecraft:iron_chestplate").unwrap();
        assert!(chest.is_equippable);
        assert!(chest.is_damageable);

        let air = reg.by_name("minecraft:air").unwrap();
        assert_eq!(air.max_stack_size, 64);
        assert!(air.components.is_empty());
        assert!(!air.is_food);

        let idx = reg.index("minecraft:stick").unwrap();
        assert_eq!(reg.name(idx), Some("minecraft:stick"));
        assert_eq!(reg.item(idx), Some(reg.by_name("minecraft:stick").unwrap()));
        assert_eq!(reg.by_name("minecraft:missing"), None);
    }

    #[test]
    fn block_items_use_translations_and_pinned_exceptions() {
        let reg = ItemRegistry::from_items_report(
            br##"{
                "minecraft:stone": {"components": {"minecraft:item_name": {"translate": "block.minecraft.stone"}}},
                "minecraft:wheat": {"components": {"minecraft:item_name": {"translate": "item.minecraft.wheat"}}},
                "minecraft:nether_wart": {"components": {"minecraft:item_name": {"translate": "item.minecraft.nether_wart"}}},
                "minecraft:resin_clump": {"components": {"minecraft:item_name": {"translate": "item.minecraft.resin_clump"}}},
                "minecraft:redstone": {"components": {"minecraft:item_name": {"translate": "item.minecraft.redstone"}}},
                "minecraft:wheat_seeds": {"components": {"minecraft:item_name": {"translate": "item.minecraft.wheat_seeds"}}},
                "minecraft:string": {"components": {"minecraft:item_name": {"translate": "item.minecraft.string"}}}
            }"##,
        )
        .unwrap();
        assert!(reg.by_name("stone").unwrap().is_block_item());
        assert!(!reg.by_name("wheat").unwrap().is_block_item());
        assert!(reg.by_name("nether_wart").unwrap().is_block_item());
        assert!(reg.by_name("resin_clump").unwrap().is_block_item());
        assert!(reg.by_name("redstone").unwrap().is_block_item());
        assert!(reg.by_name("wheat_seeds").unwrap().is_block_item());
        assert!(reg.by_name("string").unwrap().is_block_item());
    }

    #[test]
    fn items_report_supports_tagged_pair_components_and_limits() {
        let tagged = br#"{
            "minecraft:apple": {
                "components": [
                    {"type": "minecraft:max_stack_size", "value": 64},
                    {"type": "minecraft:food", "value": {"nutrition": 4}},
                    {"type": "broken"}
                ]
            }
        }"#;
        let reg = ItemRegistry::from_items_report(tagged).unwrap();
        let apple = reg.by_name("minecraft:apple").unwrap();
        assert_eq!(apple.max_stack_size, 64);
        assert!(apple.is_food);
        assert_eq!(apple.components.len(), 2);

        let mut many = String::from("{");
        for i in 0..=MAX_ITEMS {
            if i > 0 {
                many.push(',');
            }
            many.push_str(&format!("\"minecraft:i{i}\": {{}}"));
        }
        many.push('}');
        assert!(matches!(
            ItemRegistry::from_items_report(many.as_bytes()),
            Err(RegistryError::TooManyItems(_))
        ));

        assert!(matches!(
            ItemRegistry::from_items_report(b"not json"),
            Err(RegistryError::Json(_))
        ));
    }

    const REGISTRIES_REPORT: &[u8] = br#"{
        "minecraft:entity_type": {
            "protocol_id": 5,
            "entries": {
                "minecraft:item": {"protocol_id": 0},
                "minecraft:zombie": {"protocol_id": 7, "width": 0.6, "height": 1.95},
                "minecraft:creeper": {"protocol_id": 9}
            }
        },
        "minecraft:item": {
            "protocol_id": 7,
            "entries": {"minecraft:stick": {"protocol_id": 100}}
        }
    }"#;

    #[test]
    fn parses_entity_types_from_registries_report() {
        let reg = EntityTypeRegistry::from_registries_report(REGISTRIES_REPORT).unwrap();
        assert_eq!(reg.entity_type_count(), 10);

        assert_eq!(reg.name(0), Some("minecraft:item"));
        assert_eq!(reg.short_name(7), Some("zombie"));
        assert_eq!(reg.entity_type(9).unwrap().name, "minecraft:creeper");
        assert_eq!(reg.entity_type(1), None);
        assert_eq!(reg.size(7), Some((0.6, 1.95)));
        assert_eq!(reg.size(9), None);
        assert_eq!(reg.id("minecraft:zombie"), Some(7));
        assert_eq!(reg.id("zombie"), Some(7));
        assert_eq!(reg.by_name("creeper").unwrap().id, 9);
        assert_eq!(reg.by_name("minecraft:missing"), None);
    }

    #[test]
    fn entity_types_reject_duplicates_out_of_range_and_caps() {
        let dup = br#"{"minecraft:entity_type": {"entries": {
            "minecraft:a": {"protocol_id": 3},
            "minecraft:b": {"protocol_id": 3}
        }}}"#;
        assert!(matches!(
            EntityTypeRegistry::from_registries_report(dup),
            Err(RegistryError::DuplicateEntityType(3))
        ));

        let big = format!(
            r#"{{"minecraft:entity_type": {{"entries": {{"minecraft:a": {{"protocol_id": {MAX_ENTITY_TYPE_ID}}}}}}}}}"#
        );
        assert!(matches!(
            EntityTypeRegistry::from_registries_report(big.as_bytes()),
            Err(RegistryError::EntityTypeIdOutOfRange(MAX_ENTITY_TYPE_ID))
        ));

        let mut many = String::from(r#"{"minecraft:entity_type": {"entries": {"#);
        for i in 0..=MAX_ENTITY_TYPES {
            if i > 0 {
                many.push(',');
            }
            many.push_str(&format!("\"minecraft:e{i}\": {{\"protocol_id\": {i}}}"));
        }
        many.push_str("}}}");
        assert!(matches!(
            EntityTypeRegistry::from_registries_report(many.as_bytes()),
            Err(RegistryError::TooManyEntityTypes(_))
        ));

        let empty = br#"{"minecraft:dimension_type": {"entries": {}}}"#;
        let reg = EntityTypeRegistry::from_registries_report(empty).unwrap();
        assert_eq!(reg.entity_type_count(), 0);
        assert_eq!(reg.name(0), None);
    }

    const SOUND_REPORT: &[u8] = br#"{
        "minecraft:entity_type": {"protocol_id": 5, "entries": {}},
        "minecraft:sound_event": {
            "protocol_id": 34,
            "entries": {
                "minecraft:ambient.cave": {"protocol_id": 0},
                "minecraft:block.stone.break": {"protocol_id": 1291},
                "minecraft:entity.zombie.hurt": {"protocol_id": 2000}
            }
        }
    }"#;

    #[test]
    fn parses_sound_events_from_registries_report() {
        let reg = SoundEventRegistry::from_registries_report(SOUND_REPORT).unwrap();
        assert_eq!(reg.name(0), Some("minecraft:ambient.cave"));
        assert_eq!(reg.name(1291), Some("minecraft:block.stone.break"));
        assert_eq!(reg.name(2000), Some("minecraft:entity.zombie.hurt"));
        assert_eq!(reg.name(1), None);
        assert_eq!(reg.name(-1), None);
        assert_eq!(reg.name(i32::MAX), None);
        assert_eq!(reg.sound_event_count(), 2001);

        let missing = br#"{"minecraft:entity_type": {"entries": {}}}"#;
        let reg = SoundEventRegistry::from_registries_report(missing).unwrap();
        assert_eq!(reg.sound_event_count(), 0);
        assert_eq!(reg.name(0), None);
    }

    #[test]
    fn sound_events_reject_duplicates_out_of_range_and_caps() {
        let dup = br#"{"minecraft:sound_event": {"entries": {
            "minecraft:a": {"protocol_id": 3},
            "minecraft:b": {"protocol_id": 3}
        }}}"#;
        assert!(matches!(
            SoundEventRegistry::from_registries_report(dup),
            Err(RegistryError::DuplicateSoundEvent(3))
        ));

        let big = format!(
            r#"{{"minecraft:sound_event": {{"entries": {{"minecraft:a": {{"protocol_id": {MAX_SOUND_EVENT_ID}}}}}}}}}"#
        );
        assert!(matches!(
            SoundEventRegistry::from_registries_report(big.as_bytes()),
            Err(RegistryError::SoundEventIdOutOfRange(MAX_SOUND_EVENT_ID))
        ));

        let mut many = String::from(r#"{"minecraft:sound_event": {"entries": {"#);
        for i in 0..=MAX_SOUND_EVENTS {
            if i > 0 {
                many.push(',');
            }
            many.push_str(&format!("\"minecraft:e{i}\": {{\"protocol_id\": {i}}}"));
        }
        many.push_str("}}}");
        assert!(matches!(
            SoundEventRegistry::from_registries_report(many.as_bytes()),
            Err(RegistryError::TooManySoundEvents(_))
        ));

        assert!(matches!(
            SoundEventRegistry::from_registries_report(b"not json"),
            Err(RegistryError::Json(_))
        ));
    }

    fn lookups_fixture() -> RegistryLookups {
        let registries = vec![
            Registry {
                id: REGISTRY_ITEM.into(),
                entries: vec![
                    RegistryEntry {
                        id: "minecraft:air".into(),
                        data: None,
                    },
                    RegistryEntry {
                        id: "minecraft:stick".into(),
                        data: None,
                    },
                    RegistryEntry {
                        id: "minecraft:apple".into(),
                        data: None,
                    },
                ],
            },
            Registry {
                id: REGISTRY_ENTITY_TYPE.into(),
                entries: vec![
                    RegistryEntry {
                        id: "minecraft:item".into(),
                        data: None,
                    },
                    RegistryEntry {
                        id: "minecraft:zombie".into(),
                        data: None,
                    },
                ],
            },
            Registry {
                id: REGISTRY_BLOCK.into(),
                entries: vec![
                    RegistryEntry {
                        id: "minecraft:air".into(),
                        data: None,
                    },
                    RegistryEntry {
                        id: "minecraft:stone".into(),
                        data: None,
                    },
                    RegistryEntry {
                        id: "minecraft:oak_log".into(),
                        data: None,
                    },
                ],
            },
        ];
        let tags = vec![
            RegistryTags {
                registry: REGISTRY_BLOCK.into(),
                tags: vec![TagSet {
                    name: "minecraft:logs".into(),
                    entries: vec![2],
                }],
            },
            RegistryTags {
                registry: REGISTRY_ITEM.into(),
                tags: vec![TagSet {
                    name: "minecraft:foods".into(),
                    entries: vec![2],
                }],
            },
            RegistryTags {
                registry: REGISTRY_ENTITY_TYPE.into(),
                tags: vec![TagSet {
                    name: "minecraft:undead".into(),
                    entries: vec![1],
                }],
            },
        ];
        RegistryLookups::from_registries(&registries, &tags).unwrap()
    }

    #[test]
    fn lookups_resolve_ids_names_and_tags() {
        let lookups = lookups_fixture();

        assert_eq!(lookups.item_name(1), Some("minecraft:stick"));
        assert_eq!(lookups.item_name(3), None);
        assert_eq!(lookups.item_name(-1), None);
        assert_eq!(lookups.entity_type_name(1), Some("minecraft:zombie"));
        assert_eq!(lookups.block_name(2), Some("minecraft:oak_log"));
        assert_eq!(lookups.name("minecraft:missing", 0), None);

        assert_eq!(lookups.item_id("minecraft:apple"), Some(2));
        assert_eq!(lookups.item_id("apple"), Some(2));
        assert_eq!(lookups.entity_type_id("zombie"), Some(1));
        assert_eq!(lookups.block_id("minecraft:stone"), Some(1));
        assert_eq!(lookups.item_id("minecraft:missing"), None);
        assert_eq!(lookups.entries(REGISTRY_ITEM), 3);
        assert_eq!(lookups.entries("minecraft:fluid"), 0);

        assert_eq!(lookups.item_tag("minecraft:foods"), Some(&[2][..]));
        assert_eq!(lookups.item_tag("foods"), Some(&[2][..]));
        assert_eq!(lookups.block_tag("minecraft:logs"), Some(&[2][..]));
        assert_eq!(lookups.entity_type_tag("minecraft:undead"), Some(&[1][..]));
        assert_eq!(lookups.item_tag("minecraft:missing"), None);
        assert_eq!(lookups.tag("minecraft:fluid", "minecraft:x"), None);

        assert!(lookups.item_in_tag("minecraft:foods", 2));
        assert!(!lookups.item_in_tag("minecraft:foods", 1));
        assert!(lookups.block_in_tag("logs", 2));
        assert!(lookups.entity_type_in_tag("minecraft:undead", 1));
        assert!(!lookups.item_in_tag("minecraft:missing", 2));
    }

    #[test]
    fn lookups_enforce_registry_entry_and_tag_caps() {
        let registries: Vec<_> = (0..=MAX_REGISTRIES)
            .map(|i| Registry {
                id: format!("minecraft:r{i}"),
                entries: Vec::new(),
            })
            .collect();
        assert!(matches!(
            RegistryLookups::from_registries(&registries, &[]),
            Err(RegistryError::TooManyRegistries(_))
        ));

        let too_many_entries = vec![Registry {
            id: REGISTRY_ITEM.into(),
            entries: (0..=MAX_REGISTRY_ENTRIES)
                .map(|i| RegistryEntry {
                    id: format!("minecraft:i{i}"),
                    data: None,
                })
                .collect(),
        }];
        assert!(matches!(
            RegistryLookups::from_registries(&too_many_entries, &[]),
            Err(RegistryError::TooManyEntries(_))
        ));

        let too_many_tags = vec![RegistryTags {
            registry: REGISTRY_BLOCK.into(),
            tags: vec![TagSet {
                name: "minecraft:big".into(),
                entries: vec![0; MAX_TAG_ENTRIES + 1],
            }],
        }];
        assert!(matches!(
            RegistryLookups::from_registries(&[], &too_many_tags),
            Err(RegistryError::TooManyEntries(_))
        ));

        let too_many_tag_sets = vec![RegistryTags {
            registry: REGISTRY_BLOCK.into(),
            tags: (0..=MAX_REGISTRY_ENTRIES)
                .map(|i| TagSet {
                    name: format!("minecraft:t{i}"),
                    entries: Vec::new(),
                })
                .collect(),
        }];
        assert!(matches!(
            RegistryLookups::from_registries(&[], &too_many_tag_sets),
            Err(RegistryError::TooManyTags(_))
        ));
    }

    #[test]
    fn world_resolves_entity_and_item_names_through_lookups() {
        use mako_protocol::v774::entities::LpVec3;
        use mako_protocol::v774::entities::clientbound::SpawnEntity;
        use mako_protocol::v774::slot::Slot;
        use mako_protocol::v774::slot::clientbound::SetPlayerInventory;

        use crate::{Dimension, World};

        let mut world = World::new(Dimension::OVERWORLD);
        world.registries = lookups_fixture();

        world.entities.spawn(&SpawnEntity {
            entity_id: 10,
            uuid: 1,
            kind: 1,
            position: [0.0; 3],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
        assert_eq!(
            world.entities.entity_name(&world.registries, 10),
            Some("minecraft:zombie")
        );
        assert_eq!(world.entity_name(10), Some("minecraft:zombie"));
        assert_eq!(world.entity_name(999), None);
        assert!(world.entity_in_tag(10, "minecraft:undead"));
        assert!(!world.entity_in_tag(10, "minecraft:arthropods"));

        assert!(world.inventory.apply_player_inventory(&SetPlayerInventory {
            slot: 0,
            item: Slot {
                count: 3,
                item_id: 2,
                added: Vec::new(),
                removed: Vec::new(),
            },
        }));
        assert_eq!(world.held_item_name(), Some("minecraft:apple"));
        assert_eq!(world.item_name(2), Some("minecraft:apple"));
        assert_eq!(world.item_name(77), None);
        assert_eq!(
            world.inventory.item_name(&world.registries, 36),
            Some("minecraft:apple")
        );
        assert_eq!(world.inventory.item_name(&world.registries, 9), None);
        assert!(world.registries.item_in_tag("minecraft:foods", 2));
    }

    #[test]
    fn jukebox_songs_keep_their_sound_and_title_by_registry_order() {
        let song = |sound: Nbt| RegistryEntry {
            id: "minecraft:x".into(),
            data: Some(Nbt::Compound(vec![
                ("sound_event".into(), sound),
                ("description".into(), Nbt::String("C418 - 13".into())),
            ])),
        };
        let lookups = RegistryLookups::from_registries(
            &[Registry {
                id: REGISTRY_JUKEBOX_SONG.into(),
                entries: vec![
                    song(Nbt::String("minecraft:music_disc.13".into())),
                    song(Nbt::Compound(vec![(
                        "sound_id".into(),
                        Nbt::String("custom:disc".into()),
                    )])),
                    RegistryEntry {
                        id: "minecraft:broken".into(),
                        data: None,
                    },
                ],
            }],
            &[],
        )
        .unwrap();
        let first = lookups.jukebox_song(0).unwrap();
        assert_eq!(first.sound_event, "music_disc.13");
        assert_eq!(first.description.plain_text(), "C418 - 13");
        assert_eq!(lookups.jukebox_song(1).unwrap().sound_event, "custom:disc");
        assert!(lookups.jukebox_song(2).unwrap().sound_event.is_empty());
        assert!(lookups.jukebox_song(3).is_none());
        assert!(lookups.jukebox_song(-1).is_none());
    }
}
