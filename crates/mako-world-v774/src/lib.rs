pub mod axolotl;
pub mod block_sounds;
mod block_sounds_data;
pub mod bundle;
pub mod component_form;
pub mod component_hash;
pub mod component_read;
pub mod data_text;
pub mod display;
pub mod entities;
pub mod environment;
pub mod flight;
pub mod hanging;
pub mod inventory;
pub mod lectern_ui;
pub mod lid;
pub mod light;
mod light_section;
pub mod machine_rules;
pub mod menu_click;
pub mod menu_pointer;
pub mod menu_results;
pub mod menus;
pub mod merchant_ui;
pub mod moods;
pub mod motion;
pub mod panda;
pub mod pistons;
pub mod position;
pub mod registry;
mod rider;
mod section;
mod section_decode;
pub mod sizes;
mod squid;
pub mod tool;
pub mod ui_state;
pub mod worn;

use mako_protocol::v774::ConfiguredSession;
use mako_protocol::v774::chunk::{
    BlockEntity, ChunkData, LIGHT_ARRAY_BYTES, LightData, MAX_SECTIONS, PalettedContainer,
    SECTION_BIOMES, SECTION_BLOCKS,
};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::clientbound::{
    BlockEntityData, BlockUpdate, SectionBlocksUpdate, UpdateLight,
};
use rustc_hash::FxHashMap;

use light_section::repeat_layer;
use section::cell;
use section_decode::section_from_container;

pub use entities::{AttributeInstance, Entity, EntityStore, MobEffect, PlayerInfo, PlayerList};
pub use inventory::{
    CLICK_LEFT, CLICK_RIGHT, DEFAULT_MAX_STACK, InventoryState, OpenContainer, PLAYER_MENU_SLOTS,
    max_stack_size, menu_index_to_player_inventory_slot, player_inventory_slot_to_menu_index,
    stack_limit,
};
pub use light_section::{LightLayers, LightSection};
pub use menus::{MenuKind, PLAYER_STORAGE_SLOTS};
pub use motion::{
    AVATAR_HEAD_LIMIT, EntityPose, HEAD_LIMIT, Motion, MotionEvent, MotionRules, Motions,
    Placement, RawMotion, RiderTurn, Seat, SwingState, TICK_SECONDS, motion_rules,
    motion_rules_aged, motion_rules_for, vehicle_seat, wrap_degrees,
};
pub use registry::{
    BlockEntry, BlockRegistry, BlockRenderClass, BlockStateInfo, EntityTypeEntry,
    EntityTypeRegistry, ItemEntry, ItemRegistry, JukeboxSong, RegistryError, RegistryLookups,
    ReportNames, SoundEventRegistry, placed_block_name,
};
pub use rider::{Walk, rider_body_yaw};
pub use section::{PackedCells, Section};
pub use tool::{BlockSet, Tool, ToolRule};
pub use ui_state::{
    BorderMove, BossBar, DISPLAY_SLOT_BELOW_NAME, DISPLAY_SLOT_LIST, DISPLAY_SLOT_SIDEBAR,
    DISPLAY_SLOT_TEAM_FIRST, Objective, ScoreEntry, Scoreboard, Team, TickingState, TitleState,
    UiState, WorldBorder,
};
pub use worn::{Worn, WornOn};

pub type BlockState = u32;
pub type BiomeId = u32;

pub const AIR: BlockState = 0;
/// From this many changes on a section is taken apart and packed again once, not at every change.
const MANY_CHANGES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dimension {
    pub min_y: i32,
    pub height: u32,
}

impl Dimension {
    pub const OVERWORLD: Self = Self {
        min_y: -64,
        height: 384,
    };
    pub const NETHER: Self = Self {
        min_y: 0,
        height: 256,
    };
    pub const END: Self = Self {
        min_y: 0,
        height: 256,
    };

    pub fn from_min_y_height(min_y: i32, height: u32) -> Option<Self> {
        if min_y.rem_euclid(16) != 0 || height == 0 || !height.is_multiple_of(16) {
            return None;
        }
        let sections = (height / 16) as usize;
        if sections > MAX_SECTIONS {
            return None;
        }
        Some(Self { min_y, height })
    }

    pub const fn min_section_y(self) -> i32 {
        self.min_y >> 4
    }

    pub fn sections(self) -> usize {
        (self.height / 16) as usize
    }

    pub fn light_sections(self) -> usize {
        self.sections() + 2
    }

    fn section_index(self, y: i32) -> Option<usize> {
        let offset = y.checked_sub(self.min_y)?;
        u32::try_from(offset)
            .ok()
            .filter(|&o| o < self.height)
            .map(|o| (o / 16) as usize)
    }

    /// The section y of every light section a light update's masks name
    /// (sky, block, and both empty masks), lowest first. Light sections run
    /// from one below the world to one above it.
    pub fn light_update_section_ys(self, light: &LightData) -> impl Iterator<Item = i32> {
        let first = self.min_section_y() - 1;
        let masks = [
            &light.sky_mask,
            &light.block_mask,
            &light.empty_sky_mask,
            &light.empty_block_mask,
        ];
        (0..self.light_sections())
            .filter(move |&bit| masks.iter().any(|mask| mask_bit(mask, bit)))
            .map(move |bit| first + bit as i32)
    }

    pub fn light_section_index(self, y: i32) -> Option<(usize, usize)> {
        let base = self.min_y.checked_sub(16)?;
        let offset = y.checked_sub(base)?;
        let total = self.height.checked_add(32)?;
        u32::try_from(offset)
            .ok()
            .filter(|&o| o < total)
            .map(|o| ((o / 16) as usize, (o & 15) as usize))
    }
}

/// The biomes of a section, one for every four blocks each way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BiomeSection {
    Uniform(BiomeId),
    /// Every id is below 256, as all of vanilla's are.
    Small(Box<[u8; SECTION_BIOMES]>),
    Direct(Box<[BiomeId; SECTION_BIOMES]>),
}

impl BiomeSection {
    fn from_container(container: &PalettedContainer) -> Option<Self> {
        let mut biomes = [0; SECTION_BIOMES];
        for (i, slot) in biomes.iter_mut().enumerate() {
            *slot = BiomeId::try_from(container.get(i)?).ok()?;
        }
        Some(Self::from_ids(&biomes))
    }

    pub(crate) fn from_ids(biomes: &[BiomeId; SECTION_BIOMES]) -> Self {
        let first = biomes[0];
        if biomes.iter().all(|&b| b == first) {
            Self::Uniform(first)
        } else if biomes.iter().all(|&b| b <= u32::from(u8::MAX)) {
            Self::Small(Box::new(biomes.map(|b| b as u8)))
        } else {
            Self::Direct(Box::new(*biomes))
        }
    }

    pub fn get(&self, qx: usize, qy: usize, qz: usize) -> BiomeId {
        let i = ((qy & 3) << 4) | ((qz & 3) << 2) | (qx & 3);
        match self {
            Self::Uniform(id) => *id,
            Self::Small(biomes) => u32::from(biomes[i]),
            Self::Direct(biomes) => biomes[i],
        }
    }
}

const NO_SKY: LightSection = LightSection::Uniform(0);
const OPEN_SKY: LightSection = LightSection::Uniform(15);

#[derive(Debug, Clone, PartialEq)]
pub struct BlockEntityEntry {
    pub kind: i32,
    pub data: Option<Nbt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub sections: Vec<Section>,
    pub biomes: Vec<BiomeSection>,
    pub sky_light: Vec<LightSection>,
    pub block_light: Vec<LightSection>,
    pub block_entities: FxHashMap<(u8, i32, u8), BlockEntityEntry>,
}

/// A chunk packet taken apart for [`World::insert_chunk`]. That is nearly all of the work of
/// loading a chunk and needs no world, so it can be done away from the game's thread.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedChunk {
    pub x: i32,
    pub z: i32,
    dimension: Dimension,
    column: Column,
}

impl DecodedChunk {
    pub fn decode(chunk: &ChunkData, dimension: Dimension) -> Result<Self, WorldError> {
        Self::build(chunk, chunk.block_entities.iter().cloned(), dimension)
    }

    /// [`Self::decode`] for a packet nobody needs afterwards: the data of its block entities is
    /// moved instead of copied.
    pub fn decode_owned(mut chunk: ChunkData, dimension: Dimension) -> Result<Self, WorldError> {
        let listed = std::mem::take(&mut chunk.block_entities);
        Self::build(&chunk, listed.into_iter(), dimension)
    }

    fn build(
        chunk: &ChunkData,
        listed: impl Iterator<Item = BlockEntity>,
        dimension: Dimension,
    ) -> Result<Self, WorldError> {
        let (sections, biomes) = decode_sections(chunk, dimension.sections())?;
        let light_len = dimension.light_sections();
        let mut sky_light = vec![LightSection::Absent; light_len];
        let mut block_light = vec![LightSection::Uniform(0); light_len];
        apply_light_layer(
            &mut sky_light,
            &chunk.light.sky_mask,
            &chunk.light.empty_sky_mask,
            &chunk.light.sky,
        )?;
        apply_light_layer(
            &mut block_light,
            &chunk.light.block_mask,
            &chunk.light.empty_block_mask,
            &chunk.light.block,
        )?;
        let mut block_entities = FxHashMap::default();
        for entity in listed {
            block_entities.insert(
                (entity.x & 15, i32::from(entity.y), entity.z & 15),
                BlockEntityEntry {
                    kind: entity.kind,
                    data: entity.data,
                },
            );
        }
        Ok(Self {
            x: chunk.x,
            z: chunk.z,
            dimension,
            column: Column {
                sections,
                biomes,
                sky_light,
                block_light,
                block_entities,
            },
        })
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WorldError {
    #[error("chunk sections: {0}")]
    Sections(String),
    #[error("block state id out of range")]
    BadState,
    #[error("biome id out of range")]
    BadBiome,
    #[error("invalid chunk light mask or array count")]
    BadLight,
}

fn decode_sections(
    chunk: &ChunkData,
    count: usize,
) -> Result<(Vec<Section>, Vec<BiomeSection>), WorldError> {
    if let Some(decoded) = section_decode::read_sections(&chunk.data, count) {
        return Ok(decoded);
    }
    // Only packets with something wrong in them come here. One that cannot be read to its end is
    // reported as that, whatever its blocks are.
    let unreadable = |error: mako_protocol::Error| WorldError::Sections(error.to_string());
    let (mut sections, mut biomes) = (Vec::new(), Vec::new());
    let (mut bad_state, mut bad_biome) = (false, false);
    for section in &chunk.sections(count).map_err(unreadable)? {
        match section_from_container(&section.blocks) {
            Some(blocks) => sections.push(blocks),
            None => bad_state = true,
        }
        match BiomeSection::from_container(&section.biomes) {
            Some(ids) => biomes.push(ids),
            None => bad_biome = true,
        }
    }
    if bad_state {
        return Err(WorldError::BadState);
    }
    if bad_biome {
        return Err(WorldError::BadBiome);
    }
    Ok((sections, biomes))
}

fn mask_bit(mask: &[i64], bit: usize) -> bool {
    mask.get(bit / 64)
        .is_some_and(|&w| ((w as u64) & (1u64 << (bit % 64))) != 0)
}

/// Whether `apply_light_layer` would accept these arrays: one per mask bit,
/// each a full light array.
fn light_layer_valid(mask: &[i64], arrays: &[Vec<u8>]) -> bool {
    let set_bits: usize = mask.iter().map(|&w| (w as u64).count_ones() as usize).sum();
    set_bits == arrays.len() && arrays.iter().all(|a| a.len() == LIGHT_ARRAY_BYTES)
}

fn apply_light_layer(
    target: &mut [LightSection],
    mask: &[i64],
    empty_mask: &[i64],
    arrays: &[Vec<u8>],
) -> Result<(), WorldError> {
    let set_bits: usize = mask.iter().map(|&w| (w as u64).count_ones() as usize).sum();
    if set_bits != arrays.len() {
        return Err(WorldError::BadLight);
    }
    for (bit, slot) in target
        .iter_mut()
        .enumerate()
        .take(empty_mask.len().saturating_mul(64))
    {
        if mask_bit(empty_mask, bit) {
            *slot = LightSection::Uniform(0);
        }
    }
    let mut array_idx = 0usize;
    for bit in 0..mask.len().saturating_mul(64) {
        if mask_bit(mask, bit) {
            let section =
                LightSection::from_bytes(&arrays[array_idx]).ok_or(WorldError::BadLight)?;
            array_idx += 1;
            if let Some(slot) = target.get_mut(bit) {
                *slot = section;
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct World {
    pub dimension: Dimension,
    columns: FxHashMap<(i32, i32), Column>,
    pub entities: EntityStore,
    pub players: PlayerList,
    pub ui: UiState,
    pub inventory: InventoryState,
    pub registries: RegistryLookups,
    /// Chests whose lid swings as its own entity: the chunk mesh leaves their lid out.
    lidless: rustc_hash::FxHashSet<[i32; 3]>,
    /// The states of the blocks whose block entity the client makes itself.
    tracked: rustc_hash::FxHashSet<BlockState>,
    /// The dimension type's `has_skylight`.
    has_sky_light: bool,
    light_tracking: bool,
    /// Changed blocks `relight` has not looked at yet.
    light_changes: Vec<[i32; 3]>,
    /// The blocks pistons have under way. An entry goes with the `moving_piston` in its cell.
    moving: Vec<pistons::MovingBlock>,
    /// The age of the world as the real client counts it: one more with every tick of its own, and
    /// what the server says with every Update Time.
    pub age: i64,
}

impl World {
    pub fn new(dimension: Dimension) -> Self {
        Self {
            dimension,
            columns: FxHashMap::default(),
            entities: EntityStore::new(),
            players: PlayerList::new(),
            ui: UiState::default(),
            inventory: InventoryState::default(),
            registries: RegistryLookups::empty(),
            lidless: Default::default(),
            tracked: Default::default(),
            has_sky_light: true,
            light_tracking: false,
            light_changes: Vec::new(),
            moving: Vec::new(),
            age: 0,
        }
    }

    pub fn column_count(&self) -> usize {
        self.columns.len()
    }

    pub fn set_has_sky_light(&mut self, has_sky_light: bool) {
        self.has_sky_light = has_sky_light;
    }

    /// Where the sky light of a light section comes from: the section and, when every cell
    /// reads one of its layers, that layer. A vanilla server sends nothing for a section away
    /// from any block, and the real client reads there the bottom layer of the next section
    /// above that it has data for, or full light when there is none.
    pub fn sky_source<'a>(
        &self,
        column: &'a Column,
        section: usize,
    ) -> (&'a LightSection, Option<usize>) {
        match column.sky_light.get(section) {
            Some(LightSection::Absent) => {}
            Some(light) => return (light, None),
            None => return (&OPEN_SKY, None),
        }
        if !self.has_sky_light {
            return (&NO_SKY, None);
        }
        column.sky_light[section + 1..]
            .iter()
            .find(|light| !matches!(light, LightSection::Absent))
            .map_or((&OPEN_SKY, None), |light| (light, Some(0)))
    }

    /// Marks a chest as drawn without its lid by the chunk mesh (or not), true when that changed.
    pub fn set_lidless(&mut self, at: [i32; 3], lidless: bool) -> bool {
        if lidless {
            self.lidless.insert(at)
        } else {
            self.lidless.remove(&at)
        }
    }

    pub fn is_lidless(&self, at: [i32; 3]) -> bool {
        !self.lidless.is_empty() && self.lidless.contains(&at)
    }

    /// Names the states of the blocks a real client gives a block entity as soon as they are
    /// placed. The server sends no packet for one without data (a bell, an enchanting table), so
    /// [`Self::block_entities_near`] would miss it.
    pub fn track_block_entities(&mut self, states: rustc_hash::FxHashSet<BlockState>) {
        self.tracked = states;
    }

    /// Adds or drops the block entity of a tracked block that changed from `old` to `new`.
    fn track(
        tracked: &rustc_hash::FxHashSet<BlockState>,
        column: &mut Column,
        key: (u8, i32, u8),
        old: BlockState,
        new: BlockState,
    ) {
        if tracked.contains(&new) {
            column
                .block_entities
                .entry(key)
                .or_insert(BlockEntityEntry {
                    kind: 0,
                    data: None,
                });
        } else if tracked.contains(&old) {
            column.block_entities.remove(&key);
        }
    }

    pub fn apply_registries(&mut self, session: &ConfiguredSession) -> Result<(), RegistryError> {
        self.registries = RegistryLookups::from_session(session)?;
        Ok(())
    }

    /// Where an entity that does not move by itself is for the client: the server only names the
    /// block a frame, painting or knot hangs in.
    pub fn place_of(&self, entity: &entities::Entity) -> [f64; 3] {
        self.entity_kind_name(entity.kind)
            .and_then(|kind| hanging::Hanging::of(kind, &self.registries, entity))
            .map_or(entity.position, |hanging| hanging.place)
    }

    pub fn entity_name(&self, id: i32) -> Option<&str> {
        self.entities.entity_name(&self.registries, id)
    }

    pub fn entity_kind_name(&self, kind: i32) -> Option<&str> {
        self.registries.entity_type_name(kind)
    }

    pub fn entity_in_tag(&self, id: i32, tag: &str) -> bool {
        let Some(entity) = self.entities.get(id) else {
            return false;
        };
        self.registries.entity_type_in_tag(tag, entity.kind)
    }

    /// Whether an entity goes on while the server's world stands still: players do, and what they
    /// ride (Minecraft Wiki, Commands/tick). `own` is the player who is not among the entities.
    pub fn runs_frozen(&self, entity: &Entity, own: i32) -> bool {
        let player =
            |entity: &Entity| self.entity_kind_name(entity.kind) == Some("minecraft:player");
        player(entity)
            || entity
                .passengers
                .iter()
                .any(|rider| *rider == own || self.entities.get(*rider).is_some_and(player))
    }

    pub fn item_name(&self, item_id: i32) -> Option<&str> {
        self.registries.item_name(item_id)
    }

    pub fn held_item_name(&self) -> Option<&str> {
        self.inventory.held_item_name(&self.registries)
    }

    pub fn reset(&mut self, dimension: Dimension) {
        self.dimension = dimension;
        self.columns.clear();
        self.lidless.clear();
        self.light_changes.clear();
        self.moving.clear();
        self.entities.clear();
        self.inventory.open_container = None;
    }

    /// The player left the server, or the server configures the client again: the players, the
    /// scoreboard, the boss bars, the border and the inventory are gone (`state_reconfigure`,
    /// `state_transfer` in `scenarios/1.21.11-network`). The registries stay.
    pub fn leave_server(&mut self) {
        self.players.clear();
        self.ui.clear();
        self.inventory = InventoryState::default();
    }

    pub fn load_chunk(&mut self, chunk: &ChunkData) -> Result<(), WorldError> {
        self.insert_chunk(DecodedChunk::decode(chunk, self.dimension)?);
        Ok(())
    }

    /// Loads a decoded chunk. False, with nothing changed, when it was decoded for another
    /// dimension than the world's.
    pub fn insert_chunk(&mut self, chunk: DecodedChunk) -> bool {
        if chunk.dimension != self.dimension {
            return false;
        }
        let (x, z, mut column) = (chunk.x, chunk.z, chunk.column);
        self.drop_moving(x, z);
        let Column {
            sections,
            block_entities,
            ..
        } = &mut column;
        // Our own integrated server lists no block entities, so the tracked ones are found here.
        for (index, section) in sections.iter().enumerate() {
            let base = self.dimension.min_y + 16 * index as i32;
            section.cells_holding(&self.tracked, |i| {
                block_entities
                    .entry((
                        (i & 15) as u8,
                        base + (i >> 8) as i32,
                        ((i >> 4) & 15) as u8,
                    ))
                    .or_insert(BlockEntityEntry {
                        kind: 0,
                        data: None,
                    });
            });
        }
        // The chunk's own light is newer than what was still to be worked out for it.
        self.light_changes
            .retain(|p| (p[0] >> 4, p[2] >> 4) != (x, z));
        self.columns.insert((x, z), column);
        true
    }

    /// Applies a Chunk Biomes packet to the columns that are loaded. Returns their positions.
    pub fn apply_chunk_biomes(
        &mut self,
        packet: &mako_protocol::v774::chunk::ChunkBiomes,
    ) -> Vec<(i32, i32)> {
        let mut changed = Vec::new();
        for chunk in &packet.chunks {
            let Some(column) = self.columns.get_mut(&(chunk.x, chunk.z)) else {
                continue;
            };
            for (slot, container) in column.biomes.iter_mut().zip(&chunk.biomes) {
                if let Some(section) = BiomeSection::from_container(container) {
                    *slot = section;
                }
            }
            changed.push((chunk.x, chunk.z));
        }
        changed
    }

    #[doc(hidden)]
    pub fn insert_column(&mut self, x: i32, z: i32, column: Column) {
        self.columns.insert((x, z), column);
    }

    pub fn unload(&mut self, x: i32, z: i32) -> bool {
        self.drop_moving(x, z);
        self.columns.remove(&(x, z)).is_some()
    }

    /// The blocks under way in a column go with its blocks.
    fn drop_moving(&mut self, x: i32, z: i32) {
        self.moving
            .retain(|block| (block.at[0] >> 4, block.at[2] >> 4) != (x, z));
    }

    pub fn column(&self, x: i32, z: i32) -> Option<&Column> {
        self.columns.get(&(x, z))
    }

    pub fn len(&self) -> usize {
        self.columns.len()
    }

    /// The chunk positions of every loaded column.
    pub fn column_positions(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.columns.keys().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    pub fn block(&self, x: i32, y: i32, z: i32) -> Option<BlockState> {
        let section = self.dimension.section_index(y)?;
        let column = self.columns.get(&(x >> 4, z >> 4))?;
        let local_y = (y - self.dimension.min_y) as usize & 15;
        Some(
            column
                .sections
                .get(section)?
                .get((x & 15) as usize, local_y, (z & 15) as usize),
        )
    }

    pub fn set_block(&mut self, x: i32, y: i32, z: i32, state: BlockState) -> bool {
        let Some(section) = self.dimension.section_index(y) else {
            return false;
        };
        let local_y = (y - self.dimension.min_y) as usize & 15;
        let Some(column) = self.columns.get_mut(&(x >> 4, z >> 4)) else {
            return false;
        };
        let Some(s) = column.sections.get_mut(section) else {
            return false;
        };
        let (lx, lz) = ((x & 15) as usize, (z & 15) as usize);
        let old = s.get(lx, local_y, lz);
        s.set(lx, local_y, lz, state);
        Self::track(&self.tracked, column, (lx as u8, y, lz as u8), old, state);
        if old != state {
            self.moving.retain(|block| block.at != [x, y, z]);
        }
        if self.light_tracking && light::matters(old, state) {
            self.light_changes.push([x, y, z]);
        }
        true
    }

    pub fn biome(&self, x: i32, y: i32, z: i32) -> Option<BiomeId> {
        let section = self.dimension.section_index(y)?;
        let column = self.columns.get(&(x >> 4, z >> 4))?;
        let local_y = (y - self.dimension.min_y) as usize & 15;
        Some(column.biomes.get(section)?.get(
            ((x & 15) >> 2) as usize,
            local_y >> 2,
            ((z & 15) >> 2) as usize,
        ))
    }

    pub fn sky_light(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        let (section, local_y) = self.dimension.light_section_index(y)?;
        let column = self.columns.get(&(x >> 4, z >> 4))?;
        if section >= column.sky_light.len() {
            return None;
        }
        let (light, layer) = self.sky_source(column, section);
        Some(light.get(
            (x & 15) as usize,
            layer.unwrap_or(local_y),
            (z & 15) as usize,
        ))
    }

    /// Writes down what an absent sky section reads, so that single cells of it can be changed.
    pub(crate) fn materialise_sky(&mut self, key: (i32, i32), section: usize) {
        let Some(column) = self.columns.get(&key) else {
            return;
        };
        if !matches!(column.sky_light.get(section), Some(LightSection::Absent)) {
            return;
        }
        let (source, layer) = self.sky_source(column, section);
        let mut levels = [0; SECTION_BLOCKS];
        source.levels(&mut levels);
        if let Some(layer) = layer {
            repeat_layer(&mut levels, layer);
        }
        let filled = LightSection::from_levels(&levels);
        if let Some(column) = self.columns.get_mut(&key) {
            column.sky_light[section] = filled;
        }
    }

    pub fn block_light(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        let (section, local_y) = self.dimension.light_section_index(y)?;
        let column = self.columns.get(&(x >> 4, z >> 4))?;
        Some(
            column
                .block_light
                .get(section)?
                .get((x & 15) as usize, local_y, (z & 15) as usize),
        )
    }

    pub fn block_entity(&self, x: i32, y: i32, z: i32) -> Option<&BlockEntityEntry> {
        let column = self.columns.get(&(x >> 4, z >> 4))?;
        column
            .block_entities
            .get(&((x & 15) as u8, y, (z & 15) as u8))
    }

    /// The block entities within `radius` blocks (horizontally) of `x`, `z`, with their positions.
    pub fn block_entities_near(
        &self,
        x: f64,
        z: f64,
        radius: f64,
    ) -> impl Iterator<Item = ([i32; 3], &BlockEntityEntry)> {
        let min = (
            ((x - radius).floor() as i32) >> 4,
            ((z - radius).floor() as i32) >> 4,
        );
        let max = (
            ((x + radius).floor() as i32) >> 4,
            ((z + radius).floor() as i32) >> 4,
        );
        (min.0..=max.0).flat_map(move |cx| {
            (min.1..=max.1).flat_map(move |cz| {
                self.columns
                    .get(&(cx, cz))
                    .into_iter()
                    .flat_map(move |column| {
                        column
                            .block_entities
                            .iter()
                            .map(move |(&(lx, y, lz), entry)| {
                                (
                                    [(cx << 4) + i32::from(lx), y, (cz << 4) + i32::from(lz)],
                                    entry,
                                )
                            })
                    })
            })
        })
    }

    pub fn set_block_entity(&mut self, packet: &BlockEntityData) -> bool {
        let pos = packet.location;
        let Some(column) = self.columns.get_mut(&(pos.x >> 4, pos.z >> 4)) else {
            return false;
        };
        column.block_entities.insert(
            ((pos.x & 15) as u8, pos.y, (pos.z & 15) as u8),
            BlockEntityEntry {
                kind: packet.kind,
                data: packet.data.clone(),
            },
        );
        true
    }

    pub fn apply_block_update(&mut self, update: &BlockUpdate) -> Result<bool, WorldError> {
        let state = BlockState::try_from(update.block_state).map_err(|_| WorldError::BadState)?;
        Ok(self.set_block(
            update.location.x,
            update.location.y,
            update.location.z,
            state,
        ))
    }

    pub fn apply_section_blocks_update(&mut self, update: &SectionBlocksUpdate) -> usize {
        self.apply_section_blocks_update_unless(update, |_, _| false)
    }

    /// Applies the update except for the blocks `held` keeps for itself.
    pub fn apply_section_blocks_update_unless(
        &mut self,
        update: &SectionBlocksUpdate,
        mut held: impl FnMut([i32; 3], BlockState) -> bool,
    ) -> usize {
        let Some(base) = update.section.y.checked_mul(16) else {
            return 0;
        };
        let Some(index) = self.dimension.section_index(base) else {
            return 0;
        };
        let Some(column) = self.columns.get_mut(&(update.section.x, update.section.z)) else {
            return 0;
        };
        let origin = [
            update.section.x.wrapping_mul(16),
            base,
            update.section.z.wrapping_mul(16),
        ];
        let mut states = match column.sections.get(index) {
            Some(section) if update.records.len() >= MANY_CHANGES => Some(section.states()),
            _ => None,
        };
        for change in &update.records {
            let [x, y, z] = [change.x & 15, change.y & 15, change.z & 15];
            let at = [
                origin[0] + i32::from(x),
                origin[1] + i32::from(y),
                origin[2] + i32::from(z),
            ];
            if held(at, change.state) {
                continue;
            }
            let i = cell(usize::from(x), usize::from(y), usize::from(z));
            let old = if let Some(states) = &mut states {
                std::mem::replace(&mut states[i], change.state)
            } else if let Some(section) = column.sections.get_mut(index) {
                let old = section.at(i);
                section.set(usize::from(x), usize::from(y), usize::from(z), change.state);
                old
            } else {
                break;
            };
            Self::track(&self.tracked, column, (x, at[1], z), old, change.state);
            if old != change.state {
                self.moving.retain(|block| block.at != at);
            }
            if self.light_tracking && light::matters(old, change.state) {
                self.light_changes.push(at);
            }
        }
        if let Some(states) = states
            && let Some(section) = column.sections.get_mut(index)
        {
            *section = Section::from_states(&states);
        }
        update.records.len()
    }

    pub fn apply_light_update(&mut self, update: &UpdateLight) -> Result<bool, WorldError> {
        let Some(column) = self.columns.get_mut(&(update.chunk_x, update.chunk_z)) else {
            return Ok(false);
        };
        let light = &update.light;
        // Checked up front so a bad packet leaves the column untouched while
        // the good path writes in place.
        if !light_layer_valid(&light.sky_mask, &light.sky)
            || !light_layer_valid(&light.block_mask, &light.block)
        {
            return Err(WorldError::BadLight);
        }
        apply_light_layer(
            &mut column.sky_light,
            &light.sky_mask,
            &light.empty_sky_mask,
            &light.sky,
        )?;
        apply_light_layer(
            &mut column.block_light,
            &light.block_mask,
            &light.empty_block_mask,
            &light.block,
        )?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::Packet;
    use mako_protocol::codec::{write_i16, write_i32, write_i64, write_u8, write_var_int};
    use mako_protocol::v774::play::{BlockPos, SectionBlockChange, SectionPos};

    use super::*;
    use crate::section::SMALL_PALETTE;

    fn single(out: &mut Vec<u8>, count: i16, state: i32) {
        write_i16(out, count);
        write_u8(out, 0);
        write_var_int(out, state);
        write_u8(out, 0);
        write_var_int(out, 0);
    }

    fn flat_bottom(out: &mut Vec<u8>) {
        write_i16(out, 1024);
        write_u8(out, 4);
        write_var_int(out, 4);
        for id in [0, 85, 10, 9] {
            write_var_int(out, id);
        }
        let layer_index = [1u64, 2, 2, 3];
        for long in 0..256 {
            let y = long * 16 / 256;
            let index = layer_index.get(y).copied().unwrap_or(0);
            let mut value = 0u64;
            for slot in 0..16 {
                value |= index << (slot * 4);
            }
            write_i64(out, value as i64);
        }
        write_u8(out, 2);
        write_var_int(out, 2);
        write_var_int(out, 12);
        write_var_int(out, 27);
        let mut biome_long = 0u64;
        for slot in 0..32 {
            biome_long |= ((slot & 1) as u64) << (slot * 2);
        }
        write_i64(out, biome_long as i64);
        write_i64(out, 0);
    }

    fn flat_chunk(x: i32, z: i32) -> ChunkData {
        flat_chunk_of(x, z, Dimension::OVERWORLD.sections())
    }

    fn flat_chunk_of(x: i32, z: i32, sections: usize) -> ChunkData {
        let mut bytes = vec![0x2c];
        write_i32(&mut bytes, x);
        write_i32(&mut bytes, z);
        write_var_int(&mut bytes, 0);
        let mut data = Vec::new();
        flat_bottom(&mut data);
        for _ in 1..sections {
            single(&mut data, 0, 0);
        }
        write_var_int(&mut bytes, data.len() as i32);
        bytes.extend_from_slice(&data);
        write_var_int(&mut bytes, 1);
        write_u8(&mut bytes, (5 << 4) | 9);
        write_i16(&mut bytes, -60);
        write_var_int(&mut bytes, 3);
        write_u8(&mut bytes, 0);

        write_var_int(&mut bytes, 1);
        write_i64(&mut bytes, (1i64 << 0) | (1i64 << 25));
        write_var_int(&mut bytes, 1);
        write_i64(&mut bytes, 1i64 << 1);
        write_var_int(&mut bytes, 0);
        write_var_int(&mut bytes, 0);

        write_var_int(&mut bytes, 2);
        write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
        bytes.extend(std::iter::repeat_n(0x33u8, LIGHT_ARRAY_BYTES));
        write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
        bytes.extend(std::iter::repeat_n(0xffu8, LIGHT_ARRAY_BYTES));

        let mut block_arr = vec![0u8; LIGHT_ARRAY_BYTES];
        block_arr[0] = 0x94;
        write_var_int(&mut bytes, 1);
        write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
        bytes.extend_from_slice(&block_arr);

        ChunkData::decode(&bytes).unwrap()
    }

    #[test]
    fn chunk_biomes_replace_the_loaded_columns_biomes_only() {
        use mako_protocol::v774::chunk::{ChunkBiomeData, ChunkBiomes, PalettedContainer};
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&flat_chunk(0, 0)).unwrap();
        let before = world.biome(1, -64, 1).unwrap();
        let single_seven = PalettedContainer::read(&mut [0u8, 7].as_slice(), 64, 4).unwrap();
        let packet = ChunkBiomes {
            chunks: vec![
                ChunkBiomeData {
                    x: 0,
                    z: 0,
                    biomes: vec![single_seven.clone()],
                },
                ChunkBiomeData {
                    x: 9,
                    z: 9,
                    biomes: vec![single_seven],
                },
            ],
        };
        assert_eq!(world.apply_chunk_biomes(&packet), vec![(0, 0)]);
        assert_eq!(world.biome(1, -64, 1), Some(7));
        assert_ne!(before, 7);
        // The second section was not in the packet and keeps its biome.
        assert_eq!(world.biome(1, -48, 1), Some(0));
    }

    #[test]
    fn a_flat_chunk_reads_back_by_world_position() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&flat_chunk(-1, 2)).unwrap();
        assert_eq!(world.len(), 1);
        assert_eq!(world.block(-16, -64, 32), Some(85));
        assert_eq!(world.block(-1, -63, 47), Some(10));
        assert_eq!(world.block(-8, -61, 40), Some(9));
        assert_eq!(world.block(-8, -60, 40), Some(AIR));
        assert_eq!(world.block(-8, 319, 40), Some(AIR));
        assert_eq!(world.block(-8, 320, 40), None);
        assert_eq!(world.block(-8, -65, 40), None);
        assert_eq!(world.block(0, -64, 32), None);
        let column = world.column(-1, 2).unwrap();
        assert!(
            matches!(column.sections[0], Section::Palette { ref palette, .. } if palette.len() == 4)
        );
        assert!(matches!(column.sections[1], Section::Uniform(AIR)));
        assert_eq!(world.biome(-16, -64, 32), Some(12));
        assert_eq!(world.biome(-12, -64, 32), Some(27));
        assert_eq!(world.biome(-8, -48, 40), Some(0));
        assert_eq!(world.sky_light(-16, -65, 32), Some(3));
        assert_eq!(world.sky_light(-16, -64, 32), Some(15));
        assert_eq!(world.sky_light(-16, 320, 32), Some(15));
        assert_eq!(world.sky_light(-16, 336, 32), None);
        assert_eq!(world.block_light(-16, -64, 32), Some(4));
        assert_eq!(world.block_light(-15, -64, 32), Some(9));
        assert_eq!(
            world.block_entity(-11, -60, 41),
            Some(&BlockEntityEntry {
                kind: 3,
                data: None
            })
        );
        assert!(world.unload(-1, 2));
        assert!(world.is_empty());
    }

    #[test]
    fn set_block_switches_storage_as_the_section_fills() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&flat_chunk(0, 0)).unwrap();
        assert!(world.set_block(3, 100, 4, 1));
        assert_eq!(world.block(3, 100, 4), Some(1));
        assert!(!world.set_block(16, 100, 4, 1));
        assert!(!world.set_block(3, 400, 4, 1));
        let mut states = Box::new([0u32; SECTION_BLOCKS]);
        for (i, s) in states.iter_mut().enumerate() {
            *s = i as u32;
        }
        let direct = Section::from_states(&states);
        assert!(matches!(direct, Section::Direct(_)));
        assert_eq!(direct.get(15, 15, 15), 4095);
        assert_eq!(
            Section::from_states(&Box::new([7; SECTION_BLOCKS])),
            Section::Uniform(7)
        );
    }

    /// The storage a section must use for these cells: the same variant and
    /// palette contents `from_states` picks, whatever order writes came in.
    pub(crate) fn assert_canonical(section: &Section, cells: &[BlockState; SECTION_BLOCKS]) {
        for (i, &want) in cells.iter().enumerate() {
            assert_eq!(section.get(i & 15, i >> 8, (i >> 4) & 15), want, "cell {i}");
        }
        let mut distinct: Vec<BlockState> = cells.to_vec();
        distinct.sort_unstable();
        distinct.dedup();
        match section {
            Section::Uniform(state) => assert_eq!(distinct, vec![*state]),
            Section::Palette { palette, .. } => {
                let mut sorted = palette.to_vec();
                sorted.sort_unstable();
                assert_eq!(sorted, distinct, "no missing or unused palette entries");
            }
            Section::Direct(_) => assert!(distinct.len() > SMALL_PALETTE),
        }
        assert_eq!(*section, Section::from_states(cells));
    }

    #[test]
    fn section_writes_keep_the_palette_exact() {
        let mut cells = [AIR; SECTION_BLOCKS];
        let mut section = Section::Uniform(AIR);
        let mut checks = 0u32;
        let mut put = |section: &mut Section, i: usize, state: BlockState| {
            section.set(i & 15, i >> 8, (i >> 4) & 15, state);
            cells[i] = state;
            // Every write early on, then a sample: a full check is slow.
            checks += 1;
            if checks < 64 || checks.is_multiple_of(97) || cells.iter().all(|&c| c == state) {
                assert_canonical(section, &cells);
            }
        };
        // Uniform to a two-entry palette, at the first cell and elsewhere.
        put(&mut section, 0, 5);
        put(&mut section, 0, AIR);
        assert!(matches!(section, Section::Uniform(AIR)));
        put(&mut section, 300, 5);
        // A state already in the palette; then the last use of a state goes.
        put(&mut section, 301, 5);
        put(&mut section, 300, AIR);
        put(&mut section, 301, AIR);
        assert!(matches!(section, Section::Uniform(AIR)));
        // A new state replacing the last use of another reuses its entry.
        put(&mut section, 7, 9);
        put(&mut section, 8, 10);
        put(&mut section, 7, 11);
        // Removing a middle entry renumbers the ones above it.
        put(&mut section, 9, 12);
        put(&mut section, 8, AIR);
        assert_eq!(section.get(9, 0, 0), 12);
        // A pseudo-random walk through many states, past the palette limit
        // and back.
        let mut seed = 0x2545_f491_u32;
        for step in 0..6_000u32 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let i = (seed as usize) % SECTION_BLOCKS;
            let state = if step < 4_000 { seed % 400 } else { seed % 3 };
            put(&mut section, i, state);
        }
        for i in 0..SECTION_BLOCKS {
            put(&mut section, i, 4);
        }
        assert!(matches!(section, Section::Uniform(4)));
    }

    #[test]
    fn a_chunk_decoded_elsewhere_loads_like_its_packet() {
        let packet = flat_chunk(3, -2);
        let mut world = World::new(Dimension::OVERWORLD);
        world.track_block_entities([9].into_iter().collect());
        world.load_chunk(&packet).unwrap();
        let mut other = World::new(Dimension::OVERWORLD);
        other.track_block_entities([9].into_iter().collect());
        let decoded = DecodedChunk::decode(&packet, Dimension::OVERWORLD).unwrap();
        assert_eq!((decoded.x, decoded.z), (3, -2));
        assert!(other.insert_chunk(decoded.clone()));
        assert_eq!(other.column(3, -2), world.column(3, -2));
        // A whole layer of tracked blocks, and the block entity the packet lists.
        assert_eq!(other.column(3, -2).unwrap().block_entities.len(), 257);
        assert_eq!(
            DecodedChunk::decode_owned(packet, Dimension::OVERWORLD).as_ref(),
            Ok(&decoded)
        );

        let mut nether = World::new(Dimension::NETHER);
        assert!(!nether.insert_chunk(decoded));
        assert!(nether.is_empty());
    }

    #[test]
    fn broken_section_data_is_named_before_bad_states_and_biomes() {
        let sections = Dimension::OVERWORLD.sections();
        let load = |blocks: i32, biome: i32, cut: usize| {
            let mut chunk = flat_chunk(0, 0);
            chunk.data.clear();
            for _ in 0..sections {
                chunk.data.extend([0, 0, 0]);
                write_var_int(&mut chunk.data, blocks);
                chunk.data.push(0);
                write_var_int(&mut chunk.data, biome);
            }
            chunk.data.truncate(chunk.data.len() - cut);
            World::new(Dimension::OVERWORLD).load_chunk(&chunk)
        };
        assert_eq!(load(1, 2, 0), Ok(()));
        assert_eq!(load(-1, -1, 0), Err(WorldError::BadState));
        assert_eq!(load(1, -1, 0), Err(WorldError::BadBiome));
        assert!(matches!(load(-1, -1, 1), Err(WorldError::Sections(_))));
    }

    #[test]
    fn a_chunk_that_is_too_low_is_refused_and_the_top_of_a_too_high_one_ignored() {
        let mut world = World::new(Dimension::OVERWORLD);
        assert!(matches!(
            world.load_chunk(&flat_chunk_of(0, 0, Dimension::NETHER.sections())),
            Err(WorldError::Sections(_))
        ));
        assert!(world.is_empty());
        let mut world = World::new(Dimension::NETHER);
        world.load_chunk(&flat_chunk(0, 0)).unwrap();
        assert!(!world.is_empty());
        assert_eq!(
            Dimension::from_min_y_height(-64, 384),
            Some(Dimension::OVERWORLD)
        );
        assert_eq!(Dimension::from_min_y_height(-3, 256), None);
        assert_eq!(Dimension::from_min_y_height(0, 0), None);
    }

    #[test]
    fn many_changes_at_once_do_what_single_ones_do() {
        for count in [1, MANY_CHANGES - 1, MANY_CHANGES, 1500] {
            let mut together = World::new(Dimension::OVERWORLD);
            together.track_light_changes();
            together.track_block_entities([77].into_iter().collect());
            together.load_chunk(&flat_chunk(-1, 2)).unwrap();
            let mut single = together.clone();
            let records: Vec<SectionBlockChange> = (0..count as u32)
                .map(|i| SectionBlockChange {
                    x: (i * 7 % 16) as u8,
                    y: (i * 5 % 16) as u8,
                    z: (i / 3 % 16) as u8,
                    state: [77, 1, 0, 3, 20, 85][i as usize * 11 % 6],
                })
                .collect();
            for change in &records {
                assert!(single.set_block(
                    -16 + i32::from(change.x),
                    -64 + i32::from(change.y),
                    32 + i32::from(change.z),
                    change.state,
                ));
            }
            let updated = together.apply_section_blocks_update(&SectionBlocksUpdate {
                section: SectionPos { x: -1, y: -4, z: 2 },
                records,
            });
            assert_eq!(updated, count);
            assert_eq!(together.column(-1, 2), single.column(-1, 2));
            assert_eq!(together.light_changes, single.light_changes);
        }
    }

    #[test]
    fn a_bad_light_update_leaves_the_column_unchanged() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&flat_chunk(0, 0)).unwrap();
        let before = (world.sky_light(0, -64, 0), world.block_light(0, -64, 0));
        // A valid sky layer next to a block layer with a short array.
        let result = world.apply_light_update(&UpdateLight {
            chunk_x: 0,
            chunk_z: 0,
            light: LightData {
                sky_mask: vec![1i64 << 1],
                block_mask: vec![1i64 << 1],
                sky: vec![vec![0xFF; LIGHT_ARRAY_BYTES]],
                block: vec![vec![0xFF; 16]],
                ..LightData::default()
            },
        });
        assert!(matches!(result, Err(WorldError::BadLight)));
        assert_eq!(
            (world.sky_light(0, -64, 0), world.block_light(0, -64, 0)),
            before
        );
    }

    #[test]
    fn light_update_section_ys_follow_all_four_masks() {
        let light = LightData {
            sky_mask: vec![1i64 << 1],
            block_mask: vec![1i64 << 5],
            empty_sky_mask: vec![1i64 << 25 | 1],
            empty_block_mask: vec![1i64 << 5 | 1i64 << 40],
            ..LightData::default()
        };
        let ys: Vec<i32> = Dimension::OVERWORLD
            .light_update_section_ys(&light)
            .collect();
        // Bit 0 is the light section below the world (-5), bit 25 the one
        // above it (20); bit 40 lies past the column and is ignored.
        assert_eq!(ys, vec![-5, -4, 0, 20]);
        assert_eq!(
            Dimension::OVERWORLD
                .light_update_section_ys(&LightData::default())
                .count(),
            0
        );
    }

    #[test]
    fn placed_blocks_get_the_block_entity_the_client_makes_itself() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&flat_chunk(0, 0)).unwrap();
        world.track_block_entities([77, 78].into_iter().collect());
        let count = |world: &World| world.block_entities_near(8.0, 8.0, 4.0).count();
        let before = count(&world);
        assert!(world.set_block(3, 70, 3, 77));
        assert!(world.block_entity(3, 70, 3).is_some());
        // Turning the same block keeps one; breaking it takes it away.
        world.set_block(3, 70, 3, 78);
        assert_eq!(count(&world), before + 1);
        world.set_block(3, 70, 3, 1);
        assert_eq!(count(&world), before);
    }

    #[test]
    fn updates_and_light_patches_keep_world_state_current() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&flat_chunk(-1, 2)).unwrap();

        assert!(
            world
                .apply_block_update(&BlockUpdate {
                    location: BlockPos {
                        x: -10,
                        y: -60,
                        z: 40,
                    },
                    block_state: 77,
                })
                .unwrap()
        );
        assert_eq!(world.block(-10, -60, 40), Some(77));
        assert!(matches!(
            world.apply_block_update(&BlockUpdate {
                location: BlockPos { x: 0, y: 0, z: 0 },
                block_state: -1,
            }),
            Err(WorldError::BadState)
        ));

        let updated = world.apply_section_blocks_update(&SectionBlocksUpdate {
            section: SectionPos { x: -1, y: -4, z: 2 },
            records: vec![
                SectionBlockChange {
                    x: 2,
                    y: 4,
                    z: 8,
                    state: 555,
                },
                SectionBlockChange {
                    x: 15,
                    y: 15,
                    z: 15,
                    state: 999,
                },
            ],
        });
        assert_eq!(updated, 2);
        assert_eq!(world.block(-14, -60, 40), Some(555));
        assert_eq!(world.block(-1, -49, 47), Some(999));

        assert!(world.set_block_entity(&BlockEntityData {
            location: BlockPos {
                x: -14,
                y: -60,
                z: 40,
            },
            kind: 8,
            data: Some(Nbt::String("sign".into())),
        }));
        assert_eq!(
            world.block_entity(-14, -60, 40),
            Some(&BlockEntityEntry {
                kind: 8,
                data: Some(Nbt::String("sign".into())),
            })
        );

        let light_ok = world
            .apply_light_update(&UpdateLight {
                chunk_x: -1,
                chunk_z: 2,
                light: LightData {
                    sky_mask: vec![1i64 << 1],
                    empty_sky_mask: vec![1i64 << 25],
                    sky: vec![vec![0x77; LIGHT_ARRAY_BYTES]],
                    ..LightData::default()
                },
            })
            .unwrap();
        assert!(light_ok);
        assert_eq!(world.sky_light(-16, -65, 32), Some(3));
        assert_eq!(world.sky_light(-16, -64, 32), Some(7));
        assert_eq!(world.sky_light(-16, 320, 32), Some(0));

        assert!(matches!(
            world.apply_light_update(&UpdateLight {
                chunk_x: -1,
                chunk_z: 2,
                light: LightData {
                    sky_mask: vec![1i64 << 1],
                    ..LightData::default()
                },
            }),
            Err(WorldError::BadLight)
        ));

        world.reset(Dimension::END);
        assert_eq!(world.dimension, Dimension::END);
        assert!(world.is_empty());
    }
}
