use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

use rustc_hash::FxHashMap;

use crate::blocks::block_def;
use crate::{
    BlockState, Column, ColumnPos, SECTION_SIZE, SECTION_VOLUME, Section, SectionPos, WORLD_HEIGHT,
    World,
};

pub const LIGHT_BYTES: usize = SECTION_VOLUME / 2;
pub const MAX_LIGHT: u8 = 15;
const STATES: usize = 4096;
const DOWN: usize = 0;
const UP: usize = 1;
const DIRS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [1, 0, 0],
    [-1, 0, 0],
    [0, 0, 1],
    [0, 0, -1],
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LightData {
    Uniform(u8),
    Packed(Arc<[u8; LIGHT_BYTES]>),
}

impl LightData {
    pub fn from_bytes(bytes: &[u8; LIGHT_BYTES]) -> Self {
        let first = bytes[0];
        if first & 15 == first >> 4 && bytes.iter().all(|&b| b == first) {
            Self::Uniform(first & 15)
        } else {
            Self::Packed(Arc::new(*bytes))
        }
    }

    pub fn get(&self, index: usize) -> u8 {
        match self {
            Self::Uniform(level) => *level,
            Self::Packed(bytes) => (bytes[index >> 1] >> ((index & 1) * 4)) & 15,
        }
    }

    pub fn set(&mut self, index: usize, level: u8) {
        let level = level & 15;
        match self {
            Self::Uniform(current) if *current == level => {}
            Self::Uniform(current) => {
                let mut bytes = [*current * 0x11; LIGHT_BYTES];
                write_nibble(&mut bytes, index, level);
                *self = Self::Packed(Arc::new(bytes));
            }
            Self::Packed(bytes) => write_nibble(Arc::make_mut(bytes), index, level),
        }
    }

    pub fn row(&self, start: usize) -> [u8; SECTION_SIZE] {
        match self {
            Self::Uniform(level) => [*level; SECTION_SIZE],
            Self::Packed(bytes) => {
                let mut out = [0u8; SECTION_SIZE];
                let base = start >> 1;
                for (pair, byte) in out
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(&bytes[base..base + 8])
                {
                    pair[0] = byte & 15;
                    pair[1] = byte >> 4;
                }
                out
            }
        }
    }

    pub fn compact(&mut self) {
        if let Self::Packed(bytes) = self {
            *self = Self::from_bytes(bytes);
        }
    }

    pub fn write_to(&self, out: &mut Vec<u8>) {
        match self {
            Self::Uniform(level) => out.resize(out.len() + LIGHT_BYTES, level * 0x11),
            Self::Packed(bytes) => out.extend_from_slice(&bytes[..]),
        }
    }

    pub fn is_uniform(&self) -> bool {
        matches!(self, Self::Uniform(_))
    }
}

fn write_nibble(bytes: &mut [u8; LIGHT_BYTES], index: usize, level: u8) {
    let byte = &mut bytes[index >> 1];
    if index & 1 == 0 {
        *byte = (*byte & 0xF0) | level;
    } else {
        *byte = (*byte & 0x0F) | (level << 4);
    }
}

pub struct LightTables {
    opacity: [u8; STATES],
    emission: [u8; STATES],
}

impl LightTables {
    pub fn opacity(&self, state: BlockState) -> u8 {
        self.opacity[usize::from(state.id())]
    }

    pub fn emission(&self, state: BlockState) -> u8 {
        self.emission[usize::from(state.id())]
    }
}

const PARTIAL_OPAQUE: [u16; 17] = [
    44, 53, 60, 67, 108, 109, 114, 126, 128, 134, 135, 136, 156, 163, 164, 180, 182,
];
const EMITTERS: [(u16, u8); 19] = [
    (10, 15),
    (11, 15),
    (39, 1),
    (50, 14),
    (51, 15),
    (62, 13),
    (74, 9),
    (76, 7),
    (89, 15),
    (90, 11),
    (91, 15),
    (117, 1),
    (119, 15),
    (120, 1),
    (122, 1),
    (124, 15),
    (130, 7),
    (138, 15),
    (150, 9),
];
const SEA_LANTERN: u16 = 169;

pub fn light_tables() -> &'static LightTables {
    static TABLES: OnceLock<LightTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut opacity = [0u8; STATES];
        let mut emission = [0u8; STATES];
        for (id, slot) in opacity.iter_mut().enumerate() {
            if block_def(id as u16).occludes {
                *slot = MAX_LIGHT;
            }
        }
        for id in PARTIAL_OPAQUE {
            opacity[usize::from(id)] = MAX_LIGHT;
        }
        for (id, level) in [(8, 3), (9, 3), (79, 3), (18, 1), (161, 1), (30, 1)] {
            opacity[id] = level;
        }
        for (id, level) in EMITTERS {
            emission[usize::from(id)] = level;
        }
        emission[usize::from(SEA_LANTERN)] = 15;
        LightTables { opacity, emission }
    })
}

pub fn affected_sections(x: i32, y: i32, z: i32, out: &mut Vec<SectionPos>) {
    let (sx, sy, sz) = (x >> 4, y >> 4, z >> 4);
    let axis = |l: i32| match l & 15 {
        0 => [-1, 0],
        15 => [0, 1],
        _ => [0, 0],
    };
    let (ax, ay, az) = (axis(x), axis(y), axis(z));
    let start = out.len();
    for dx in ax {
        for dy in ay {
            for dz in az {
                let pos = SectionPos {
                    x: sx + dx,
                    y: sy + dy,
                    z: sz + dz,
                };
                if !out[start..].contains(&pos) {
                    out.push(pos);
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layer {
    Sky,
    Block,
}

fn step_cost(layer: Layer, down: bool, level: u8, opacity: u8) -> u8 {
    if layer == Layer::Sky && down && level == MAX_LIGHT {
        opacity
    } else {
        opacity.max(1)
    }
}

fn offset(p: [i32; 3], d: [i32; 3]) -> [i32; 3] {
    [p[0] + d[0], p[1] + d[1], p[2] + d[2]]
}

impl Section {
    fn layer(&self, layer: Layer) -> &LightData {
        match layer {
            Layer::Sky => &self.sky_light,
            Layer::Block => &self.block_light,
        }
    }

    fn layer_mut(&mut self, layer: Layer) -> &mut LightData {
        match layer {
            Layer::Sky => &mut self.sky_light,
            Layer::Block => &mut self.block_light,
        }
    }
}

impl World {
    pub fn set_has_sky_light(&mut self, enabled: bool) {
        self.skyless = !enabled;
    }

    pub fn has_sky_light(&self) -> bool {
        !self.skyless
    }

    pub fn default_sky_light(&self) -> u8 {
        if self.skyless { 0 } else { MAX_LIGHT }
    }

    fn default_light(&self, layer: Layer) -> u8 {
        match layer {
            Layer::Sky => self.default_sky_light(),
            Layer::Block => 0,
        }
    }

    fn light_cell(&self, layer: Layer, p: [i32; 3]) -> Option<u8> {
        if p[1] < 0 {
            return None;
        }
        if p[1] >= WORLD_HEIGHT {
            return Some(self.default_light(layer));
        }
        let column = self.columns.get(&ColumnPos {
            x: p[0] >> 4,
            z: p[2] >> 4,
        })?;
        Some(match &column.sections[(p[1] >> 4) as usize] {
            Some(section) => section.layer(layer).get(Section::index(
                (p[0] & 15) as usize,
                (p[1] & 15) as usize,
                (p[2] & 15) as usize,
            )),
            None => self.default_light(layer),
        })
    }

    fn uniform_light(&self, layer: Layer, pos: ColumnPos, sy: i32) -> Option<u8> {
        let column = self.columns.get(&pos)?;
        match column.sections.get(usize::try_from(sy).ok()?)? {
            Some(section) => match section.layer(layer) {
                LightData::Uniform(level) => Some(*level),
                LightData::Packed(_) => None,
            },
            None => Some(self.default_light(layer)),
        }
    }

    fn put_light(&mut self, layer: Layer, p: [i32; 3], level: u8) -> bool {
        if !(0..WORLD_HEIGHT).contains(&p[1]) {
            return false;
        }
        let default = self.default_light(layer);
        let sky = self.default_sky_light();
        let Some(column) = self.columns.get_mut(&ColumnPos {
            x: p[0] >> 4,
            z: p[2] >> 4,
        }) else {
            return false;
        };
        let slot = &mut column.sections[(p[1] >> 4) as usize];
        if slot.is_none() {
            if level == default {
                return true;
            }
            *slot = Some(Section::empty_lit(sky));
        }
        if let Some(section) = slot {
            section.layer_mut(layer).set(
                Section::index(
                    (p[0] & 15) as usize,
                    (p[1] & 15) as usize,
                    (p[2] & 15) as usize,
                ),
                level,
            );
        }
        true
    }

    pub fn sky_light_at(&self, x: i32, y: i32, z: i32) -> u8 {
        if let Some(level) = self.absent_section_sky(x, y, z) {
            return level;
        }
        self.light_cell(Layer::Sky, [x, y, z]).unwrap_or(0)
    }

    /// Sky light of a cell whose section was never sent. The real client reads 15 there when
    /// no light-blocking block stands above the cell in its column and 0 when one does
    /// (measured with `scenarios/1.8.9-light`), so the underside of an island over the void
    /// is dark. `None` when the cell is in a section that exists, or its column is not loaded.
    pub fn absent_section_sky(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        if self.skyless || !(0..WORLD_HEIGHT).contains(&y) {
            return None;
        }
        let column = self.columns.get(&ColumnPos {
            x: x >> 4,
            z: z >> 4,
        })?;
        let sy = (y >> 4) as usize;
        if column.sections[sy].is_some() {
            return None;
        }
        let tables = light_tables();
        let (lx, lz) = ((x & 15) as usize, (z & 15) as usize);
        for section in column.sections[sy + 1..].iter().flatten() {
            if section.is_empty() {
                continue;
            }
            for ly in 0..SECTION_SIZE {
                if tables.opacity(section.blocks()[Section::index(lx, ly, lz)]) > 0 {
                    return Some(0);
                }
            }
        }
        Some(MAX_LIGHT)
    }

    pub fn block_light_at(&self, x: i32, y: i32, z: i32) -> u8 {
        self.light_cell(Layer::Block, [x, y, z]).unwrap_or(0)
    }

    pub fn entity_light(&self, x: i32, y: i32, z: i32) -> (u8, u8) {
        if y < 0 {
            return (MAX_LIGHT, 0);
        }
        if y >= WORLD_HEIGHT {
            return (self.default_sky_light(), 0);
        }
        let Some(column) = self.columns.get(&ColumnPos {
            x: x >> 4,
            z: z >> 4,
        }) else {
            return (MAX_LIGHT, 0);
        };
        match &column.sections[(y >> 4) as usize] {
            Some(section) => {
                let index = Section::index((x & 15) as usize, (y & 15) as usize, (z & 15) as usize);
                (section.sky_light.get(index), section.block_light.get(index))
            }
            None => (
                self.absent_section_sky(x, y, z)
                    .unwrap_or(self.default_sky_light()),
                0,
            ),
        }
    }

    pub fn set_block_lit(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        state: BlockState,
        dirty: &mut Vec<SectionPos>,
    ) -> bool {
        if self.set_block(x, y, z, state).is_none() {
            return false;
        }
        self.relight_block(x, y, z, dirty);
        true
    }

    pub fn relight_block(&mut self, x: i32, y: i32, z: i32, dirty: &mut Vec<SectionPos>) {
        self.relight_blocks(&[[x, y, z]], dirty);
    }

    pub fn relight_blocks(&mut self, positions: &[[i32; 3]], dirty: &mut Vec<SectionPos>) {
        if positions.is_empty() {
            return;
        }
        let start = dirty.len();
        for &[x, y, z] in positions {
            affected_sections(x, y, z, dirty);
        }
        let mut relight = Relight::new(self, Some(dirty));
        for &pos in positions {
            relight.cell(pos);
        }
        let touched = &mut dirty[start..];
        touched.sort_unstable_by_key(|p| (p.x, p.y, p.z));
        let mut unique = 0usize;
        for i in 0..touched.len() {
            if unique == 0 || touched[i] != touched[unique - 1] {
                touched[unique] = touched[i];
                unique += 1;
            }
        }
        dirty.truncate(start + unique);
    }

    pub fn insert_lit_column(
        &mut self,
        pos: ColumnPos,
        column: Column,
        dirty: &mut Vec<SectionPos>,
    ) {
        self.insert_column(pos, column);
        for (dx, dz) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz))) {
            let at = ColumnPos {
                x: pos.x + dx,
                z: pos.z + dz,
            };
            let Some(column) = self.columns.get(&at) else {
                continue;
            };
            for (y, section) in column.sections.iter().enumerate() {
                if section.is_some() {
                    dirty.push(SectionPos {
                        x: at.x,
                        y: y as i32,
                        z: at.z,
                    });
                }
            }
        }
        let layers: &[Layer] = if self.skyless {
            &[Layer::Block]
        } else {
            &[Layer::Block, Layer::Sky]
        };
        let mut relight = Relight::new(self, Some(dirty));
        for &layer in layers {
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let neighbour = ColumnPos {
                    x: pos.x + dx,
                    z: pos.z + dz,
                };
                if !relight.world.columns.contains_key(&neighbour) {
                    continue;
                }
                for sy in 0..WORLD_HEIGHT / SECTION_SIZE as i32 {
                    let flat = (
                        relight.world.uniform_light(layer, pos, sy),
                        relight.world.uniform_light(layer, neighbour, sy),
                    );
                    if let (Some(a), Some(b)) = flat
                        && a.abs_diff(b) <= 1
                    {
                        continue;
                    }
                    for i in 0..SECTION_SIZE as i32 {
                        let (lx, lz) = match (dx, dz) {
                            (1, _) => (15, i),
                            (-1, _) => (0, i),
                            (_, 1) => (i, 15),
                            _ => (i, 0),
                        };
                        let (x, z) = (pos.x * 16 + lx, pos.z * 16 + lz);
                        for y in sy * 16..sy * 16 + 16 {
                            let inside = [x, y, z];
                            let outside = [x + dx, y, z + dz];
                            let a = relight.world.light_cell(layer, inside).unwrap_or(0);
                            let b = relight.world.light_cell(layer, outside).unwrap_or(0);
                            if a > b + 1 {
                                relight.queue.push_back(inside);
                            } else if b > a + 1 {
                                relight.queue.push_back(outside);
                            }
                        }
                    }
                }
            }
            relight.spread(layer);
        }
    }

    pub fn compute_light(&mut self) {
        let sky_enabled = !self.skyless;
        let default_sky = self.default_sky_light();
        let tables = light_tables();
        let mut sky_seeds: VecDeque<[i32; 3]> = VecDeque::new();
        let mut block_seeds: VecDeque<[i32; 3]> = VecDeque::new();
        let mut tops: FxHashMap<ColumnPos, Box<[i16; 256]>> = FxHashMap::default();
        for (pos, column) in &mut self.columns {
            for section in column.sections.iter_mut().flatten() {
                section.block_light = LightData::Uniform(0);
                section.sky_light = LightData::Uniform(if sky_enabled { 0 } else { default_sky });
            }
            scan_block_light(column, *pos, tables, &mut block_seeds);
            if sky_enabled {
                let top = scan_sky_light(column, *pos, tables, &mut sky_seeds);
                tops.insert(*pos, top);
            }
        }
        for (pos, top) in &tops {
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let neighbour = ColumnPos {
                    x: pos.x + dx,
                    z: pos.z + dz,
                };
                let other = tops.get(&neighbour);
                for lz in 0..SECTION_SIZE as i32 {
                    for lx in 0..SECTION_SIZE as i32 {
                        let (nx, nz) = (lx + dx, lz + dz);
                        let their = if (0..16).contains(&nx) && (0..16).contains(&nz) {
                            top[(nz * 16 + nx) as usize]
                        } else if let Some(other) = other {
                            other[(nz.rem_euclid(16) * 16 + nx.rem_euclid(16)) as usize]
                        } else {
                            continue;
                        };
                        let own = top[(lz * 16 + lx) as usize];
                        for y in (own + 1)..=their {
                            sky_seeds.push_back([pos.x * 16 + lx, i32::from(y), pos.z * 16 + lz]);
                        }
                    }
                }
            }
        }
        let mut relight = Relight::new(self, None);
        relight.queue = block_seeds;
        relight.spread(Layer::Block);
        relight.queue = sky_seeds;
        relight.spread(Layer::Sky);
        for column in self.columns.values_mut() {
            for section in column.sections.iter_mut().flatten() {
                section.block_light.compact();
                section.sky_light.compact();
            }
        }
    }
}

pub fn light_alone(column: Column) -> Column {
    let pos = ColumnPos { x: 0, z: 0 };
    let mut world = World::new();
    world.insert_column(pos, column);
    world.compute_light();
    world.take_column(pos).unwrap_or_else(Column::empty)
}

fn scan_block_light(
    column: &mut Column,
    pos: ColumnPos,
    tables: &LightTables,
    seeds: &mut VecDeque<[i32; 3]>,
) {
    for (sy, section) in column.sections.iter_mut().enumerate() {
        let Some(section) = section else { continue };
        if section.is_empty() {
            continue;
        }
        for (index, state) in section.blocks.iter().enumerate() {
            let level = tables.emission(*state);
            if level > 0 {
                section.block_light.set(index, level);
                seeds.push_back([
                    pos.x * 16 + (index & 15) as i32,
                    sy as i32 * 16 + (index >> 8) as i32,
                    pos.z * 16 + ((index >> 4) & 15) as i32,
                ]);
            }
        }
    }
}

fn scan_sky_light(
    column: &mut Column,
    pos: ColumnPos,
    tables: &LightTables,
    seeds: &mut VecDeque<[i32; 3]>,
) -> Box<[i16; 256]> {
    let mut tops = Box::new([-1i16; 256]);
    for lz in 0..SECTION_SIZE {
        for lx in 0..SECTION_SIZE {
            let mut level = MAX_LIGHT;
            for y in (0..WORLD_HEIGHT).rev() {
                let slot = &mut column.sections[(y >> 4) as usize];
                let index = Section::index(lx, (y & 15) as usize, lz);
                let state = slot.as_ref().map_or(BlockState::AIR, |s| s.blocks[index]);
                level = step_down(level, tables.opacity(state));
                if level < MAX_LIGHT && tops[lz * 16 + lx] < 0 {
                    tops[lz * 16 + lx] = y as i16;
                }
                if level == 0 {
                    break;
                }
                match slot {
                    Some(section) => section.sky_light.set(index, level),
                    None if level < MAX_LIGHT => {
                        slot.insert(Section::empty_lit(MAX_LIGHT))
                            .sky_light
                            .set(index, level);
                    }
                    None => {}
                }
                if level < MAX_LIGHT {
                    seeds.push_back([pos.x * 16 + lx as i32, y, pos.z * 16 + lz as i32]);
                }
            }
        }
    }
    tops
}

fn step_down(level: u8, opacity: u8) -> u8 {
    level.saturating_sub(step_cost(Layer::Sky, true, level, opacity))
}

struct Relight<'a> {
    world: &'a mut World,
    tables: &'static LightTables,
    dirty: Option<&'a mut Vec<SectionPos>>,
    last: Option<SectionPos>,
    queue: VecDeque<[i32; 3]>,
    removal: VecDeque<([i32; 3], u8)>,
}

impl<'a> Relight<'a> {
    fn new(world: &'a mut World, dirty: Option<&'a mut Vec<SectionPos>>) -> Self {
        Self {
            world,
            tables: light_tables(),
            dirty,
            last: None,
            queue: VecDeque::new(),
            removal: VecDeque::new(),
        }
    }

    fn note(&mut self, p: [i32; 3]) {
        let Some(dirty) = self.dirty.as_deref_mut() else {
            return;
        };
        let section = SectionPos {
            x: p[0] >> 4,
            y: p[1] >> 4,
            z: p[2] >> 4,
        };
        let edge = [p[0], p[1], p[2]].iter().any(|c| matches!(c & 15, 0 | 15));
        if !edge && self.last == Some(section) {
            return;
        }
        self.last = Some(section);
        affected_sections(p[0], p[1], p[2], dirty);
    }

    fn opacity(&self, p: [i32; 3]) -> u8 {
        self.tables.opacity(self.world.block(p[0], p[1], p[2]))
    }

    fn required(&self, layer: Layer, p: [i32; 3]) -> u8 {
        let state = self.world.block(p[0], p[1], p[2]);
        let own = match layer {
            Layer::Sky => 0,
            Layer::Block => self.tables.emission(state),
        };
        let opacity = self.tables.opacity(state);
        if opacity >= MAX_LIGHT {
            return own;
        }
        let mut best = own;
        for (i, d) in DIRS.iter().enumerate() {
            let Some(level) = self.world.light_cell(layer, offset(p, *d)) else {
                continue;
            };
            let cost = step_cost(layer, i == UP, level, opacity);
            if level > cost {
                best = best.max(level - cost);
            }
        }
        best
    }

    fn cell(&mut self, p: [i32; 3]) {
        let layers: &[Layer] = if self.world.skyless {
            &[Layer::Block]
        } else {
            &[Layer::Block, Layer::Sky]
        };
        for &layer in layers {
            let Some(old) = self.world.light_cell(layer, p) else {
                return;
            };
            let required = self.required(layer, p);
            if old == required {
                continue;
            }
            self.note(p);
            self.queue.clear();
            if old < required {
                self.world.put_light(layer, p, required);
                self.queue.push_back(p);
                self.spread(layer);
                continue;
            }
            self.world.put_light(layer, p, 0);
            self.unspread(layer, p, old);
            let own = self.own(layer, p);
            if own > 0 {
                self.world.put_light(layer, p, own);
                self.queue.push_back(p);
            }
            self.spread(layer);
        }
    }

    fn own(&self, layer: Layer, p: [i32; 3]) -> u8 {
        let state = self.world.block(p[0], p[1], p[2]);
        match layer {
            Layer::Block => self.tables.emission(state),
            Layer::Sky if p[1] == WORLD_HEIGHT - 1 => {
                MAX_LIGHT.saturating_sub(self.tables.opacity(state))
            }
            Layer::Sky => 0,
        }
    }

    fn unspread(&mut self, layer: Layer, origin: [i32; 3], old: u8) {
        self.removal.clear();
        self.removal.push_back((origin, old));
        while let Some((p, level)) = self.removal.pop_front() {
            for (i, d) in DIRS.iter().enumerate() {
                let n = offset(p, *d);
                if n[1] >= WORLD_HEIGHT {
                    continue;
                }
                let Some(current) = self.world.light_cell(layer, n) else {
                    continue;
                };
                if current == 0 {
                    continue;
                }
                let derived = current < level || (layer == Layer::Sky && i == DOWN && level == 15);
                if !derived {
                    self.queue.push_back(n);
                    continue;
                }
                self.world.put_light(layer, n, 0);
                self.note(n);
                if layer == Layer::Block {
                    let emission = self.tables.emission(self.world.block(n[0], n[1], n[2]));
                    if emission > 0 {
                        self.world.put_light(layer, n, emission);
                        self.queue.push_back(n);
                    }
                }
                self.removal.push_back((n, current));
            }
        }
    }

    fn spread(&mut self, layer: Layer) {
        while let Some(p) = self.queue.pop_front() {
            let Some(level) = self.world.light_cell(layer, p) else {
                continue;
            };
            if level < 2 {
                continue;
            }
            for (i, d) in DIRS.iter().enumerate() {
                let n = offset(p, *d);
                if n[1] >= WORLD_HEIGHT {
                    continue;
                }
                let Some(current) = self.world.light_cell(layer, n) else {
                    continue;
                };
                if current + 1 >= level {
                    continue;
                }
                let cost = step_cost(layer, i == DOWN, level, self.opacity(n));
                if level <= cost {
                    continue;
                }
                let next = level - cost;
                if next > current && self.world.put_light(layer, n, next) {
                    self.note(n);
                    self.queue.push_back(n);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STONE: BlockState = BlockState::new(1, 0);
    const GLASS: BlockState = BlockState::new(20, 0);
    const TORCH: BlockState = BlockState::new(50, 5);
    const WATER: BlockState = BlockState::new(9, 0);
    const LEAVES: BlockState = BlockState::new(18, 0);

    fn flat_world(radius: i32, floor: i32) -> World {
        let mut world = World::new();
        for cx in -radius..=radius {
            for cz in -radius..=radius {
                world.insert_column(ColumnPos { x: cx, z: cz }, Column::empty());
            }
        }
        for x in -radius * 16..(radius + 1) * 16 {
            for z in -radius * 16..(radius + 1) * 16 {
                for y in 0..=floor {
                    world.set_block(x, y, z, STONE);
                }
            }
        }
        world.compute_light();
        world
    }

    fn lit(world: &mut World, x: i32, y: i32, z: i32, state: BlockState) {
        let mut dirty = Vec::new();
        assert!(world.set_block_lit(x, y, z, state, &mut dirty));
        assert!(dirty.contains(&SectionPos {
            x: x >> 4,
            y: y >> 4,
            z: z >> 4
        }));
    }

    fn snapshot(world: &World, radius: i32) -> Vec<u8> {
        let mut out = Vec::new();
        for x in -radius * 16..(radius + 1) * 16 {
            for z in -radius * 16..(radius + 1) * 16 {
                for y in 0..WORLD_HEIGHT {
                    out.push(world.sky_light_at(x, y, z));
                    out.push(world.block_light_at(x, y, z));
                }
            }
        }
        out
    }

    fn rebuilt(world: &World, radius: i32) -> World {
        let mut fresh = World::new();
        for cx in -radius..=radius {
            for cz in -radius..=radius {
                fresh.insert_column(ColumnPos { x: cx, z: cz }, Column::empty());
            }
        }
        for x in -radius * 16..(radius + 1) * 16 {
            for z in -radius * 16..(radius + 1) * 16 {
                for y in 0..WORLD_HEIGHT {
                    let state = world.block(x, y, z);
                    if !state.is_air() {
                        fresh.set_block(x, y, z, state);
                    }
                }
            }
        }
        fresh.compute_light();
        fresh
    }

    #[test]
    fn a_bridge_placed_off_an_island_lights_like_a_full_relight() {
        let mut world = flat_world(1, 60);
        for x in -16..32 {
            for z in 10..32 {
                for y in 0..=60 {
                    world.set_block(x, y, z, BlockState::AIR);
                }
            }
        }
        world.compute_light();
        // Bridge out over the void, one block at a time, a second line beside it and a
        // pillar on top, the way a player runs a bridge.
        let mut steps = Vec::new();
        for z in 10..24 {
            steps.push([0, 60, z]);
            if z % 3 == 0 {
                steps.push([1, 60, z]);
            }
        }
        steps.push([0, 61, 12]);
        steps.push([0, 62, 12]);
        steps.push([0, 60, 11]);
        for &[x, y, z] in &steps {
            lit(&mut world, x, y, z, STONE);
            let fresh = rebuilt(&world, 1);
            for cx in -16..32 {
                for cz in -16..32 {
                    for cy in 48..WORLD_HEIGHT {
                        assert_eq!(
                            (
                                world.sky_light_at(cx, cy, cz),
                                world.block_light_at(cx, cy, cz)
                            ),
                            (
                                fresh.sky_light_at(cx, cy, cz),
                                fresh.block_light_at(cx, cy, cz)
                            ),
                            "cell {cx} {cy} {cz} after placing at {x} {y} {z}"
                        );
                    }
                }
            }
        }
        // The cell right under the bridge is shaded only by that one block.
        assert_eq!(world.sky_light_at(0, 59, 20), 14);
        assert_eq!(world.sky_light_at(0, 61, 20), 15);
    }

    #[test]
    fn nibbles_round_trip_and_collapse() {
        let mut data = LightData::Uniform(15);
        assert_eq!(data.get(77), 15);
        data.set(77, 15);
        assert!(data.is_uniform());
        data.set(77, 3);
        data.set(78, 9);
        assert_eq!((data.get(76), data.get(77), data.get(78)), (15, 3, 9));
        data.set(77, 15);
        data.set(78, 15);
        data.compact();
        assert!(data.is_uniform());
        let mut bytes = [0u8; LIGHT_BYTES];
        bytes[5] = 0x4B;
        let data = LightData::from_bytes(&bytes);
        assert_eq!((data.get(10), data.get(11)), (0xB, 0x4));
        assert_eq!(data.row(0)[10..12], [0xB, 0x4]);
        let mut out = Vec::new();
        data.write_to(&mut out);
        assert_eq!(out, bytes);
        assert!(LightData::from_bytes(&[0xFF; LIGHT_BYTES]).is_uniform());
        assert!(!LightData::from_bytes(&[0xF0; LIGHT_BYTES]).is_uniform());
    }

    #[test]
    fn tables_follow_block_properties() {
        let t = light_tables();
        assert_eq!(t.opacity(BlockState::AIR), 0);
        assert_eq!(t.opacity(STONE), 15);
        assert_eq!(t.opacity(GLASS), 0);
        assert_eq!(t.opacity(WATER), 3);
        assert_eq!(t.opacity(LEAVES), 1);
        assert_eq!(t.opacity(BlockState::new(44, 0)), 15);
        assert_eq!(t.emission(TORCH), 14);
        assert_eq!(t.emission(BlockState::new(89, 0)), 15);
        assert_eq!(t.emission(STONE), 0);
    }

    #[test]
    fn open_sky_is_full_and_ground_is_dark() {
        let world = flat_world(1, 60);
        assert_eq!(world.sky_light_at(3, 61, 3), 15);
        assert_eq!(world.sky_light_at(3, 200, 3), 15);
        assert_eq!(world.sky_light_at(3, 30, 3), 0);
        assert_eq!(world.block_light_at(3, 61, 3), 0);
    }

    #[test]
    fn entity_light_is_full_sky_where_nothing_is_loaded() {
        let mut world = flat_world(1, 60);
        assert_eq!(world.entity_light(3, 30, 3), (0, 0));
        assert_eq!(world.entity_light(3, 61, 3), (15, 0));
        assert_eq!(world.entity_light(3000, 61, 3000), (15, 0));
        assert_eq!(world.entity_light(3, -5, 3), (15, 0));
        lit(&mut world, 3, 62, 3, TORCH);
        assert_eq!(world.entity_light(3, 62, 3), (15, 14));
    }

    #[test]
    fn torch_falls_off_by_one_per_step() {
        let mut world = flat_world(1, 60);
        lit(&mut world, 3, 62, 3, TORCH);
        assert_eq!(world.block_light_at(3, 62, 3), 14);
        assert_eq!(world.block_light_at(4, 62, 3), 13);
        assert_eq!(world.block_light_at(3, 62, 8), 9);
        assert_eq!(world.block_light_at(3, 62, 3 + 14), 0);
        assert_eq!(world.block_light_at(3, 61, 3), 13);
        lit(&mut world, 3, 62, 3, BlockState::AIR);
        assert_eq!(world.block_light_at(3, 62, 3), 0);
        assert_eq!(world.block_light_at(4, 62, 3), 0);
        assert_eq!(world.block_light_at(3, 62, 8), 0);
    }

    #[test]
    fn roof_shades_and_removal_restores() {
        let mut world = flat_world(1, 60);
        for x in 0..9 {
            for z in 0..9 {
                lit(&mut world, x, 64, z, STONE);
            }
        }
        assert_eq!(world.sky_light_at(4, 63, 4), 15 - 5);
        assert_eq!(world.sky_light_at(4, 61, 4), 10);
        assert_eq!(world.sky_light_at(-1, 63, 4), 15);
        for x in 0..9 {
            for z in 0..9 {
                lit(&mut world, x, 64, z, BlockState::AIR);
            }
        }
        assert_eq!(world.sky_light_at(4, 63, 4), 15);
        assert_eq!(world.sky_light_at(4, 61, 4), 15);
    }

    #[test]
    fn water_and_leaves_dim_sky_light() {
        let mut world = flat_world(1, 60);
        lit(&mut world, 5, 70, 5, WATER);
        assert_eq!(world.sky_light_at(5, 70, 5), 12);
        assert_eq!(world.sky_light_at(5, 69, 5), 14);
        lit(&mut world, 9, 70, 9, LEAVES);
        assert_eq!(world.sky_light_at(9, 70, 9), 14);
        assert_eq!(world.sky_light_at(9, 69, 9), 14);
    }

    #[test]
    fn glass_lets_light_through_and_stone_blocks_it() {
        let mut world = flat_world(1, 60);
        for y in 61..64 {
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                lit(&mut world, 3 + dx, y, 3 + dz, STONE);
            }
        }
        lit(&mut world, 3, 61, 3, TORCH);
        lit(&mut world, 3, 61, 4, GLASS);
        lit(&mut world, 3, 61, 5, GLASS);
        assert_eq!(world.block_light_at(3, 61, 3), 14);
        assert_eq!(world.block_light_at(3, 61, 4), 13);
        assert_eq!(world.block_light_at(3, 61, 5), 12);
        assert_eq!(world.block_light_at(3, 61, 6), 11);
        assert_eq!(world.block_light_at(2, 61, 3), 0);
    }

    fn roofed_world() -> World {
        let mut world = flat_world(1, 60);
        for x in -16..32 {
            for z in -16..32 {
                world.set_block(x, 64, z, STONE);
            }
        }
        world.compute_light();
        world
    }

    #[test]
    fn relighting_after_a_plain_block_change_matches_a_lit_change() {
        let mut predicted = roofed_world();
        let mut confirmed = roofed_world();
        assert_eq!(predicted.sky_light_at(3, 63, 3), 0);
        predicted.set_block(3, 64, 3, BlockState::AIR);
        assert_eq!(predicted.sky_light_at(3, 63, 3), 0);
        let mut dirty = Vec::new();
        predicted.relight_block(3, 64, 3, &mut dirty);
        assert_eq!(predicted.sky_light_at(3, 64, 3), 15);
        assert_eq!(predicted.sky_light_at(3, 63, 3), 15);
        assert!(dirty.contains(&SectionPos { x: 0, y: 4, z: 0 }));
        confirmed.set_block_lit(3, 64, 3, BlockState::AIR, &mut Vec::new());
        assert_eq!(snapshot(&predicted, 1), snapshot(&confirmed, 1));
    }

    #[test]
    fn relighting_a_border_block_marks_the_neighbour_sections() {
        let mut world = flat_world(1, 60);
        world.set_block(15, 63, 15, STONE);
        world.compute_light();
        world.set_block(15, 63, 15, BlockState::AIR);
        let mut dirty = Vec::new();
        world.relight_block(15, 63, 15, &mut dirty);
        for (x, z) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            assert!(
                dirty.contains(&SectionPos { x, y: 3, z }),
                "missing section {x} {z}"
            );
        }
    }
    #[test]
    fn nether_has_no_sky_light() {
        let mut world = World::new();
        world.set_has_sky_light(false);
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world.set_block(1, 10, 1, STONE);
        world.compute_light();
        assert_eq!(world.sky_light_at(5, 80, 5), 0);
        let mut dirty = Vec::new();
        world.set_block_lit(5, 80, 5, BlockState::new(89, 0), &mut dirty);
        assert_eq!(world.block_light_at(6, 80, 5), 14);
        assert_eq!(world.sky_light_at(6, 80, 5), 0);
    }

    #[test]
    fn empty_sections_do_not_allocate_light() {
        let world = flat_world(1, 60);
        let column = world.column(ColumnPos { x: 0, z: 0 }).unwrap();
        for section in column.sections.iter().flatten() {
            if section.is_empty() {
                assert!(section.block_light().is_uniform());
                assert!(section.sky_light().is_uniform());
            }
        }
        assert!(column.sections[10].is_none());
    }

    #[test]
    fn columns_lit_alone_and_stitched_match_a_full_relight() {
        let mut built = flat_world(1, 60);
        for x in -6..6 {
            for z in -3..3 {
                built.set_block(x, 64, z, STONE);
            }
        }
        for [x, y, z] in [[-1, 60, -6], [-1, 59, -6], [0, 59, -6], [1, 59, -6]] {
            built.set_block(x, y, z, BlockState::AIR);
        }
        built.set_block(-2, 62, -2, TORCH);
        built.set_block(15, 61, 15, BlockState::new(89, 0));
        built.set_block(16, 62, 9, LEAVES);
        let mut expected = World::new();
        let mut stitched = World::new();
        let mut order = Vec::new();
        for cx in -1..=1 {
            for cz in -1..=1 {
                order.push(ColumnPos { x: cx, z: cz });
            }
        }
        order.sort_by_key(|p| (p.x * 7 + p.z * 3).rem_euclid(5));
        for pos in order {
            let column = built.column(pos).unwrap().clone();
            expected.insert_column(pos, column.clone());
            let mut dirty = Vec::new();
            stitched.insert_lit_column(pos, light_alone(column), &mut dirty);
        }
        expected.compute_light();
        assert_eq!(stitched.sky_light_at(-1, 59, -6), 15);
        assert_eq!(stitched.sky_light_at(0, 59, -6), 14);
        assert_eq!(stitched.sky_light_at(1, 59, -6), 13);
        assert_eq!(stitched.sky_light_at(0, 63, 0), 15 - 3);
        assert_eq!(stitched.block_light_at(-2, 62, -2), 14);
        assert_eq!(snapshot(&stitched, 1), snapshot(&expected, 1));
    }

    #[test]
    fn a_lake_over_a_chunk_border_lights_the_same_in_either_order() {
        let mut built = World::new();
        let (a, b) = (ColumnPos { x: 0, z: 0 }, ColumnPos { x: 1, z: 0 });
        for pos in [a, b] {
            built.insert_column(pos, Column::empty());
        }
        for x in 0..32 {
            for z in 0..16 {
                for y in 0..=50 {
                    built.set_block(x, y, z, STONE);
                }
                let floor = if x < 16 { 52 } else { 56 };
                for y in 51..=floor {
                    built.set_block(x, y, z, STONE);
                }
                for y in floor + 1..=62 {
                    built.set_block(x, y, z, WATER);
                }
            }
        }
        let column = |pos| light_alone(built.column(pos).unwrap().clone());
        let mut snapshots = Vec::new();
        for (first, second) in [(a, b), (b, a)] {
            let mut world = World::new();
            let mut dirty = Vec::new();
            world.insert_lit_column(first, column(first), &mut dirty);
            dirty.clear();
            world.insert_lit_column(second, column(second), &mut dirty);
            for y in 0..4 {
                assert!(dirty.contains(&SectionPos {
                    x: first.x,
                    y,
                    z: first.z
                }));
            }
            snapshots.push(
                (0..32)
                    .flat_map(|x| (40..64).map(move |y| (x, y)))
                    .map(|(x, y)| world.sky_light_at(x, y, 8))
                    .collect::<Vec<_>>(),
            );
        }
        let mut full = built;
        full.compute_light();
        let expected: Vec<_> = (0..32)
            .flat_map(|x| (40..64).map(move |y| (x, y)))
            .map(|(x, y)| full.sky_light_at(x, y, 8))
            .collect();
        assert_eq!(snapshots[0], expected);
        assert_eq!(snapshots[1], expected);
    }

    #[test]
    fn incremental_updates_match_a_full_relight() {
        let radius = 1;
        let mut world = flat_world(radius, 40);
        let palette = [
            STONE,
            STONE,
            GLASS,
            TORCH,
            WATER,
            LEAVES,
            BlockState::new(89, 0),
            BlockState::AIR,
            BlockState::AIR,
        ];
        let mut seed = 0x2545_F491u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let span = (radius * 2 + 1) * 16;
        for _ in 0..400 {
            let x = (next() % span as u32) as i32 - radius * 16;
            let z = (next() % span as u32) as i32 - radius * 16;
            let y = 30 + (next() % 24) as i32;
            let state = palette[(next() % palette.len() as u32) as usize];
            lit(&mut world, x, y, z, state);
        }
        let expected = snapshot(&rebuilt(&world, radius), radius);
        assert_eq!(snapshot(&world, radius), expected);
    }
}
