use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use mako_protocol::codec::{write_i16, write_i64, write_u8, write_var_int};
use mako_protocol::v774::chunk::{ChunkData, LIGHT_ARRAY_BYTES, LightData, SECTION_BLOCKS};
use mako_protocol::v774::nbt::Nbt;
use mako_world_v774::light::LightTable;
use mako_world_v774::{AIR, BlockRegistry, BlockRenderClass, BlockState, Dimension, Section};
use rustc_hash::{FxHashMap, FxHashSet};

use super::block_data::{BlockDataStore, COMMAND_BLOCK, kind_of};
use super::block_entities::BlockEntities;
use super::chests::BlockKey;
use super::registries::BIOME_NAMES;
use super::terrain_vanilla::VanillaFiles;
use crate::save::SaveError;

const DIRECT_BITS: u8 = 15;
const MAX_INDIRECT_PALETTE: usize = 256;
const HEIGHTMAP_WORLD_SURFACE: i32 = 1;
const HEIGHTMAP_MOTION_BLOCKING: i32 = 4;
const COLUMN_CELLS: usize = 256;
const FALLBACK_BEDROCK: BlockState = 85;
const FALLBACK_DIRT: BlockState = 10;
const FALLBACK_GRASS: BlockState = 9;
const FALLBACK_STONE: BlockState = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlatBlocks {
    pub bedrock: BlockState,
    pub dirt: BlockState,
    pub grass: BlockState,
    pub stone: BlockState,
}

impl Default for FlatBlocks {
    fn default() -> Self {
        Self {
            bedrock: FALLBACK_BEDROCK,
            dirt: FALLBACK_DIRT,
            grass: FALLBACK_GRASS,
            stone: FALLBACK_STONE,
        }
    }
}

impl FlatBlocks {
    pub fn from_registry(registry: &BlockRegistry) -> Self {
        let fallback = Self::default();
        let pick =
            |name: &str, fallback: BlockState| registry.default_state(name).unwrap_or(fallback);
        Self {
            bedrock: pick("minecraft:bedrock", fallback.bedrock),
            dirt: pick("minecraft:dirt", fallback.dirt),
            grass: pick("minecraft:grass_block", fallback.grass),
            stone: pick("minecraft:stone", fallback.stone),
        }
    }

    pub fn classic_layers(self) -> Vec<(BlockState, u32)> {
        vec![(self.bedrock, 1), (self.dirt, 2), (self.grass, 1)]
    }
}

pub struct FlatWorld {
    dimension: Dimension,
    layers: Vec<(BlockState, u32)>,
    chunks: FxHashMap<(i32, i32), Vec<Section>>,
    opacity: Option<LightOpacity>,
    lit: LitChunks,
    /// Columns that differ, or once differed, from the generator: never dropped.
    edited: FxHashSet<(i32, i32)>,
    /// Columns changed since the last [`Self::take_unsaved`].
    unsaved: FxHashSet<(i32, i32)>,
}

impl FlatWorld {
    pub fn new(dimension: Dimension, layers: Vec<(BlockState, u32)>) -> Self {
        Self {
            dimension,
            layers,
            chunks: FxHashMap::default(),
            opacity: None,
            lit: LitChunks::default(),
            edited: FxHashSet::default(),
            unsaved: FxHashSet::default(),
        }
    }

    pub fn classic(blocks: FlatBlocks) -> Self {
        Self::new(Dimension::OVERWORLD, blocks.classic_layers())
    }

    pub fn dimension(&self) -> Dimension {
        self.dimension
    }

    pub fn surface_y(&self) -> i32 {
        let height: u32 = self.layers.iter().map(|&(_, n)| n).sum();
        self.dimension.min_y + height as i32
    }

    pub fn loaded_chunks(&self) -> usize {
        self.chunks.len()
    }

    fn generate(&self) -> Vec<Section> {
        let mut sections = Vec::with_capacity(self.dimension.sections());
        for section in 0..self.dimension.sections() {
            let base = self.dimension.min_y + (section as i32) * 16;
            let mut states = Box::new([AIR; SECTION_BLOCKS]);
            for local_y in 0..16usize {
                let state = self.layer_state(base + local_y as i32);
                let start = local_y << 8;
                states[start..start + 256].fill(state);
            }
            sections.push(Section::from_states(&states));
        }
        sections
    }

    fn layer_state(&self, y: i32) -> BlockState {
        let mut bottom = self.dimension.min_y;
        for &(state, count) in &self.layers {
            let top = bottom + count as i32;
            if y >= bottom && y < top {
                return state;
            }
            bottom = top;
        }
        AIR
    }

    fn column_mut(&mut self, cx: i32, cz: i32) -> &mut Vec<Section> {
        if !self.chunks.contains_key(&(cx, cz)) {
            let sections = self.generate();
            self.chunks.insert((cx, cz), sections);
        }
        self.chunks.entry((cx, cz)).or_default()
    }

    fn section_index(&self, y: i32) -> Option<usize> {
        let offset = u32::try_from(y.checked_sub(self.dimension.min_y)?).ok()?;
        (offset < self.dimension.height).then_some((offset / 16) as usize)
    }

    pub(super) fn column(&mut self, cx: i32, cz: i32) -> &[Section] {
        if !self.chunks.contains_key(&(cx, cz)) {
            self.column_mut(cx, cz);
        }
        self.chunks
            .get(&(cx, cz))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn block(&mut self, x: i32, y: i32, z: i32) -> Option<BlockState> {
        let index = self.section_index(y)?;
        let local_y = (y - self.dimension.min_y) as usize & 15;
        let key = (x >> 4, z >> 4);
        let column = match self.chunks.get(&key) {
            Some(column) => column,
            None => self.column_mut(key.0, key.1),
        };
        Some(
            column
                .get(index)?
                .get((x & 15) as usize, local_y, (z & 15) as usize),
        )
    }

    pub fn set_block(&mut self, x: i32, y: i32, z: i32, state: BlockState) -> bool {
        let Some(index) = self.section_index(y) else {
            return false;
        };
        let local_y = (y - self.dimension.min_y) as usize & 15;
        self.lit.forget((x >> 4, z >> 4));
        self.unsaved.insert((x >> 4, z >> 4));
        self.edited.insert((x >> 4, z >> 4));
        let column = self.column_mut(x >> 4, z >> 4);
        match column.get_mut(index) {
            Some(section) => {
                section.set((x & 15) as usize, local_y, (z & 15) as usize, state);
                true
            }
            None => false,
        }
    }

    pub fn chunk_packet(&mut self, cx: i32, cz: i32) -> ChunkData {
        let dimension = self.dimension;
        self.column_mut(cx, cz);
        let sections = &self.chunks[&(cx, cz)];
        let table = self.opacity.as_ref();
        encode_chunk(dimension, cx, cz, sections, &|state| {
            opacity_of(table, &[], state)
        })
    }

    pub fn set_light_opacity(&mut self, opacity: LightOpacity) {
        self.opacity = Some(opacity);
    }

    /// Sky light in a cell, 0 to 15; above the world it is 15.
    pub fn sky_light(&mut self, x: i32, y: i32, z: i32) -> u8 {
        let Some(height) = self
            .section_index(y)
            .map(|_| (y - self.dimension.min_y) as usize)
        else {
            return if y < self.dimension.min_y { 0 } else { 15 };
        };
        self.column_mut(x >> 4, z >> 4);
        let table = self.opacity.as_ref();
        let sections = &self.chunks[&(x >> 4, z >> 4)];
        self.lit.level(x, height, z, sections, &|state| {
            opacity_of(table, &[], state)
        })
    }

    pub fn chunk_positions(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.chunks.keys().copied()
    }

    fn evict_unedited(&mut self, near: &dyn Fn((i32, i32)) -> bool) {
        self.chunks
            .retain(|key, _| near(*key) || self.edited.contains(key));
    }

    fn take_unsaved(&mut self) -> Vec<(i32, i32)> {
        std::mem::take(&mut self.unsaved).into_iter().collect()
    }

    pub fn chunk_diff(&self, cx: i32, cz: i32) -> Option<Vec<(u8, Section)>> {
        let column = self.chunks.get(&(cx, cz))?;
        let pristine = self.generate();
        let mut sections = Vec::new();
        for (y, (actual, generated)) in column.iter().zip(pristine.iter()).enumerate() {
            if actual != generated {
                sections.push((y as u8, actual.clone()));
            }
        }
        Some(sections)
    }

    pub fn apply_chunk(&mut self, cx: i32, cz: i32, sections: &[(u8, Section)]) -> bool {
        if sections
            .iter()
            .any(|&(y, _)| usize::from(y) >= self.dimension.sections())
        {
            return false;
        }
        self.lit.forget((cx, cz));
        let fresh = !self.chunks.contains_key(&(cx, cz));
        let column = self.column_mut(cx, cz);
        // A column that will diff to exactly what was loaded needs no new diff at the next save.
        let as_saved = fresh
            && !sections.is_empty()
            && sections
                .iter()
                .all(|(y, section)| column[usize::from(*y)] != *section);
        for &(y, ref section) in sections {
            column[usize::from(y)] = section.clone();
        }
        if !as_saved {
            self.unsaved.insert((cx, cz));
        }
        if !sections.is_empty() {
            self.edited.insert((cx, cz));
        }
        true
    }
}

fn bits_for(max_value: usize) -> u8 {
    (usize::BITS - max_value.leading_zeros()).max(1) as u8
}

fn packed_longs(
    bits: u8,
    mut values: impl Iterator<Item = u64>,
    entries: usize,
) -> impl Iterator<Item = i64> {
    let per_long = 64 / usize::from(bits);
    (0..entries.div_ceil(per_long)).map(move |_| {
        let mut long = 0u64;
        for slot in 0..per_long {
            let Some(value) = values.next() else { break };
            long |= value << (slot * usize::from(bits));
        }
        long as i64
    })
}

fn write_packed(out: &mut Vec<u8>, bits: u8, values: impl Iterator<Item = u64>, entries: usize) {
    for long in packed_longs(bits, values, entries) {
        write_i64(out, long);
    }
}
/// The states of a palette section in the order its cells first use them, and where each of the
/// section's palette indices went.
pub(super) fn first_use_order(
    palette: &[BlockState],
    indices: &[u8; SECTION_BLOCKS],
) -> (Vec<BlockState>, [u16; MAX_INDIRECT_PALETTE]) {
    let mut order: Vec<BlockState> = Vec::with_capacity(palette.len());
    let mut remap = [u16::MAX; MAX_INDIRECT_PALETTE];
    for &index in indices {
        let index = usize::from(index);
        if remap[index] == u16::MAX {
            let state = palette[index];
            let at = order.iter().position(|&s| s == state).unwrap_or_else(|| {
                order.push(state);
                order.len() - 1
            });
            remap[index] = at as u16;
        }
    }
    (order, remap)
}

fn write_palette(out: &mut Vec<u8>, palette: &[BlockState]) -> u8 {
    let bits = bits_for(palette.len() - 1).max(4);
    write_u8(out, bits);
    write_var_int(out, palette.len() as i32);
    for &state in palette {
        write_var_int(out, state as i32);
    }
    bits
}

fn write_block_container(out: &mut Vec<u8>, section: &Section) -> i16 {
    match section {
        Section::Uniform(state) => {
            write_u8(out, 0);
            write_var_int(out, *state as i32);
            if *state == AIR {
                0
            } else {
                SECTION_BLOCKS as i16
            }
        }
        Section::Palette { palette, cells } => {
            let mut indices = [0; SECTION_BLOCKS];
            cells.unpack(&mut indices);
            let (order, remap) = first_use_order(palette, &indices);
            let bits = write_palette(out, &order);
            write_packed(
                out,
                bits,
                indices.iter().map(|&i| u64::from(remap[usize::from(i)])),
                SECTION_BLOCKS,
            );
            indices
                .iter()
                .filter(|&&i| palette[usize::from(i)] != AIR)
                .count() as i16
        }
        Section::Direct(_) => write_direct_container(out, section),
    }
}

fn write_direct_container(out: &mut Vec<u8>, section: &Section) -> i16 {
    let states = section.states();
    let non_air = states.iter().filter(|&&s| s != AIR).count() as i16;
    let mut palette: Vec<BlockState> = Vec::new();
    let mut lookup: HashMap<BlockState, u64> = HashMap::new();
    let mut overflow = false;
    for &state in states.iter() {
        if let Entry::Vacant(slot) = lookup.entry(state) {
            if palette.len() == MAX_INDIRECT_PALETTE {
                overflow = true;
                break;
            }
            slot.insert(palette.len() as u64);
            palette.push(state);
        }
    }
    if overflow {
        write_u8(out, DIRECT_BITS);
        write_packed(
            out,
            DIRECT_BITS,
            states.iter().map(|&s| u64::from(s)),
            SECTION_BLOCKS,
        );
    } else {
        let bits = write_palette(out, &palette);
        write_packed(out, bits, states.iter().map(|s| lookup[s]), SECTION_BLOCKS);
    }
    non_air
}

fn column_tops(dimension: Dimension, sections: &[Section]) -> [i32; COLUMN_CELLS] {
    let mut tops = [i32::MIN; COLUMN_CELLS];
    for (index, section) in sections.iter().enumerate().rev() {
        let base = dimension.min_y + (index as i32) * 16;
        if matches!(section, Section::Uniform(AIR)) {
            continue;
        }
        for z in 0..16 {
            for x in 0..16 {
                let cell = (z << 4) | x;
                if tops[cell] != i32::MIN {
                    continue;
                }
                for y in (0..16).rev() {
                    if section.get(x, y, z) != AIR {
                        tops[cell] = base + y as i32;
                        break;
                    }
                }
            }
        }
    }
    tops
}

fn heightmap(dimension: Dimension, tops: &[i32; COLUMN_CELLS]) -> Vec<i64> {
    packed_longs(
        bits_for(dimension.height as usize),
        tops.iter().map(|&top| {
            if top == i32::MIN {
                0
            } else {
                (top + 1 - dimension.min_y) as u64
            }
        }),
        COLUMN_CELLS,
    )
    .collect()
}
/// How much sky light a block state takes away, from 0 (air) to 15 (solid), and [`SHAPED`].
pub type LightOpacity = Arc<[u8]>;

/// Marks a state in [`LightOpacity`] that can stop light by its shape, like a slab or stairs.
const SHAPED: u8 = 0x80;

/// Opacity per block state, as the real client has it. A registry that is not the game's own goes
/// by what its blocks look like: air and cutout blocks (plants, glass, torches) let sky light
/// through, leaves, liquids and translucent blocks take one level per block as the Minecraft Wiki
/// describes, everything else stops it.
pub fn light_opacity(registry: &BlockRegistry) -> LightOpacity {
    let table = LightTable::get();
    if table.covers(registry.state_count()) {
        return (0..registry.state_count() as BlockState)
            .map(|state| opacity_in(table, state))
            .collect();
    }
    (0..registry.state_count() as BlockState)
        .map(|state| match registry.render_class(state) {
            BlockRenderClass::Air => 0,
            BlockRenderClass::Cutout => {
                if registry
                    .short_name(state)
                    .is_some_and(|name| name.ends_with("_leaves"))
                {
                    1
                } else {
                    0
                }
            }
            BlockRenderClass::Liquid | BlockRenderClass::Translucent => 1,
            BlockRenderClass::Opaque => 15,
        })
        .collect()
}

fn opacity_in(table: &LightTable, state: BlockState) -> u8 {
    let profile = table.profile(state);
    profile.dampening | if profile.shaped() { SHAPED } else { 0 }
}

pub(super) fn opacity_of(
    table: Option<&LightOpacity>,
    extra: &[BlockState],
    state: BlockState,
) -> u8 {
    match table.and_then(|table| table.get(state as usize)) {
        Some(&opacity) => opacity,
        None if state == AIR => 0,
        None if extra.contains(&state) => 1,
        None => 15,
    }
}

/// Sky light of chunks already asked about, so that a block change is all that costs another run.
#[derive(Debug, Default)]
pub(super) struct LitChunks(FxHashMap<(i32, i32), Vec<LitSection>>);

/// One section's light nibbles, kept as one byte when they are all the same (open sky, deep
/// underground).
#[derive(Debug)]
enum LitSection {
    Uniform(u8),
    Cells(Box<[u8]>),
}

impl LitSection {
    fn new(pairs: Vec<u8>) -> Self {
        match pairs.first() {
            Some(&first) if pairs.iter().all(|&pair| pair == first) => Self::Uniform(first),
            _ => Self::Cells(pairs.into_boxed_slice()),
        }
    }
}

const LIT_CHUNKS: usize = 256;

impl LitChunks {
    pub(super) fn forget(&mut self, chunk: (i32, i32)) {
        self.0.remove(&chunk);
    }

    /// The level `height` blocks above the bottom of the world.
    pub(super) fn level(
        &mut self,
        x: i32,
        height: usize,
        z: i32,
        sections: &[Section],
        opacity: &dyn Fn(BlockState) -> u8,
    ) -> u8 {
        let key = (x >> 4, z >> 4);
        if self.0.len() >= LIT_CHUNKS && !self.0.contains_key(&key) {
            self.0.clear();
        }
        let lit = self.0.entry(key).or_insert_with(|| {
            sky_arrays(sections, opacity)
                .into_iter()
                .map(LitSection::new)
                .collect()
        });
        let cell = (height & 15) << 8 | ((z & 15) << 4 | (x & 15)) as usize;
        let pair = lit.get(height >> 4).and_then(|section| match section {
            LitSection::Uniform(pair) => Some(*pair),
            LitSection::Cells(cells) => cells.get(cell / 2).copied(),
        });
        pair.map_or(15, |pair| pair >> (cell % 2 * 4) & 15)
    }
}

/// Whether light stops between two blocks by their shape, in a direction of [`LightTable::seals`].
fn sealed(from: (BlockState, u8), to: (BlockState, u8), dir: usize) -> bool {
    (from.1 | to.1) & SHAPED != 0 && LightTable::get().seals(from.0, to.0, dir)
}

/// Sky light: straight down each column to the first block that takes some of it, then on from
/// there, down as well, a level less with each block. All within the chunk (a neighbouring chunk's
/// light does not come over the border).
fn sky_arrays(sections: &[Section], opacity: &dyn Fn(BlockState) -> u8) -> Vec<Vec<u8>> {
    let height = sections.len() * 16;
    let mut levels = vec![0u8; height * 256];
    let mut shaded_below = 0;
    for z in 0..16usize {
        for x in 0..16usize {
            let mut above = (AIR, 0);
            'column: for (index, section) in sections.iter().enumerate().rev() {
                let all_air = matches!(section, Section::Uniform(AIR));
                for y in (0..16usize).rev() {
                    if !all_air || above.1 != 0 {
                        let state = section.get(x, y, z);
                        let here = (state, opacity(state));
                        let taken = here.1 & !SHAPED;
                        let closed = sealed(above, here, 0);
                        if taken != 0 || closed {
                            if !closed {
                                levels[((index * 16 + y) << 8) | (z << 4) | x] = 15 - taken;
                            }
                            shaded_below = shaded_below.max(index * 16 + y + 1);
                            break 'column;
                        }
                        above = here;
                    }
                    levels[((index * 16 + y) << 8) | (z << 4) | x] = 15;
                }
            }
        }
    }
    spread(sections, opacity, &mut levels, shaded_below);
    levels
        .as_chunks::<SECTION_BLOCKS>()
        .0
        .iter()
        .map(|cells| {
            let pairs = cells.as_chunks::<2>().0;
            pairs.iter().map(|[low, high]| low | high << 4).collect()
        })
        .collect()
}

/// Lets light flow from each cell below `top` into darker neighbours, one level lost per block.
fn spread(sections: &[Section], opacity: &dyn Fn(BlockState) -> u8, levels: &mut [u8], top: usize) {
    let block = |cell: usize| {
        let state = sections[cell >> 12].get(cell & 15, (cell >> 8) & 15, (cell >> 4) & 15);
        (state, opacity(state))
    };
    let mut queue: Vec<usize> = (0..(top * 256).min(levels.len()))
        .filter(|&cell| levels[cell] > 1)
        .collect();
    while let Some(cell) = queue.pop() {
        let level = levels[cell];
        let (x, z, y) = (cell & 15, (cell >> 4) & 15, cell >> 8);
        let next = [
            (y > 0).then(|| cell - 256),
            (cell + 256 < levels.len()).then(|| cell + 256),
            (z > 0).then(|| cell - 16),
            (z < 15).then(|| cell + 16),
            (x > 0).then(|| cell - 1),
            (x < 15).then(|| cell + 1),
        ];
        for (dir, next) in next.into_iter().enumerate() {
            let Some(next) = next.filter(|&next| levels[next] + 1 < level) else {
                continue;
            };
            let to = block(next);
            let reaches = level.saturating_sub((to.1 & !SHAPED).max(1));
            if reaches > levels[next] && !sealed(block(cell), to, dir) {
                levels[next] = reaches;
                queue.push(next);
            }
        }
    }
}

fn chunk_sky_light(
    dimension: Dimension,
    sections: &[Section],
    opacity: &dyn Fn(BlockState) -> u8,
) -> LightData {
    light_data(dimension, sky_arrays(sections, opacity))
}

fn light_data(dimension: Dimension, mut sky: Vec<Vec<u8>>) -> LightData {
    let light_sections = dimension.light_sections();
    let all_bits = if light_sections >= 64 {
        -1
    } else {
        ((1u64 << light_sections) - 1) as i64
    };
    let sky_mask = all_bits & !1;
    sky.push(vec![0xff; LIGHT_ARRAY_BYTES]);
    LightData {
        sky_mask: vec![sky_mask],
        block_mask: vec![0],
        empty_sky_mask: vec![1],
        empty_block_mask: vec![all_bits],
        sky,
        block: Vec::new(),
    }
}

/// `MAKO_CHUNK_EVICT=0` keeps every generated column in memory.
fn evicts() -> bool {
    static EVICTS: OnceLock<bool> = OnceLock::new();
    *EVICTS.get_or_init(|| std::env::var_os("MAKO_CHUNK_EVICT").is_none_or(|v| v != "0"))
}

pub struct ServerWorld {
    ground: Ground,
    block_data: BlockDataStore,
    registry: Option<Arc<BlockRegistry>>,
    block_entities: BlockEntities,
    /// The blocks that changed since the last look at them.
    changed: Vec<BlockKey>,
    /// The world has a block data file that this version cannot read and must not replace.
    foreign_block_data: bool,
}

#[allow(clippy::large_enum_variant)] // one world per server, boxing buys nothing
enum Ground {
    Flat(FlatWorld),
    Generated(super::terrain::TerrainWorld),
}

impl From<Ground> for ServerWorld {
    fn from(ground: Ground) -> Self {
        Self {
            ground,
            block_data: BlockDataStore::default(),
            registry: None,
            block_entities: BlockEntities::default(),
            changed: Vec::new(),
            foreign_block_data: false,
        }
    }
}

impl ServerWorld {
    pub fn flat(dimension: Dimension, blocks: FlatBlocks) -> Self {
        Ground::Flat(FlatWorld::new(dimension, blocks.classic_layers())).into()
    }

    pub fn generated(
        dimension: Dimension,
        blocks: super::terrain::TerrainBlocks,
        seed: i64,
    ) -> Self {
        let world = super::terrain::TerrainWorld::new(dimension, blocks, seed);
        Ground::Generated(world).into()
    }

    /// A generated world of the current generator.
    pub fn generated_current(dimension: Dimension, registry: &BlockRegistry, seed: i64) -> Self {
        let world = super::terrain::TerrainWorld::current(dimension, registry, seed);
        Ground::Generated(world).into()
    }

    pub(super) fn generated_vanilla(
        dimension: Dimension,
        files: &VanillaFiles,
        registry: &BlockRegistry,
        seed: i64,
    ) -> Result<Self, String> {
        let world = super::terrain::TerrainWorld::vanilla(dimension, files, registry, seed)?;
        Ok(Ground::Generated(world).into())
    }

    pub fn is_flat(&self) -> bool {
        matches!(self.ground, Ground::Flat(_))
    }

    pub(super) fn hashed_seed(&self) -> i64 {
        match &self.ground {
            Ground::Flat(_) => 0,
            Ground::Generated(world) => world.hashed_seed(),
        }
    }

    pub fn set_light_opacity(&mut self, opacity: LightOpacity) {
        match &mut self.ground {
            Ground::Flat(world) => world.set_light_opacity(opacity),
            Ground::Generated(world) => world.set_light_opacity(opacity),
        }
    }

    pub fn dimension(&self) -> Dimension {
        match &self.ground {
            Ground::Flat(world) => world.dimension(),
            Ground::Generated(world) => world.dimension(),
        }
    }

    /// The biome of a column, as its number in `BIOME_NAMES`; a flat world is plains.
    pub fn biome_at(&self, x: i32, z: i32) -> u8 {
        match &self.ground {
            Ground::Flat(_) => 0,
            Ground::Generated(world) => world.biome_at(x, z),
        }
    }

    /// Whether what falls on this column is rain: deserts and savannas stay dry and cold
    /// biomes get snow.
    pub fn rains_at(&self, x: i32, z: i32) -> bool {
        let Ground::Generated(world) = &self.ground else {
            return true;
        };
        super::registries::BIOME_NAMES
            .get(usize::from(world.biome_at(x, z)))
            .is_none_or(|name| {
                !["desert", "savanna", "badlands", "snowy", "frozen"]
                    .iter()
                    .any(|dry| name.contains(dry))
            })
    }

    pub fn surface_y(&self) -> i32 {
        match &self.ground {
            Ground::Flat(world) => world.surface_y(),
            Ground::Generated(world) => world.surface_y(),
        }
    }

    /// Where players appear: feet position in the middle of the spawn block.
    pub fn spawn_point(&self) -> [f64; 3] {
        let (x, y, z) = match &self.ground {
            Ground::Flat(world) => (0, world.surface_y(), 0),
            Ground::Generated(world) => world.spawn_block(),
        };
        [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5]
    }

    pub fn loaded_chunks(&self) -> usize {
        match &self.ground {
            Ground::Flat(world) => world.loaded_chunks(),
            Ground::Generated(world) => world.loaded_chunks(),
        }
    }

    pub fn block(&mut self, x: i32, y: i32, z: i32) -> Option<BlockState> {
        match &mut self.ground {
            Ground::Flat(world) => world.block(x, y, z),
            Ground::Generated(world) => world.block(x, y, z),
        }
    }

    fn column(&mut self, cx: i32, cz: i32) -> &[Section] {
        match &mut self.ground {
            Ground::Flat(world) => world.column(cx, cz),
            Ground::Generated(world) => world.column(cx, cz),
        }
    }

    /// Whether a cell of column (x, z) from `from_y` to the top of the world `stops`; a section
    /// of one state is asked once.
    pub(super) fn any_from(
        &mut self,
        x: i32,
        from_y: i32,
        z: i32,
        stops: &dyn Fn(BlockState) -> bool,
    ) -> bool {
        let dimension = self.dimension();
        let height = dimension.height as usize;
        let mut offset = from_y.saturating_sub(dimension.min_y).max(0) as usize;
        if offset >= height {
            return false;
        }
        let column = self.column(x >> 4, z >> 4);
        while offset < height {
            let Some(section) = column.get(offset / 16) else {
                break;
            };
            let end = ((offset / 16 + 1) * 16).min(height);
            let found = match section {
                Section::Uniform(state) => stops(*state),
                _ => (offset..end)
                    .any(|y| stops(section.get((x & 15) as usize, y & 15, (z & 15) as usize))),
            };
            if found {
                return true;
            }
            offset = end;
        }
        false
    }

    /// Whether a section within `reach` steps (summed over the three axes) of a cell holds a
    /// state `wanted` accepts, judged by its palette: `false` means no such cell is in reach,
    /// `true` that one may be.
    pub(super) fn may_hold_near(
        &mut self,
        [x, y, z]: [i32; 3],
        reach: i32,
        wanted: &dyn Fn(BlockState) -> bool,
    ) -> bool {
        let dimension = self.dimension();
        let low = dimension.min_y;
        let high = low + dimension.height as i32 - 1;
        let outside = |at: i32, from: i32, to: i32| (from - at).max(at - to).max(0);
        for cx in (x - reach) >> 4..=(x + reach) >> 4 {
            for cz in (z - reach) >> 4..=(z + reach) >> 4 {
                let across =
                    reach - outside(x, cx * 16, cx * 16 + 15) - outside(z, cz * 16, cz * 16 + 15);
                let bottom = y.saturating_sub(across.max(0)).max(low);
                let top = y.saturating_add(across.max(0)).min(high);
                if across < 0 || bottom > top {
                    continue;
                }
                let column = self.column(cx, cz);
                let mut sections = (bottom - low) as usize / 16..=(top - low) as usize / 16;
                let held = sections.any(|index| match column.get(index) {
                    Some(Section::Uniform(state)) => wanted(*state),
                    Some(Section::Palette { palette, .. }) => {
                        palette.iter().any(|&state| wanted(state))
                    }
                    Some(Section::Direct(_)) => true,
                    None => false,
                });
                if held {
                    return true;
                }
            }
        }
        false
    }

    pub fn set_block(&mut self, x: i32, y: i32, z: i32, state: BlockState) -> bool {
        let set = match &mut self.ground {
            Ground::Flat(world) => world.set_block(x, y, z, state),
            Ground::Generated(world) => world.set_block(x, y, z, state),
        };
        if set {
            let block = self.registry.as_ref().and_then(|r| r.short_name(state));
            self.block_data.block_changed((x, y, z), block);
            self.changed.push((x, y, z));
        }
        set
    }

    pub(super) fn take_changed(&mut self) -> Vec<BlockKey> {
        std::mem::take(&mut self.changed)
    }

    /// The names of the blocks, without which no block has or keeps data.
    pub fn set_registry(&mut self, registry: Arc<BlockRegistry>) {
        self.block_entities = BlockEntities::new(&registry);
        self.registry = Some(registry);
    }

    pub fn block_data(&self, key: BlockKey) -> Option<&Nbt> {
        self.block_data.get(key)
    }

    /// Gives the block at `key` its data; the type to send it with, or `None` when it was refused.
    pub fn set_block_data(&mut self, key: BlockKey, data: Nbt) -> Option<i32> {
        let state = self.block(key.0, key.1, key.2)?;
        let block = self.registry.as_ref()?.short_name(state)?;
        let kind = kind_of(block)?;
        self.block_data.set(key, block, data).then_some(kind)
    }

    /// Takes over the saved data of the blocks that are still there.
    pub fn load_block_data(&mut self, dir: &Path) {
        let mut saved = match BlockDataStore::load(dir) {
            Ok(saved) => saved,
            Err(error) => {
                log::error!(
                    "the texts of signs and the commands of command blocks are not loaded: {error}"
                );
                self.foreign_block_data = true;
                return;
            }
        };
        let edited: FxHashSet<(i32, i32)> = self.chunk_positions().into_iter().collect();
        let registry = self.registry.clone();
        saved.retain(|(x, y, z), block| {
            // Only a changed chunk can hold one, and asking would make any other one.
            let state = edited
                .contains(&(x >> 4, z >> 4))
                .then(|| self.block(x, y, z))
                .flatten();
            let there = state
                .zip(registry.as_ref())
                .and_then(|(s, r)| r.short_name(s));
            there == Some(block)
        });
        self.block_data = saved;
    }

    pub fn save_block_data(&mut self, dir: &Path) -> Result<(), SaveError> {
        if self.foreign_block_data {
            return Ok(());
        }
        self.block_data.save(dir)
    }

    pub fn sky_light(&mut self, x: i32, y: i32, z: i32) -> u8 {
        match &mut self.ground {
            Ground::Flat(world) => world.sky_light(x, y, z),
            Ground::Generated(world) => world.sky_light(x, y, z),
        }
    }

    pub fn chunk_packet(&mut self, cx: i32, cz: i32) -> ChunkData {
        let mut chunk = match &mut self.ground {
            Ground::Flat(world) => world.chunk_packet(cx, cz),
            Ground::Generated(world) => world.chunk_packet(cx, cz),
        };
        let low = self.dimension().min_y;
        let column = match &mut self.ground {
            Ground::Flat(world) => world.column(cx, cz),
            Ground::Generated(world) => world.column(cx, cz),
        };
        chunk.block_entities = self.block_entities.of_column(column, low);
        // What a command block does is only for the operator who opens it.
        let shown = chunk.block_entities.iter_mut();
        for entity in shown.filter(|entity| entity.kind != COMMAND_BLOCK) {
            let (x, z) = (cx * 16 + i32::from(entity.x), cz * 16 + i32::from(entity.z));
            if let Some(data) = self.block_data.get((x, i32::from(entity.y), z)) {
                entity.data = Some(data.clone());
            }
        }
        chunk
    }

    pub fn chunk_positions(&self) -> Vec<(i32, i32)> {
        match &self.ground {
            Ground::Flat(world) => world.chunk_positions().collect(),
            Ground::Generated(world) => world.chunk_positions().collect(),
        }
    }

    /// Drops the columns that are exactly what the generator makes and farther than `keep`
    /// chunks from every one of `centres`: asked for again, they are generated the same.
    pub(super) fn evict_far(&mut self, centres: &[(i32, i32)], keep: i32) {
        if centres.is_empty() || !evicts() {
            return;
        }
        let block_data = &self.block_data;
        let near = |(x, z): (i32, i32)| {
            let close = |&(cx, cz): &(i32, i32)| (x - cx).abs().max((z - cz).abs()) <= keep;
            centres.iter().any(close) || block_data.has_chunk((x, z))
        };
        match &mut self.ground {
            Ground::Flat(world) => world.evict_unedited(&near),
            Ground::Generated(world) => world.evict_unedited(&near),
        }
    }

    /// The columns whose difference from the generator may have changed since the last call;
    /// every other one diffs to what it did then.
    pub(super) fn take_unsaved(&mut self) -> Vec<(i32, i32)> {
        match &mut self.ground {
            Ground::Flat(world) => world.take_unsaved(),
            Ground::Generated(world) => world.take_unsaved(),
        }
    }

    pub fn chunk_diff(&self, cx: i32, cz: i32) -> Option<Vec<(u8, Section)>> {
        match &self.ground {
            Ground::Flat(world) => world.chunk_diff(cx, cz),
            Ground::Generated(world) => world.chunk_diff(cx, cz),
        }
    }

    pub fn apply_chunk(&mut self, cx: i32, cz: i32, sections: &[(u8, Section)]) -> bool {
        match &mut self.ground {
            Ground::Flat(world) => world.apply_chunk(cx, cz, sections),
            Ground::Generated(world) => world.apply_chunk(cx, cz, sections),
        }
    }
}

pub fn encode_chunk(
    dimension: Dimension,
    cx: i32,
    cz: i32,
    sections: &[Section],
    opacity: &dyn Fn(BlockState) -> u8,
) -> ChunkData {
    encode_chunk_biomes(dimension, cx, cz, sections, opacity, &|_, _| 0)
}

/// Biome container of one section: `biome_at(cell x, cell z)` gives the biome (registry index) of
/// each 4 x 4 column cell (cell = block / 4, absolute); a section with one biome writes a single
/// value.
fn write_biome_container(out: &mut Vec<u8>, cx: i32, cz: i32, biome_at: &dyn Fn(i32, i32) -> u8) {
    let mut columns = [0u8; 16];
    for cell_z in 0..4 {
        for cell_x in 0..4 {
            columns[cell_z * 4 + cell_x] = biome_at(cx * 4 + cell_x as i32, cz * 4 + cell_z as i32);
        }
    }
    let mut palette: Vec<u8> = Vec::new();
    for &biome in &columns {
        if !palette.contains(&biome) {
            palette.push(biome);
        }
    }
    if palette.len() == 1 {
        write_u8(out, 0);
        write_var_int(out, i32::from(palette[0]));
        return;
    }
    let bits = bits_for(palette.len() - 1);
    write_u8(out, bits);
    write_var_int(out, palette.len() as i32);
    for &biome in &palette {
        write_var_int(out, i32::from(biome));
    }
    // 64 cells, y slowest, then z, then x; the biome is the same at every height.
    let index = |column: usize| {
        palette
            .iter()
            .position(|&b| b == columns[column])
            .unwrap_or(0) as u64
    };
    write_packed(out, bits, (0..64).map(|cell| index(cell & 15)), 64);
}

pub fn encode_chunk_biomes(
    dimension: Dimension,
    cx: i32,
    cz: i32,
    sections: &[Section],
    opacity: &dyn Fn(BlockState) -> u8,
    biome_at: &dyn Fn(i32, i32) -> u8,
) -> ChunkData {
    let mut biomes = Vec::new();
    write_biome_container(&mut biomes, cx, cz, biome_at);
    encode_column(dimension, cx, cz, sections, opacity, &|_, out| {
        out.extend_from_slice(&biomes)
    })
}

pub(super) fn encode_chunk_cells(
    dimension: Dimension,
    cx: i32,
    cz: i32,
    sections: &[Section],
    opacity: &dyn Fn(BlockState) -> u8,
    cells: &[u8],
) -> ChunkData {
    encode_column(
        dimension,
        cx,
        cz,
        sections,
        opacity,
        &|index, out| match cells.get(index * 64..index * 64 + 64) {
            Some(cells) => write_cell_biomes(out, cells),
            None => write_cell_biomes(out, &[0; 64]),
        },
    )
}

const MAX_INDIRECT_BIOME_BITS: u8 = 3;

fn write_cell_biomes(out: &mut Vec<u8>, cells: &[u8]) {
    let mut palette: Vec<u8> = Vec::new();
    for &biome in cells {
        if !palette.contains(&biome) {
            palette.push(biome);
        }
    }
    if let [only] = palette[..] {
        write_u8(out, 0);
        write_var_int(out, i32::from(only));
        return;
    }
    let bits = bits_for(palette.len() - 1);
    if bits <= MAX_INDIRECT_BIOME_BITS {
        write_u8(out, bits);
        write_var_int(out, palette.len() as i32);
        for &biome in &palette {
            write_var_int(out, i32::from(biome));
        }
        let index = |biome: &u8| palette.iter().position(|b| b == biome).unwrap_or(0) as u64;
        write_packed(out, bits, cells.iter().map(index), cells.len());
    } else {
        let bits = bits_for(BIOME_NAMES.len() - 1);
        write_u8(out, bits);
        write_packed(out, bits, cells.iter().map(|&b| u64::from(b)), cells.len());
    }
}

fn encode_column(
    dimension: Dimension,
    cx: i32,
    cz: i32,
    sections: &[Section],
    opacity: &dyn Fn(BlockState) -> u8,
    write_biomes: &dyn Fn(usize, &mut Vec<u8>),
) -> ChunkData {
    let mut data = Vec::with_capacity(sections.len() * 512);
    for (index, section) in sections.iter().enumerate() {
        let count_at = data.len();
        write_i16(&mut data, 0);
        let non_air = write_block_container(&mut data, section);
        data[count_at..count_at + 2].copy_from_slice(&non_air.to_be_bytes());
        write_biomes(index, &mut data);
    }
    let tops = column_tops(dimension, sections);
    let surface = heightmap(dimension, &tops);
    ChunkData {
        x: cx,
        z: cz,
        heightmaps: vec![
            (HEIGHTMAP_WORLD_SURFACE, surface.clone()),
            (HEIGHTMAP_MOTION_BLOCKING, surface),
        ],
        data,
        block_entities: Vec::new(),
        light: chunk_sky_light(dimension, sections, opacity),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world_v774::World;

    fn flat() -> FlatWorld {
        FlatWorld::classic(FlatBlocks::default())
    }

    #[test]
    fn biomes_that_change_with_height_reach_the_client_world() {
        let sections = vec![Section::Uniform(AIR); Dimension::OVERWORLD.sections()];
        let mut cells = vec![7u8; sections.len() * 64];
        for (j, id) in cells[64..128].iter_mut().enumerate() {
            *id = if j % 2 == 0 { 3 } else { 9 };
        }
        for (j, id) in cells[128..192].iter_mut().enumerate() {
            *id = 30 + (j % 20) as u8;
        }
        let packet = encode_chunk_cells(Dimension::OVERWORLD, 1, -2, &sections, &|_| 0, &cells);
        let mut client = World::new(Dimension::OVERWORLD);
        client.load_chunk(&packet).unwrap();
        for section in 0..3usize {
            for j in 0..64usize {
                let x = 16 + (j & 3) as i32 * 4 + 1;
                let y = -64 + section as i32 * 16 + (j >> 4) as i32 * 4 + 2;
                let z = -32 + ((j >> 2) & 3) as i32 * 4 + 3;
                let want = u32::from(cells[section * 64 + j]);
                assert_eq!(
                    client.biome(x, y, z),
                    Some(want),
                    "section {section} cell {j}"
                );
            }
        }
    }

    #[test]
    fn surface_is_four_above_the_bottom() {
        assert_eq!(flat().surface_y(), -60);
    }

    #[test]
    fn layers_match_the_classic_preset() {
        let blocks = FlatBlocks::default();
        let mut world = flat();
        assert_eq!(world.block(3, -64, 5), Some(blocks.bedrock));
        assert_eq!(world.block(3, -63, 5), Some(blocks.dirt));
        assert_eq!(world.block(3, -62, 5), Some(blocks.dirt));
        assert_eq!(world.block(3, -61, 5), Some(blocks.grass));
        assert_eq!(world.block(3, -60, 5), Some(AIR));
        assert_eq!(world.block(3, 320, 5), None);
        assert_eq!(world.block(-17, -61, -1), Some(blocks.grass));
    }

    #[test]
    fn only_changed_columns_wait_for_the_next_save() {
        let mut world = flat();
        world.block(40, -61, 40);
        assert!(world.take_unsaved().is_empty());
        assert!(world.set_block(1, -61, 1, AIR));
        assert_eq!(world.take_unsaved(), [(0, 0)]);
        assert!(world.take_unsaved().is_empty());

        let diff = world.chunk_diff(0, 0).unwrap();
        let mut loaded = flat();
        assert!(loaded.apply_chunk(0, 0, &diff));
        assert!(loaded.take_unsaved().is_empty());
    }

    #[test]
    fn only_far_unedited_columns_are_dropped() {
        let mut world = ServerWorld::flat(Dimension::OVERWORLD, FlatBlocks::default());
        world.block(0, -61, 0);
        world.block(160, -61, 0);
        assert!(world.set_block(320, -61, 0, AIR));
        world.evict_far(&[(0, 0)], 4);
        let mut kept = world.chunk_positions();
        kept.sort_unstable();
        assert_eq!(kept, [(0, 0), (20, 0)]);
        assert_eq!(world.block(320, -61, 0), Some(AIR));
    }

    #[test]
    fn set_block_changes_only_that_block() {
        let blocks = FlatBlocks::default();
        let mut world = flat();
        assert!(world.set_block(1, -61, 1, AIR));
        assert_eq!(world.block(1, -61, 1), Some(AIR));
        assert_eq!(world.block(2, -61, 1), Some(blocks.grass));
        assert!(!world.set_block(1, 400, 1, AIR));
    }

    fn sky_at(arrays: &[Vec<u8>], section: usize, x: usize, y: usize, z: usize) -> u8 {
        let i = (y << 8) | (z << 4) | x;
        (arrays[section][i >> 1] >> ((i & 1) * 4)) & 15
    }

    #[test]
    fn sky_light_passes_plants_and_dims_through_water_and_leaves() {
        const STONE: BlockState = 1;
        const FLOWER: BlockState = 2;
        const WATER: BlockState = 3;
        const LEAVES: BlockState = 4;
        let opacity = |state: BlockState| match state {
            AIR | FLOWER => 0,
            WATER | LEAVES => 1,
            _ => 15,
        };
        let mut section = Section::Uniform(AIR);
        section.set(0, 4, 0, STONE);
        section.set(0, 5, 0, FLOWER);
        section.set(1, 4, 0, STONE);
        for y in 5..8 {
            section.set(1, y, 0, WATER);
        }
        section.set(2, 4, 0, STONE);
        section.set(2, 9, 0, LEAVES);
        let arrays = sky_arrays(&[section], &opacity);
        assert_eq!(
            sky_at(&arrays, 0, 0, 5, 0),
            15,
            "a flower lets the sun through"
        );
        assert_eq!(sky_at(&arrays, 0, 0, 4, 0), 0);
        assert_eq!(sky_at(&arrays, 0, 1, 7, 0), 14);
        assert_eq!(
            sky_at(&arrays, 0, 1, 5, 0),
            14,
            "light comes into the water from the air beside it"
        );
        assert_eq!(sky_at(&arrays, 0, 2, 8, 0), 14, "under leaves");
        assert_eq!(sky_at(&arrays, 0, 2, 5, 0), 14);
        assert_eq!(
            sky_at(&arrays, 0, 3, 0, 0),
            15,
            "an empty column is lit to the bottom"
        );
    }

    #[test]
    fn sky_light_spreads_under_a_roof_one_level_a_block() {
        const STONE: BlockState = 1;
        let opacity = |state: BlockState| if state == AIR { 0 } else { 15 };
        let mut section = Section::Uniform(AIR);
        for x in 0..16 {
            for z in 0..16 {
                section.set(x, 0, z, STONE);
                if x > 0 {
                    section.set(x, 3, z, STONE);
                }
            }
        }
        let arrays = sky_arrays(&[section], &opacity);
        assert_eq!(sky_at(&arrays, 0, 0, 1, 8), 15);
        assert_eq!(sky_at(&arrays, 0, 1, 1, 8), 14);
        assert_eq!(sky_at(&arrays, 0, 9, 2, 8), 6);
        assert_eq!(sky_at(&arrays, 0, 15, 1, 8), 0);
        assert_eq!(sky_at(&arrays, 0, 9, 4, 8), 15, "above the roof");
    }

    /// Shafts in solid stone, one block wide and ten deep, with one block (or two) across them two
    /// blocks under the top: the sky light on the way down, as the real client has it.
    #[test]
    fn sky_light_under_62_lids_is_the_real_one() {
        const STONE: BlockState = 1;
        let recorded: serde_json::Value = serde_json::from_str(include_str!(
            "../../../mako-difftest/traces/1.21.11-light-lids/shafts.json"
        ))
        .unwrap();
        let shafts = recorded["shafts"].as_array().unwrap();
        assert_eq!(shafts.len(), 62);
        let table = LightTable::get();
        for shaft in shafts {
            let mut section = Section::Uniform(STONE);
            for y in 5..16 {
                section.set(5, y, 5, AIR);
            }
            for (lid, y) in shaft["states"].as_array().unwrap().iter().zip([12, 11]) {
                section.set(5, y, 5, lid.as_u64().unwrap() as BlockState);
            }
            let arrays = sky_arrays(&[section], &|state| opacity_in(table, state));
            let ours: Vec<u8> = (5..15).rev().map(|y| sky_at(&arrays, 0, 5, y, 5)).collect();
            assert_eq!(serde_json::json!(ours), shaft["sky"], "{}", shaft["blocks"]);
        }
    }

    /// In a shaft one block wide nothing comes in from the side, so the light under a leaf loses a
    /// level with every block on its way down.
    #[test]
    fn sky_light_under_a_leaf_in_a_shaft_falls_a_level_a_block() {
        const STONE: BlockState = 1;
        const LEAVES: BlockState = 4;
        let opacity = |state: BlockState| match state {
            AIR => 0,
            LEAVES => 1,
            _ => 15,
        };
        let mut section = Section::Uniform(STONE);
        for y in 2..16 {
            section.set(5, y, 5, AIR);
        }
        section.set(5, 12, 5, LEAVES);
        let arrays = sky_arrays(&[section], &opacity);
        let shaft: Vec<u8> = (1..16).rev().map(|y| sky_at(&arrays, 0, 5, y, 5)).collect();
        assert_eq!(shaft, [15, 15, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 0]);
    }

    #[test]
    fn light_opacity_follows_the_render_class() {
        let registry = BlockRegistry::from_blocks_report(
            br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:poppy": {"states": [{"id": 2, "default": true}]},
            "minecraft:water": {"states": [{"id": 3, "default": true}]},
            "minecraft:oak_leaves": {"states": [{"id": 4, "default": true}]},
            "minecraft:ice": {"states": [{"id": 5, "default": true}]}
        }"#,
        )
        .unwrap();
        assert_eq!(&*light_opacity(&registry), &[0, 15, 0, 1, 1, 1]);
    }

    #[test]
    fn chunk_packet_loads_into_the_client_world() {
        let blocks = FlatBlocks::default();
        let mut server = flat();
        let packet = server.chunk_packet(2, -3);
        let mut client = World::new(Dimension::OVERWORLD);
        client.load_chunk(&packet).unwrap();
        assert_eq!(client.block(32, -64, -48), Some(blocks.bedrock));
        assert_eq!(client.block(40, -62, -40), Some(blocks.dirt));
        assert_eq!(client.block(47, -61, -33), Some(blocks.grass));
        assert_eq!(client.block(40, -60, -40), Some(AIR));
        assert_eq!(client.block(40, 300, -40), Some(AIR));
    }

    #[test]
    fn chunk_packet_carries_edited_blocks() {
        let mut server = flat();
        assert!(server.set_block(0, -61, 0, 1234));
        let packet = server.chunk_packet(0, 0);
        let mut client = World::new(Dimension::OVERWORLD);
        client.load_chunk(&packet).unwrap();
        assert_eq!(client.block(0, -61, 0), Some(1234));
        assert_eq!(client.block(1, -61, 0), Some(FlatBlocks::default().grass));
    }

    #[test]
    fn many_distinct_states_use_the_direct_palette() {
        let mut server = flat();
        for i in 0..300u32 {
            let x = (i % 16) as i32;
            let z = ((i / 16) % 16) as i32;
            let y = -64 + (i / 256) as i32;
            assert!(server.set_block(x, y, z, 100 + i));
        }
        let packet = server.chunk_packet(0, 0);
        let mut client = World::new(Dimension::OVERWORLD);
        client.load_chunk(&packet).unwrap();
        for i in 0..300u32 {
            let x = (i % 16) as i32;
            let z = ((i / 16) % 16) as i32;
            let y = -64 + (i / 256) as i32;
            assert_eq!(client.block(x, y, z), Some(100 + i));
        }
    }

    #[test]
    fn light_is_full_above_the_surface_and_dark_below() {
        let mut server = flat();
        let packet = server.chunk_packet(0, 0);
        let mut client = World::new(Dimension::OVERWORLD);
        client.load_chunk(&packet).unwrap();
        assert_eq!(client.sky_light(5, -60, 5), Some(15));
        assert_eq!(client.sky_light(5, 100, 5), Some(15));
        assert_eq!(client.sky_light(5, -62, 5), Some(0));
        assert_eq!(client.sky_light(5, 330, 5), Some(15));
    }

    #[test]
    fn heightmap_marks_the_first_free_block() {
        let mut server = flat();
        let packet = server.chunk_packet(0, 0);
        assert_eq!(packet.heightmaps.len(), 2);
        let (_, longs) = &packet.heightmaps[1];
        assert_eq!(longs.len(), 37);
        assert_eq!(longs[0] & 0x1ff, 4);
        assert_eq!((longs[0] >> 9) & 0x1ff, 4);
    }
}
