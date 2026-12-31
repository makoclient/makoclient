use std::cmp::Reverse;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use mako_integrated_server::{ChunkColumn, ChunkStore, SavedChunk, Terrain};
use mako_physics::floor_double;
use mako_render::MeshQueue;
use mako_world::light::light_alone;
use mako_world::{BlockState, Column, ColumnPos, SECTION_VOLUME, Section, SectionPos, World};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::chunk_ram::{self, RamStats, RamStore};
use crate::saves::column_from_saved;

const MIN_VIEW: i32 = 2;
const MAX_VIEW: i32 = 64;
const BAKED: i32 = 3;
const UNLOAD_MARGIN: i32 = 2;
const LOD_NEAR_CHUNKS: u32 = 3;
const MAX_WORKERS: usize = 16;
const INTAKE_BUDGET: Duration = Duration::from_millis(2);
const NEAR_FIRST: i32 = 13;
const LOOK_MARGIN: f64 = 0.15;
const TURN_COS: f64 = 0.966;
const RERANK_EVERY: Duration = Duration::from_millis(100);

type Delivery = (i32, i32, Column);
type Job = (i32, i32, Option<SavedChunk>, Option<u64>);
type Parcel = (i32, i32, u64, Box<Column>);
type Order = Reverse<(bool, i32, i32, i32, i32)>;

enum Work {
    Park(Parcel),
    Load(Job),
}

#[derive(Default)]
struct Board {
    jobs: Vec<Job>,
    parcels: Vec<Parcel>,
    stopped: bool,
}

#[derive(Default)]
struct Shared {
    board: Mutex<Board>,
    wake: Condvar,
    done: Mutex<VecDeque<Delivery>>,
    ram: Mutex<RamStore>,
}

impl Shared {
    fn next_work(&self) -> Option<Work> {
        let mut board = self.board.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if board.stopped {
                return None;
            }
            if let Some(parcel) = board.parcels.pop() {
                return Some(Work::Park(parcel));
            }
            if let Some(job) = board.jobs.pop() {
                return Some(Work::Load(job));
            }
            board = self
                .wake
                .wait(board)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn ram(&self) -> std::sync::MutexGuard<'_, RamStore> {
        self.ram.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Practice {
    terrain: Terrain,
    spawn: [f64; 3],
    saved: Arc<ChunkStore>,
    /// The saved chunks as they were when the world was opened, for far terrain that is turned on later.
    opened: Option<Arc<ChunkStore>>,
    center: (i32, i32),
    view: i32,
    full_radius: i32,
    stale: bool,
    evicted: Vec<(i32, i32, SavedChunk)>,
    loaded: FxHashSet<(i32, i32)>,
    outstanding: usize,
    wanted: Vec<(i32, i32)>,
    withdrawn: Vec<Job>,
    arrived: VecDeque<Delivery>,
    parked: FxHashMap<(i32, i32), u64>,
    parked_seq: u64,
    ram_mib: u32,
    ram_on: bool,
    ram_report: bool,
    ram_hits: u64,
    look: Option<Look>,
    ranked: Option<(Look, Instant)>,
    shared: Arc<Shared>,
    paused: bool,
}

impl Practice {
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn spawn(&self) -> [f64; 3] {
        self.spawn
    }

    pub fn settled(&self) -> bool {
        self.outstanding == 0 && self.arrived.is_empty()
    }

    pub fn set_view(&mut self, chunks: u8) {
        let view = i32::from(chunks).clamp(MIN_VIEW, MAX_VIEW);
        if view != self.view {
            self.view = view;
            self.full_radius = self.full_radius.min(view);
            self.stale = true;
        }
    }

    pub fn lod_near_chunks(&self) -> u32 {
        u32::try_from(self.full_radius)
            .unwrap_or(0)
            .max(LOD_NEAR_CHUNKS)
    }

    pub fn columns_around(&self, cx: i32, cz: i32) -> World {
        let mut world = World::new();
        for z in (cz - 1)..=(cz + 1) {
            for x in (cx - 1)..=(cx + 1) {
                let column = column_at(&self.terrain, self.saved.get(x, z), x, z);
                world.insert_column(ColumnPos { x, z }, column);
            }
        }
        world
    }

    pub fn saved_mut(&mut self) -> &mut ChunkStore {
        Arc::make_mut(&mut self.saved)
    }

    /// The terrain and the saved chunks the world was opened with, given out once.
    pub fn take_opened(&mut self) -> Option<(Terrain, Arc<ChunkStore>)> {
        Some((self.terrain, self.opened.take()?))
    }

    pub fn is_changed(&self, cx: i32, cz: i32) -> bool {
        self.saved.get(cx, cz).is_some()
    }

    pub fn keep_edited(&mut self, cx: i32, cz: i32, chunk: SavedChunk) {
        self.saved_mut().insert(cx, cz, chunk.clone());
        self.evicted.push((cx, cz, chunk));
    }

    pub fn take_evicted(&mut self) -> Vec<(i32, i32, SavedChunk)> {
        std::mem::take(&mut self.evicted)
    }

    pub fn set_ram_cap(&mut self, mib: u32) {
        if mib != self.ram_mib {
            self.ram_mib = mib;
            let cap = chunk_ram::cap_bytes(mib, mako_sysmem::total_memory());
            self.ram_on = cap > 0;
            self.shared.ram().set_cap(cap);
        }
    }

    pub fn park(&mut self, cx: i32, cz: i32, column: Column) {
        if !self.ram_on {
            return;
        }
        self.parked_seq += 1;
        self.parked.insert((cx, cz), self.parked_seq);
        self.shared
            .board
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .parcels
            .push((cx, cz, self.parked_seq, Box::new(column)));
        self.shared.wake.notify_one();
    }

    pub fn ram_stats(&self) -> RamStats {
        self.shared.ram().stats()
    }

    fn log_ram(&mut self, always: bool) {
        let stats = self.ram_stats();
        if always || stats.hits != self.ram_hits {
            self.ram_hits = stats.hits;
            log::info!(
                "chunk RAM store: {} columns, {:.1} MiB, {} hits, {} misses",
                stats.columns,
                stats.bytes as f64 / f64::from(1u32 << 20),
                stats.hits,
                stats.misses
            );
        }
    }

    fn unload_far(&mut self) -> Vec<(i32, i32)> {
        let (cx, cz) = self.center;
        let keep = self.view + UNLOAD_MARGIN;
        let far: Vec<(i32, i32)> = self
            .loaded
            .iter()
            .copied()
            .filter(|(x, z)| (x - cx).abs() > keep || (z - cz).abs() > keep)
            .collect();
        for column in &far {
            self.loaded.remove(column);
        }
        far
    }

    pub fn square_ready(
        &self,
        world: &World,
        meshing: &MeshQueue,
        (x, z): (f64, f64),
        radius: i32,
    ) -> bool {
        if radius > self.view {
            return false;
        }
        let center = ColumnPos {
            x: chunk_of(x),
            z: chunk_of(z),
        };
        let loaded = (-radius..=radius).all(|dz| {
            (-radius..=radius).all(|dx| {
                world
                    .column(ColumnPos {
                        x: center.x + dx,
                        z: center.z + dz,
                    })
                    .is_some()
            })
        });
        loaded && !meshing.has_work_near(center, radius)
    }
}

impl Drop for Practice {
    fn drop(&mut self) {
        self.log_ram(true);
        self.shared
            .board
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stopped = true;
        self.shared.wake.notify_all();
    }
}

pub fn open(
    terrain: Terrain,
    saved: ChunkStore,
    start: Option<[f64; 3]>,
) -> (Practice, World, [f64; 3]) {
    let spawn = terrain.spawn_pos();
    let start = start.unwrap_or(spawn);
    let near = (chunk_of(start[0]), chunk_of(start[2]));
    let mut world = World::new();
    let mut loaded = FxHashSet::default();
    let mut baked = Vec::new();
    for z in (near.1 - BAKED)..=(near.1 + BAKED) {
        for x in (near.0 - BAKED)..=(near.0 + BAKED) {
            baked.push((x, z));
        }
    }
    let mut dirty = Vec::new();
    for (x, z, column) in lit_columns(&terrain, &saved, &baked) {
        world.insert_lit_column(ColumnPos { x, z }, column, &mut dirty);
        dirty.clear();
        loaded.insert((x, z));
    }
    let shared = Arc::new(Shared::default());
    let ram_mib = chunk_ram::DEFAULT_CAP_MIB;
    let ram_cap = chunk_ram::cap_bytes(ram_mib, mako_sysmem::total_memory());
    shared.ram().set_cap(ram_cap);
    spawn_workers(terrain, &shared);
    let saved = Arc::new(saved);
    let session = Practice {
        terrain,
        spawn,
        opened: Some(Arc::clone(&saved)),
        saved,
        center: near,
        view: 12,
        full_radius: BAKED,
        stale: true,
        evicted: Vec::new(),
        loaded,
        outstanding: 0,
        wanted: Vec::new(),
        withdrawn: Vec::new(),
        arrived: VecDeque::new(),
        parked: FxHashMap::default(),
        parked_seq: 0,
        ram_mib,
        ram_on: ram_cap > 0,
        ram_report: false,
        ram_hits: 0,
        look: None,
        ranked: None,
        shared,
        paused: false,
    };
    (session, world, start)
}

fn lit_columns(terrain: &Terrain, saved: &ChunkStore, positions: &[(i32, i32)]) -> Vec<Delivery> {
    let per_thread = positions.len().div_ceil(worker_count()).max(1);
    std::thread::scope(|scope| {
        let parts: Vec<_> = positions
            .chunks(per_thread)
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .map(|&(x, z)| (x, z, lit_column(terrain, saved.get(x, z), x, z)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|part| match part.join() {
                Ok(columns) => columns,
                Err(panic) => std::panic::resume_unwind(panic),
            })
            .collect()
    })
}

fn worker_count() -> usize {
    mako_sysmem::background::budget().min(MAX_WORKERS)
}

fn column_at(terrain: &Terrain, saved: Option<&SavedChunk>, cx: i32, cz: i32) -> Column {
    let mut column = match saved {
        Some(chunk) => column_from_saved(chunk),
        None => column_from_chunk(&terrain.chunk(cx, cz)),
    };
    column.biomes = terrain.biomes(cx, cz);
    column
}

fn lit_column(terrain: &Terrain, saved: Option<&SavedChunk>, cx: i32, cz: i32) -> Column {
    light_alone(column_at(terrain, saved, cx, cz))
}

fn load_column(
    terrain: &Terrain,
    shared: &Shared,
    saved: Option<&SavedChunk>,
    seq: Option<u64>,
    cx: i32,
    cz: i32,
) -> Column {
    let packed = seq.and_then(|seq| shared.ram().take((cx, cz), seq));
    match packed.as_deref().and_then(chunk_ram::unpack) {
        Some(mut column) => {
            column.biomes = terrain.biomes(cx, cz);
            light_alone(column)
        }
        None => lit_column(terrain, saved, cx, cz),
    }
}

fn spawn_workers(terrain: Terrain, shared: &Arc<Shared>) {
    for index in 0..worker_count() {
        let shared = Arc::clone(shared);
        let spawned = std::thread::Builder::new()
            .name(format!("mako-terrain-{index}"))
            .spawn(move || {
                mako_sysmem::background::lower_current_thread();
                while let Some(work) = shared.next_work() {
                    let slot = mako_sysmem::background::slot();
                    match work {
                        Work::Park((cx, cz, seq, column)) => {
                            let packed = chunk_ram::pack(&column);
                            drop(column);
                            shared.ram().put((cx, cz), seq, packed);
                        }
                        Work::Load((cx, cz, saved, seq)) => {
                            let column =
                                load_column(&terrain, &shared, saved.as_ref(), seq, cx, cz);
                            drop(slot);
                            shared
                                .done
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .push_back((cx, cz, column));
                        }
                    }
                }
            });
        if let Err(error) = spawned {
            log::warn!("cannot start a terrain thread: {error}");
        }
    }
}

impl Practice {
    pub fn set_look(&mut self, look: Look) {
        self.look = Some(look);
    }

    fn turned(&self) -> bool {
        let Some(look) = &self.look else {
            return false;
        };
        match &self.ranked {
            Some((ranked, at)) => look.turned_from(ranked) && at.elapsed() >= RERANK_EVERY,
            None => true,
        }
    }

    fn rerank(&mut self) {
        let mut jobs = std::mem::take(
            &mut self
                .shared
                .board
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .jobs,
        );
        let look = self.look;
        jobs.sort_by_cached_key(|job| order(self.center, look.as_ref(), job.0, job.1));
        self.ranked = look.map(|look| (look, Instant::now()));
        let mut board = self
            .shared
            .board
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        jobs.append(&mut board.jobs);
        board.jobs = jobs;
        drop(board);
        self.shared.wake.notify_all();
    }

    pub fn view_ready(
        &self,
        world: &World,
        meshing: &MeshQueue,
        look: &Look,
        sees: impl Fn(SectionPos) -> bool,
    ) -> bool {
        let (cx, cz) = (chunk_of(look.x), chunk_of(look.z));
        let view = self.view;
        let wanted =
            |pos: SectionPos| (pos.x - cx).abs() <= view && (pos.z - cz).abs() <= view && sees(pos);
        let loaded = (-view..=view).all(|dz| {
            (-view..=view).all(|dx| {
                let (x, z) = (cx + dx, cz + dz);
                !look.sees(x, z) || world.column(ColumnPos { x, z }).is_some()
            })
        });
        loaded && !meshing.has_work_where(wanted)
    }

    pub fn grow(&mut self, x: f64, z: f64) -> Vec<(i32, i32)> {
        if self.paused {
            return Vec::new();
        }
        let cx = chunk_of(x);
        let cz = chunk_of(z);
        let mut removed = Vec::new();
        if self.stale || (cx, cz) != self.center {
            let moved = (cx - self.center.0).abs().max((cz - self.center.1).abs());
            self.full_radius = (self.full_radius - moved).max(0);
            self.center = (cx, cz);
            self.stale = false;
            self.ram_report = true;
            removed = self.unload_far();
            self.refill();
        } else if self.turned() {
            self.rerank();
        }
        let before = self.arrived.len();
        self.arrived.append(
            &mut self
                .shared
                .done
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        self.outstanding = self.outstanding.saturating_sub(self.arrived.len() - before);
        if self.settled() {
            self.full_radius = self.view;
            if std::mem::take(&mut self.ram_report) {
                self.log_ram(false);
            }
        }
        removed
    }

    pub fn deliver(&mut self, mut insert: impl FnMut(Delivery)) {
        if self.paused {
            return;
        }
        let started = Instant::now();
        while started.elapsed() < INTAKE_BUDGET {
            let Some(delivery) = self.next_arrival() else {
                break;
            };
            insert(delivery);
        }
    }

    fn next_arrival(&mut self) -> Option<Delivery> {
        while let Some(delivery) = self.arrived.pop_front() {
            if self.loaded.contains(&(delivery.0, delivery.1)) {
                return Some(delivery);
            }
        }
        None
    }

    fn refill(&mut self) {
        self.withdraw();
        self.plan();
        self.publish();
    }

    fn withdraw(&mut self) {
        self.withdrawn.clear();
        std::mem::swap(
            &mut self
                .shared
                .board
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .jobs,
            &mut self.withdrawn,
        );
        self.outstanding = self.outstanding.saturating_sub(self.withdrawn.len());
        for (x, z, _, seq) in self.withdrawn.drain(..) {
            self.loaded.remove(&(x, z));
            if let Some(seq) = seq {
                self.parked.insert((x, z), seq);
            }
        }
    }

    fn plan(&mut self) {
        let (cx, cz) = self.center;
        self.wanted.clear();
        for dz in -self.view..=self.view {
            for dx in -self.view..=self.view {
                let (x, z) = (cx + dx, cz + dz);
                if self.loaded.insert((x, z)) {
                    self.wanted.push((x, z));
                }
            }
        }
        self.outstanding += self.wanted.len();
        let look = self.look;
        self.wanted
            .sort_unstable_by_key(|&(x, z)| order(self.center, look.as_ref(), x, z));
        self.ranked = look.map(|look| (look, Instant::now()));
    }

    fn publish(&mut self) {
        if self.wanted.is_empty() {
            return;
        }
        let saved = &self.saved;
        let parked = &mut self.parked;
        self.withdrawn.extend(
            self.wanted
                .drain(..)
                .map(|(x, z)| (x, z, saved.get(x, z).cloned(), parked.remove(&(x, z)))),
        );
        std::mem::swap(
            &mut self
                .shared
                .board
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .jobs,
            &mut self.withdrawn,
        );
        self.shared.wake.notify_all();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub x: f64,
    pub z: f64,
    pub dir: [f64; 2],
    pub cos_half: f64,
}

impl Look {
    pub fn new(x: f64, z: f64, yaw: f32, half_fov: f32) -> Self {
        let (sin, cos) = f64::from(yaw).sin_cos();
        let half = (f64::from(half_fov) + LOOK_MARGIN).min(std::f64::consts::PI);
        Self {
            x,
            z,
            dir: [-sin, -cos],
            cos_half: half.cos(),
        }
    }

    pub fn sees(&self, cx: i32, cz: i32) -> bool {
        let (ex, ez) = (chunk_of(self.x), chunk_of(self.z));
        if (cx - ex).abs() <= 1 && (cz - ez).abs() <= 1 {
            return true;
        }
        let x0 = f64::from(cx) * 16.0 - self.x;
        let z0 = f64::from(cz) * 16.0 - self.z;
        [
            (0.0, 0.0),
            (16.0, 0.0),
            (0.0, 16.0),
            (16.0, 16.0),
            (8.0, 8.0),
        ]
        .iter()
        .any(|&(ox, oz)| {
            let (vx, vz) = (x0 + ox, z0 + oz);
            vx * self.dir[0] + vz * self.dir[1] >= vx.hypot(vz) * self.cos_half
        })
    }

    fn turned_from(&self, other: &Self) -> bool {
        self.dir[0] * other.dir[0] + self.dir[1] * other.dir[1] < TURN_COS
    }
}

fn order(center: (i32, i32), look: Option<&Look>, x: i32, z: i32) -> Order {
    let (dx, dz) = ((x - center.0).abs(), (z - center.1).abs());
    let near = dx.max(dz) <= NEAR_FIRST;
    let later = !near && look.is_some_and(|look| !look.sees(x, z));
    Reverse((later, dx.max(dz), dx + dz, x, z))
}

fn chunk_of(value: f64) -> i32 {
    floor_double(value).div_euclid(16)
}

pub fn column_from_chunk(chunk: &ChunkColumn) -> Column {
    let mut column = Column::empty();
    let mut states = [BlockState::AIR; SECTION_VOLUME];
    for (y, slot) in column.sections.iter_mut().enumerate() {
        // A section that was filled and emptied again counts as missing.
        let Some(blocks) = chunk
            .section(y)
            .filter(|blocks| blocks.iter().any(|&state| state != BlockState::AIR.0))
        else {
            continue;
        };
        for (state, block) in states.iter_mut().zip(blocks) {
            *state = BlockState(*block);
        }
        *slot = Some(Section::pack(&states));
    }
    column
}

#[cfg(test)]
pub fn world_from_arena(arena: &mako_integrated_server::PrewarmedArena) -> World {
    let mut world = World::new();
    arena.template().for_each_chunk(|chunk| {
        let cx = chunk.cx();
        let cz = chunk.cz();
        world.insert_column(ColumnPos { x: cx, z: cz }, column_from_chunk(&chunk));
    });
    world
}

#[cfg(test)]
mod tests {
    use mako_integrated_server::{
        IntegratedServerHandle, KitPreset, ProtocolVersion, SandboxConfig,
    };
    use mako_world::BlockState;

    use super::*;

    fn block_in(column: &Column, lx: usize, y: i32, lz: usize) -> BlockState {
        let Some(section) = column.sections[(y >> 4) as usize].as_ref() else {
            return BlockState::AIR;
        };
        section.blocks()[Section::index(lx, (y & 15) as usize, lz)]
    }

    fn arena_config() -> SandboxConfig {
        SandboxConfig {
            protocol: ProtocolVersion::V1_8_9,
            bots: 2,
            bot_mode: mako_integrated_server::BotMode::CounterHit,
            render_distance: 4,
            kit: KitPreset::PvPStandard,
        }
    }

    #[test]
    fn a_column_holds_the_blocks_of_its_chunk_and_no_empty_sections() {
        let mut chunk = Terrain::new(0).chunk(-3, 5);
        assert!(chunk.set(-3 * 16 + 2, 250, 5 * 16 + 9, 20 << 4));
        let column = column_from_chunk(&chunk);
        for (sy, section) in column.sections.iter().enumerate() {
            let base = sy as i32 * 16;
            let mut filled = false;
            for y in base..base + 16 {
                for lz in 0..16 {
                    for lx in 0..16 {
                        let state = chunk.get(-3 * 16 + lx, y, 5 * 16 + lz);
                        filled |= state != 0;
                        assert_eq!(
                            block_in(&column, lx as usize, y, lz as usize),
                            BlockState(state)
                        );
                    }
                }
            }
            assert_eq!(section.is_some(), filled, "section {sy}");
        }
        assert!(
            column_from_chunk(&ChunkColumn::air(0, 0))
                .sections
                .iter()
                .all(Option::is_none)
        );
    }

    #[test]
    fn arena_loads_spawn_stone_and_a_kit_pad() {
        let arena = IntegratedServerHandle::prewarm_arena(&arena_config());
        let world = world_from_arena(&arena);
        assert_eq!(world.block(0, 64, 0), BlockState::new(1, 0));
        assert_eq!(world.block(-3, 64, -4), BlockState::new(35, 14));
        assert!(world.column(ColumnPos { x: 0, z: 0 }).is_some());
    }

    #[test]
    fn overworld_has_bedrock_spawn_and_grows_outward() {
        let (mut session, world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        let x = floor_double(spawn[0]);
        let z = floor_double(spawn[2]);
        let y = floor_double(spawn[1]) - 1;
        assert_eq!(world.block(x, 0, z), BlockState::new(7, 0));
        assert!(!world.block(x, y, z).is_air());
        assert_eq!(world.sky_light_at(x, y + 2, z), 15);
        session.grow(spawn[0], spawn[2]);
        let mut moved = Vec::new();
        for _ in 0..600 {
            session.grow(spawn[0] + 80.0, spawn[2]);
            moved.extend(arrivals(&mut session));
            if moved.len() >= 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(moved.len() >= 2);
    }

    #[test]
    fn the_columns_around_a_cell_come_from_the_saved_edits() {
        let mut column = Column::empty();
        column.sections[4] = Some(Section::empty());
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 40, z: -40 }, column);
        world.set_block(640, 70, -640, BlockState::new(26, 8));
        let edited = world.column(ColumnPos { x: 40, z: -40 }).unwrap();
        let mut saved = ChunkStore::default();
        saved.insert(40, -40, crate::saves::saved_chunk(edited));
        let (session, _world, _spawn) = open(Terrain::new(0), saved, None);
        let around = session.columns_around(40, -40);
        assert_eq!(around.block(640, 70, -640), BlockState::new(26, 8));
        assert!(around.column(ColumnPos { x: 41, z: -41 }).is_some());
    }

    fn arrivals(session: &mut Practice) -> Vec<Delivery> {
        std::iter::from_fn(|| session.next_arrival()).collect()
    }

    #[test]
    fn columns_in_view_load_before_nearer_columns_behind() {
        let look = Look::new(8.0, 8.0, 0.0, 0.9);
        assert!(look.sees(0, -30));
        assert!(!look.sees(0, 20));
        assert!(look.sees(0, 1));
        let center = (0, 0);
        assert!(order(center, Some(&look), 0, -30) > order(center, Some(&look), 0, 20));
        assert!(order(center, Some(&look), 0, 5) > order(center, Some(&look), 0, -30));
        assert!(order(center, None, 0, 20) > order(center, None, 0, -30));
    }

    #[test]
    fn a_paused_world_streams_no_chunks_until_it_resumes() {
        let (mut session, mut world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        session.set_view(5);
        session.set_paused(true);
        let before = world.columns().count();
        for _ in 0..20 {
            assert!(session.grow(spawn[0] + 500.0, spawn[2]).is_empty());
            session.deliver(|_| panic!("nothing arrives while paused"));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(session.outstanding, 0);
        assert!(session.arrived.is_empty());
        assert_eq!(world.columns().count(), before);
        session.set_paused(false);
        deliver_all(&mut session, &mut world, spawn);
        assert!(world.columns().count() > before);
    }

    #[test]
    fn delivery_stops_when_the_frame_budget_is_spent() {
        let (mut session, _world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        session.set_view(5);
        let deadline = Instant::now() + Duration::from_secs(300);
        while session.arrived.len() < 2 && Instant::now() < deadline {
            session.grow(spawn[0], spawn[2]);
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut taken = 0;
        session.deliver(|_| {
            taken += 1;
            std::thread::sleep(INTAKE_BUDGET);
        });
        assert_eq!(taken, 1);
        assert!(!session.arrived.is_empty());
        assert!(!session.settled());
    }

    fn deliver_all(session: &mut Practice, world: &mut World, at: [f64; 3]) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
        while std::time::Instant::now() < deadline {
            session.grow(at[0], at[2]);
            let added = arrivals(session);
            if added.is_empty() && session.settled() {
                return;
            }
            if added.is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            for (cx, cz, column) in added {
                let mut dirty = Vec::new();
                world.insert_lit_column(ColumnPos { x: cx, z: cz }, column, &mut dirty);
            }
        }
        panic!("the session did not settle");
    }

    fn assert_matches_full_relight(world: &World) {
        let mut fresh = World::new();
        for (pos, column) in world.columns() {
            fresh.insert_column(*pos, column.clone());
        }
        fresh.compute_light();
        let mut wrong = 0;
        let mut first = None;
        for (pos, _) in world.columns() {
            for lx in 0..16 {
                for lz in 0..16 {
                    let (x, z) = (pos.x * 16 + lx, pos.z * 16 + lz);
                    for y in 0..256 {
                        let got = (world.sky_light_at(x, y, z), world.block_light_at(x, y, z));
                        let want = (fresh.sky_light_at(x, y, z), fresh.block_light_at(x, y, z));
                        if got != want {
                            wrong += 1;
                            first.get_or_insert(([x, y, z], got, want));
                        }
                    }
                }
            }
        }
        assert_eq!(wrong, 0, "first wrong cell (pos, got, want): {first:?}");
    }

    #[test]
    fn delivered_columns_light_like_a_full_relight() {
        let (mut session, mut world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        let away = [spawn[0] + 48.0, spawn[1], spawn[2] + 32.0];
        deliver_all(&mut session, &mut world, away);
        assert!(world.columns().count() > 49);
        assert_matches_full_relight(&world);
    }

    #[test]
    fn saved_columns_light_like_generated_ones() {
        let terrain = Terrain::new(7);
        let spawn = terrain.spawn_pos();
        let (cx, cz) = (chunk_of(spawn[0]) + 4, chunk_of(spawn[2]));
        let mut store = ChunkStore::default();
        let mut column = column_at(&terrain, None, cx, cz);
        let top = (0..16)
            .rev()
            .find(|&sy| column.sections[sy].is_some())
            .unwrap_or(0);
        column.sections[top + 1]
            .get_or_insert_with(Section::empty)
            .set(8, 0, 8, BlockState::new(89, 0));
        store.insert(cx, cz, crate::saves::saved_chunk(&column));
        let (mut session, mut world, _) = open(terrain, store, None);
        deliver_all(&mut session, &mut world, spawn);
        assert!(world.column(ColumnPos { x: cx, z: cz }).is_some());
        assert_matches_full_relight(&world);
    }

    #[test]
    fn a_hole_dug_in_a_delivered_column_is_lit_by_the_sky() {
        let (mut session, mut world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        let away = [spawn[0] + 64.0, spawn[1], spawn[2]];
        deliver_all(&mut session, &mut world, away);
        let x = floor_double(away[0]);
        let z = floor_double(away[2]);
        let top = (0..256)
            .rev()
            .find(|&y| !world.block(x, y, z).is_air())
            .unwrap_or(0);
        let mut dirty = Vec::new();
        for y in [top, top - 1] {
            world.set_block_lit(x, y, z, BlockState::AIR, &mut dirty);
        }
        assert_eq!(world.sky_light_at(x, top - 1, z), 15);
        assert_matches_full_relight(&world);
    }

    #[test]
    fn a_view_of_64_queues_every_column_of_the_world_nearest_first() {
        let (mut session, _world, _spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        session.set_view(64);
        assert_eq!(session.view, 64);
        session.plan();
        let side = (64 * 2 + 1) as usize;
        let baked = (BAKED * 2 + 1) as usize;
        assert_eq!(session.wanted.len(), side * side - baked * baked);
        let (cx, cz) = session.center;
        let rings: Vec<i32> = session
            .wanted
            .iter()
            .rev()
            .map(|(x, z)| (x - cx).abs().max((z - cz).abs()))
            .collect();
        assert!(rings.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_eq!(rings[0], BAKED + 1);
    }

    #[test]
    fn the_far_terrain_hole_follows_the_fully_loaded_square() {
        let (mut session, mut world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        session.set_view(5);
        assert_eq!(session.lod_near_chunks(), LOD_NEAR_CHUNKS);
        deliver_all(&mut session, &mut world, spawn);
        assert!(session.settled());
        assert_eq!(session.lod_near_chunks(), 5);
        session.grow(spawn[0] + 16.0, spawn[2]);
        assert!(!session.settled());
        assert_eq!(session.lod_near_chunks(), 4);
        session.set_view(2);
        assert_eq!(session.lod_near_chunks(), LOD_NEAR_CHUNKS);
    }

    #[test]
    fn a_settled_session_does_not_rescan_its_square_every_frame() {
        let (mut session, mut world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        session.set_view(4);
        deliver_all(&mut session, &mut world, spawn);
        assert!(session.settled());
        assert!(!session.stale);
        session.grow(spawn[0], spawn[2]);
        assert!(session.settled() && !session.stale);
        session.set_view(6);
        assert!(session.stale);
        session.grow(spawn[0], spawn[2]);
        assert!(!session.settled());
    }

    #[test]
    fn a_small_view_queues_only_the_square_around_the_player() {
        let (mut session, _world, _spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        session.set_view(8);
        session.plan();
        let side = 8 * 2 + 1;
        let baked = (BAKED * 2 + 1) as usize;
        assert_eq!(session.wanted.len(), side * side - baked * baked);
    }

    #[test]
    fn delivered_columns_leave_no_stale_meshes() {
        use mako_render::mesher::Mesher;
        use mako_world::SectionPos;
        let (mut session, mut world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        session.set_view(5);
        let mut mesher = Mesher::new();
        let mut meshes = std::collections::HashMap::new();
        let mut dirty: Vec<SectionPos> = world
            .columns()
            .flat_map(|(pos, _)| {
                (0..16).map(|y| SectionPos {
                    x: pos.x,
                    y,
                    z: pos.z,
                })
            })
            .collect();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
        while std::time::Instant::now() < deadline {
            for pos in dirty.drain(..) {
                meshes.insert(pos, mesher.mesh_section(&world, pos));
            }
            session.grow(spawn[0], spawn[2]);
            let added = arrivals(&mut session);
            if added.is_empty() {
                if session.settled() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            for (cx, cz, column) in added {
                world.insert_lit_column(ColumnPos { x: cx, z: cz }, column, &mut dirty);
            }
        }
        assert_eq!(world.columns().count(), 121);
        let stale: Vec<_> = meshes
            .iter()
            .filter(|(pos, mesh)| mesher.mesh_section(&world, **pos) != **mesh)
            .map(|(pos, _)| *pos)
            .collect();
        assert!(stale.is_empty(), "stale sections: {stale:?}");
    }

    fn unload(session: &mut Practice, world: &mut World, cx: i32, cz: i32) {
        let pos = ColumnPos { x: cx, z: cz };
        let edited = world.is_edited(pos);
        if let Some(column) = world.remove_column(pos) {
            if edited {
                session.keep_edited(cx, cz, crate::saves::saved_chunk(&column));
            }
            session.park(cx, cz, column);
        }
    }

    fn wait_parked(session: &Practice) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while session.ram_stats().columns < session.parked.len() {
            assert!(
                Instant::now() < deadline,
                "parked columns never reached RAM"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn edit_walk_away(seed: i64) -> (Practice, World, [f64; 3], [i32; 3]) {
        let (mut session, mut world, spawn) = open(Terrain::new(seed), ChunkStore::default(), None);
        session.set_view(2);
        settle(&mut session, &mut world, spawn[0], spawn[2]);
        let at = [floor_double(spawn[0]), 200, floor_double(spawn[2])];
        world.set_block(at[0], at[1], at[2], BlockState::new(20, 0));
        settle(&mut session, &mut world, spawn[0] + 320.0, spawn[2]);
        wait_parked(&session);
        (session, world, spawn, at)
    }

    #[test]
    fn the_chunks_the_world_was_opened_with_are_given_out_once_and_without_later_edits() {
        let stored = |state| SavedChunk {
            sections: vec![(4, Section::pack(&[BlockState(state); SECTION_VOLUME]))],
        };
        let mut saved = ChunkStore::default();
        saved.insert(9, 9, stored(16));
        let (mut session, _, _) = open(Terrain::new(0), saved, None);
        session.keep_edited(9, 9, stored(32));
        session.saved_mut().insert(8, 8, stored(32));
        let (_, opened) = session.take_opened().unwrap();
        assert_eq!(opened.get(9, 9), Some(&stored(16)));
        assert_eq!(opened.len(), 1);
        assert_eq!(session.saved.get(9, 9), Some(&stored(32)));
        assert!(session.take_opened().is_none());
    }

    #[test]
    fn an_edited_column_comes_back_from_ram() {
        let (mut session, mut world, spawn, at) = edit_walk_away(0);
        let pos = (at[0].div_euclid(16), at[2].div_euclid(16));
        assert!(session.saved_mut().remove(pos.0, pos.1));
        let before = session.ram_stats();
        settle(&mut session, &mut world, spawn[0], spawn[2]);
        assert_eq!(world.block(at[0], at[1], at[2]), BlockState::new(20, 0));
        let after = session.ram_stats();
        assert!(after.hits >= before.hits + 25, "{before:?} -> {after:?}");
    }

    #[test]
    fn an_edited_column_evicted_from_ram_comes_back_from_the_save() {
        let (mut session, mut world, spawn, at) = edit_walk_away(3);
        session.shared.ram().set_cap(0);
        assert_eq!(session.ram_stats().columns, 0);
        settle(&mut session, &mut world, spawn[0], spawn[2]);
        assert_eq!(world.block(at[0], at[1], at[2]), BlockState::new(20, 0));
        let stats = session.ram_stats();
        assert_eq!(stats.hits, 0);
        assert!(stats.misses >= 25);
    }

    #[test]
    fn a_ram_column_matches_a_fresh_one() {
        let terrain = Terrain::new(5);
        let column = column_at(&terrain, None, 4, -9);
        let shared = Shared::default();
        shared.ram().set_cap(usize::MAX);
        shared.ram().put((4, -9), 1, chunk_ram::pack(&column));
        let back = load_column(&terrain, &shared, None, Some(1), 4, -9);
        let fresh = lit_column(&terrain, None, 4, -9);
        for y in 0..16 {
            let parts = |c: &Column| {
                c.sections[y].as_ref().map(|s| {
                    (
                        s.blocks().to_vec(),
                        format!("{:?}", s.block_light()),
                        format!("{:?}", s.sky_light()),
                    )
                })
            };
            assert_eq!(parts(&back), parts(&fresh), "section {y}");
        }
        assert_eq!(back.biomes, fresh.biomes);
    }

    fn settle(session: &mut Practice, world: &mut World, x: f64, z: f64) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
        while std::time::Instant::now() < deadline {
            for (cx, cz) in session.grow(x, z) {
                unload(session, world, cx, cz);
            }
            for (cx, cz, column) in arrivals(session) {
                world.insert_column(ColumnPos { x: cx, z: cz }, column);
            }
            if session.settled() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("the world did not settle");
    }

    #[test]
    fn the_world_refills_around_a_player_far_from_spawn() {
        let (mut session, mut world, _spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        session.set_view(2);
        let (x, z) = (160_000.5, -240_000.5);
        settle(&mut session, &mut world, x, z);
        let (cx, cz) = (chunk_of(x), chunk_of(z));
        for dz in -2..=2 {
            for dx in -2..=2 {
                let pos = ColumnPos {
                    x: cx + dx,
                    z: cz + dz,
                };
                assert!(world.column(pos).is_some(), "missing {dx},{dz}");
            }
        }
        assert!(session.lod_near_chunks() > 0);
    }

    #[test]
    fn a_long_walk_keeps_the_loaded_columns_bounded() {
        let (mut session, mut world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        let view = 2;
        session.set_view(view as u8);
        let limit = ((2 * view + 5) * (2 * view + 5)) as usize;
        let mut most = 0;
        for step in 0..200 {
            let x = spawn[0] + f64::from(step) * 16.0;
            settle(&mut session, &mut world, x, spawn[2]);
            most = most.max(world.columns().count());
            assert!(world.columns().count() <= limit, "step {step}");
            assert!(session.loaded.len() <= limit);
        }
        assert!(most > ((2 * view + 1) * (2 * view + 1)) as usize);
        let here = chunk_of(spawn[0] + 199.0 * 16.0);
        assert!(
            world
                .column(ColumnPos {
                    x: here,
                    z: chunk_of(spawn[2])
                })
                .is_some()
        );
        assert!(
            world
                .column(ColumnPos {
                    x: here - 20,
                    z: chunk_of(spawn[2])
                })
                .is_none()
        );
    }

    #[test]
    fn an_edited_column_survives_unloading_and_loading_again() {
        let (mut session, mut world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        session.set_view(2);
        let (bx, bz) = (floor_double(spawn[0]), floor_double(spawn[2]));
        world.set_block(bx, 200, bz, BlockState::new(20, 0));
        let pos = ColumnPos {
            x: bx.div_euclid(16),
            z: bz.div_euclid(16),
        };
        assert!(world.is_edited(pos));
        let removed = world.is_edited(pos);
        let column = world.remove_column(pos).expect("column");
        assert!(removed);
        session.keep_edited(pos.x, pos.z, crate::saves::saved_chunk(&column));
        assert_eq!(session.take_evicted().len(), 1);
        let back = column_at(
            &Terrain::new(0),
            session.saved.get(pos.x, pos.z),
            pos.x,
            pos.z,
        );
        assert_eq!(
            block_in(
                &back,
                bx.rem_euclid(16) as usize,
                200,
                bz.rem_euclid(16) as usize
            ),
            BlockState::new(20, 0)
        );
    }

    fn noop_renderer() -> mako_render::WorldRenderer {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::NOOP,
            backend_options: wgpu::BackendOptions {
                noop: wgpu::NoopBackendOptions {
                    enable: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let queue = mako_render::queue_gate::GatedQueue::new(queue, Default::default());
        let uniforms = mako_render::frame_uniforms::FrameUniforms::new(&device);
        mako_render::WorldRenderer::new(
            &device,
            &queue,
            &uniforms,
            &mako_render::checker_atlas(),
            wgpu::TextureFormat::Bgra8UnormSrgb,
            adapter.get_info().device_type,
            false,
        )
    }

    fn fake_render(data: &mut [u64]) -> u64 {
        let mut acc = 0u64;
        for _ in 0..1200 {
            for v in data.iter_mut() {
                *v = v.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                acc ^= *v;
            }
        }
        acc
    }

    #[test]
    #[ignore = "measurement, run with --release --ignored --nocapture"]
    fn load_phase_frame_times() {
        let view: u8 = std::env::var("MAKO_LOAD_VIEW")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(12);
        let mut data = vec![1u64; 4096];
        let calibrate = Instant::now();
        let mut sink = 0;
        for _ in 0..50 {
            sink ^= fake_render(&mut data);
        }
        let idle = calibrate.elapsed() / 50;
        let mut renderer = noop_renderer();
        let mut queue = MeshQueue::default();
        let started = Instant::now();
        let (mut session, mut world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        let mut initial = Vec::new();
        for (pos, _) in world.columns() {
            for y in 0..16 {
                initial.push(mako_world::SectionPos {
                    x: pos.x,
                    y,
                    z: pos.z,
                });
            }
        }
        queue.push(&initial);
        session.set_view(view);
        let eye = glam::Vec3::new(spawn[0] as f32, spawn[1] as f32 + 1.62, spawn[2] as f32);
        let mut frames = Vec::new();
        let mut intake = Vec::new();
        let mut pumps = Vec::new();
        let mut ready = [None, None];
        let mut relit = Vec::new();
        while started.elapsed() < Duration::from_secs(60) {
            let frame = Instant::now();
            session.grow(spawn[0], spawn[2]);
            session.deliver(|(cx, cz, column)| {
                world.insert_lit_column(ColumnPos { x: cx, z: cz }, column, &mut relit);
                queue.push(&relit);
                relit.clear();
            });
            intake.push(frame.elapsed());
            sink ^= fake_render(&mut data);
            let pump = Instant::now();
            queue.pump(&world, &mut renderer, eye, Duration::from_millis(2));
            pumps.push(pump.elapsed());
            for (slot, radius) in ready.iter_mut().zip([8, 12]) {
                if slot.is_none()
                    && session.square_ready(&world, &queue, (spawn[0], spawn[2]), radius)
                {
                    *slot = Some(started.elapsed());
                }
            }
            frames.push(frame.elapsed());
            if ready[1].is_some() {
                break;
            }
        }
        let stats = |samples: &mut Vec<Duration>| {
            samples.sort_unstable();
            let at = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
            format!(
                "median {:.2} p99 {:.2} worst {:.2} ms",
                at(0.5).as_secs_f64() * 1e3,
                at(0.99).as_secs_f64() * 1e3,
                at(1.0).as_secs_f64() * 1e3
            )
        };
        println!(
            "view {view}: idle render {:.2} ms, r8 {:?} r12 {:?}, {} frames",
            idle.as_secs_f64() * 1e3,
            ready[0],
            ready[1],
            frames.len()
        );
        println!("  frame  {}", stats(&mut frames));
        println!("  intake {}", stats(&mut intake));
        println!("  pump   {}", stats(&mut pumps));
        assert_ne!(sink, 1);
    }

    #[test]
    #[ignore = "measurement, run with --release --ignored --nocapture"]
    fn world_load_main_thread_cost() {
        let view: u8 = std::env::var("MAKO_LOAD_VIEW")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8);
        for seed in [0, 1, 2] {
            for time in [6_000, 18_000] {
                measure_load(view, seed, time);
            }
        }
    }

    fn cpu_now() -> Duration {
        mako_sysmem::thread_cpu_time().unwrap_or_default()
    }

    #[derive(Default)]
    struct Spent {
        wall: Vec<Duration>,
        cpu: Vec<Duration>,
    }

    impl Spent {
        fn measure<T>(&mut self, work: impl FnOnce() -> T) -> T {
            let (wall, cpu) = (Instant::now(), cpu_now());
            let out = work();
            self.cpu.push(cpu_now().saturating_sub(cpu));
            self.wall.push(wall.elapsed());
            out
        }

        fn line(&mut self, name: &str) -> String {
            format!(
                "  {name:<11} wall {}\n  {:<11} cpu  {}",
                summary(&mut self.wall),
                "",
                summary(&mut self.cpu)
            )
        }
    }

    fn measure_load(view: u8, seed: i64, time: u64) {
        use crate::block_ticks::BlockTicks;
        use crate::mobs::Mobs;
        use crate::survival::{Mode, Rng, Survival};
        const RUN: Duration = Duration::from_secs(20);
        let (mut session, mut world, spawn) = open(Terrain::new(seed), ChunkStore::default(), None);
        session.set_view(view);
        let mut mobs = Mobs::seeded(Rng::new(7));
        let mut survival = Survival::new(Mode::Survival, spawn, Some(time));
        let mut player = mako_physics::Player::new(spawn[0], spawn[1], spawn[2], 0.0, 0.0);
        let mut ticks = BlockTicks::new(&mut world, 1);
        ticks.set_radius(view);
        let loaded: Vec<_> = world.columns().map(|(pos, _)| *pos).collect();
        for pos in loaded {
            ticks.adopt_column(&world, pos);
            mobs.populate(&world, (pos.x, pos.z));
        }
        let mut intake = Spent::default();
        let mut tick = Spent::default();
        let mut mob = Spent::default();
        let mut block = Spent::default();
        let mut relit = Vec::new();
        let mut blasted = Vec::new();
        let clock = Instant::now();
        let mut next_tick = clock;
        while clock.elapsed() < RUN {
            intake.measure(|| {
                session.grow(spawn[0], spawn[2]);
                session.deliver(|(cx, cz, column)| {
                    world.insert_lit_column(ColumnPos { x: cx, z: cz }, column, &mut relit);
                    relit.clear();
                    mobs.populate(&world, (cx, cz));
                    ticks.adopt_column(&world, ColumnPos { x: cx, z: cz });
                });
            });
            if Instant::now() >= next_tick {
                next_tick += Duration::from_millis(50);
                tick.measure(|| {
                    survival.tick(&mut world, &mut player, |_| None);
                    mob.measure(|| {
                        mobs.tick(&mut world, &mut player, &mut survival, &mut blasted);
                    });
                    blasted.clear();
                    block.measure(|| ticks.tick(&mut world, [spawn[0], spawn[2]], 0));
                    ticks.output().dirty.clear();
                });
            }
            std::thread::sleep(Duration::from_micros(500));
        }
        println!(
            "view {view} seed {seed} time {time}: {} ticks, {} mobs",
            tick.wall.len(),
            mobs.len()
        );
        println!("{}", intake.line("intake"));
        println!("{}", tick.line("tick"));
        println!("{}", mob.line("mob tick"));
        println!("{}", block.line("block tick"));
    }

    #[test]
    #[ignore = "measurement, run with --release --ignored --nocapture"]
    fn walk_back_frame_times() {
        let view: u8 = std::env::var("MAKO_LOAD_VIEW")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(12);
        let mut data = vec![1u64; 4096];
        let mut sink = 0;
        for ram_mib in [0, chunk_ram::DEFAULT_CAP_MIB] {
            let (mut session, mut world, spawn) =
                open(Terrain::new(0), ChunkStore::default(), None);
            session.set_view(view);
            session.set_ram_cap(ram_mib);
            settle(&mut session, &mut world, spawn[0], spawn[2]);
            let away = spawn[0] + f64::from(2 * i32::from(view) + 8) * 16.0;
            settle(&mut session, &mut world, away, spawn[2]);
            wait_parked(&session);
            let mut renderer = noop_renderer();
            let mut queue = MeshQueue::default();
            let eye = glam::Vec3::new(spawn[0] as f32, spawn[1] as f32 + 1.62, spawn[2] as f32);
            let mut frames = Vec::new();
            let mut ready = [None, None];
            let mut relit = Vec::new();
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(60) {
                let frame = Instant::now();
                for (cx, cz) in session.grow(spawn[0], spawn[2]) {
                    unload(&mut session, &mut world, cx, cz);
                }
                session.deliver(|(cx, cz, column)| {
                    world.insert_lit_column(ColumnPos { x: cx, z: cz }, column, &mut relit);
                    queue.push(&relit);
                    relit.clear();
                });
                sink ^= fake_render(&mut data);
                queue.pump(&world, &mut renderer, eye, Duration::from_millis(2));
                for (slot, radius) in ready.iter_mut().zip([8, i32::from(view).min(12)]) {
                    if slot.is_none()
                        && session.square_ready(&world, &queue, (spawn[0], spawn[2]), radius)
                    {
                        *slot = Some(started.elapsed());
                    }
                }
                frames.push(frame.elapsed());
                if ready[1].is_some() {
                    break;
                }
            }
            frames.sort_unstable();
            let at = |q: f64| frames[((frames.len() - 1) as f64 * q).round() as usize];
            let stats = session.ram_stats();
            println!(
                "view {view}, RAM {ram_mib} MiB: r8 {:?} r{} {:?}, {} frames, median {:.2} p99 {:.2} worst {:.2} ms, store {} columns {:.1} MiB, {} hits",
                ready[0],
                i32::from(view).min(12),
                ready[1],
                frames.len(),
                at(0.5).as_secs_f64() * 1e3,
                at(0.99).as_secs_f64() * 1e3,
                at(1.0).as_secs_f64() * 1e3,
                stats.columns,
                stats.bytes as f64 / f64::from(1u32 << 20),
                stats.hits
            );
        }
        assert_ne!(sink, 1);
    }
    fn find_cave(world: &World, eye: glam::Vec3) -> Option<glam::Vec3> {
        let (ex, ez) = (eye.x.floor() as i32, eye.z.floor() as i32);
        for r in (0..96).step_by(3) {
            for (dx, dz) in [(r, 0), (-r, 0), (0, r), (0, -r), (r, r), (-r, -r)] {
                let (x, z) = (ex + dx, ez + dz);
                for y in 12..56 {
                    let open = (0..3).all(|h| world.block(x, y + h, z) == BlockState::AIR);
                    let roof = (8..24).all(|h| world.block(x, y + h, z) != BlockState::AIR);
                    if open && roof && world.block(x, y - 1, z) != BlockState::AIR {
                        return Some(glam::Vec3::new(
                            x as f32 + 0.5,
                            y as f32 + 1.62,
                            z as f32 + 0.5,
                        ));
                    }
                }
            }
        }
        None
    }

    fn summary(samples: &mut [Duration]) -> String {
        samples.sort_unstable();
        let at = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
        format!(
            "median {:.2} p99 {:.2} worst {:.2} ms",
            at(0.5).as_secs_f64() * 1e3,
            at(0.99).as_secs_f64() * 1e3,
            at(1.0).as_secs_f64() * 1e3
        )
    }

    struct Steady {
        frames: Vec<Duration>,
        prepare: Duration,
        draw_calls: u64,
        visible: u64,
        quads: u64,
    }

    impl Steady {
        fn print(&mut self, name: &str, renderer: &mako_render::Renderer) {
            let n = self.frames.len() as f64;
            let total: f64 = self.frames.iter().map(Duration::as_secs_f64).sum();
            self.frames.sort_unstable_by(|a, b| b.cmp(a));
            let low = self.frames[..(self.frames.len() / 100).max(1)]
                .iter()
                .map(Duration::as_secs_f64)
                .sum::<f64>()
                / (self.frames.len() / 100).max(1) as f64;
            let gpu = renderer.gpu_timings();
            println!(
                "  {name}: {:.0} FPS (1% low {:.0}), prepare {:.0} us, {:.0} draws, {:.0} sections, {:.2} M quads, GPU {:.2} ms ({})",
                n / total,
                1.0 / low,
                self.prepare.as_secs_f64() * 1e6 / n,
                self.draw_calls as f64 / n,
                self.visible as f64 / n,
                self.quads as f64 / n / 1e6,
                gpu.avg_frame_ms,
                gpu.sections
                    .iter()
                    .filter(|s| s.avg_ms >= 0.05)
                    .map(|s| format!("{} {:.2}", s.name, s.avg_ms))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }

    /// Terrain drawn and terrain shown from the kept picture give the same pixels, with culling on
    /// either side and at a lower render scale. New light shows at once.
    #[test]
    #[ignore = "draws with the graphics driver, run with --ignored"]
    fn kept_terrain_looks_like_drawn_terrain() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: mako_render::backend_candidates()[0],
            flags: mako_render::instance_flags(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let mut renderer = pollster::block_on(mako_render::Renderer::offscreen(
            &instance,
            (854, 480),
            &mako_render::checker_atlas(),
        ))
        .expect("offscreen renderer");
        renderer.always_keep_terrain();
        renderer.world_mut().set_render_distance(Some(6));
        let mut queue = MeshQueue::default();
        let (mut session, mut world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        session.set_view(6);
        let eye = glam::Vec3::new(spawn[0] as f32, spawn[1] as f32 + 8.0, spawn[2] as f32);
        let mut camera = mako_render::Camera::new(eye, 0.3, -0.25);
        let initial: Vec<_> = world
            .columns()
            .flat_map(|(pos, _)| {
                (0..16).map(move |y| mako_world::SectionPos {
                    x: pos.x,
                    y,
                    z: pos.z,
                })
            })
            .collect();
        queue.push(&initial);
        let mut relit = Vec::new();
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(60)
            && !(session.settled() && queue.is_empty())
        {
            session.grow(spawn[0], spawn[2]);
            session.deliver(|(cx, cz, column)| {
                world.insert_lit_column(ColumnPos { x: cx, z: cz }, column, &mut relit);
                queue.push(&relit);
                relit.clear();
            });
            queue.pump(&world, renderer.world_mut(), eye, Duration::from_millis(5));
            renderer.render(&camera);
        }
        renderer.world_mut().set_gamma(0.0);
        let calm = || std::thread::sleep(Duration::from_millis(260));
        for (gpu_culling, scale) in [(false, 100), (true, 100), (true, 70), (false, 70)] {
            let case = format!("culling on the GPU {gpu_culling}, scale {scale}");
            renderer.world_mut().set_gpu_culling(gpu_culling);
            renderer.set_render_scale(scale);
            for _ in 0..4 {
                camera.yaw += 0.1;
                renderer.render(&camera);
            }
            // A picture can take longer than the view has to stand still, so it moves right before.
            camera.yaw += 0.1;
            let before = renderer.kept_terrain();
            let drawn = renderer.capture(&camera).expect("a picture");
            assert_eq!(renderer.kept_terrain(), before, "{case}: drawn");
            calm();
            // The hidden sections may take a few frames to be known.
            for _ in 0..50 {
                if renderer.kept_terrain().0 > before.0 {
                    break;
                }
                renderer.render(&camera);
            }
            let kept = renderer.kept_terrain();
            assert_eq!(kept.0, before.0 + 1, "{case}: kept");
            let shown = renderer.capture(&camera).expect("a picture");
            assert_eq!(
                renderer.kept_terrain(),
                (kept.0, kept.1 + 1),
                "{case}: shown"
            );
            let differ = |a: &mako_assets::Image, b: &mako_assets::Image| {
                a.rgba.iter().zip(&b.rgba).filter(|(a, b)| a != b).count()
            };
            assert_eq!(differ(&drawn, &shown), 0, "{case}: shown");

            // The light changes while nobody moves.
            renderer.world_mut().set_gamma(0.8);
            let bright = renderer.capture(&camera).expect("a picture");
            assert!(
                differ(&shown, &bright) > drawn.rgba.len() / 10,
                "{case}: new light"
            );
            renderer.world_mut().set_gamma(0.0);
            let back = renderer.capture(&camera).expect("a picture");
            assert_eq!(differ(&drawn, &back), 0, "{case}: old light");
        }
    }

    #[test]
    #[ignore = "measurement on the GPU without a window, run with --release --ignored --nocapture"]
    fn render_distance_load_and_frames() {
        let view: u8 = std::env::var("MAKO_LOAD_VIEW")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(32);
        let backends = mako_render::backend_candidates()[0];
        mako_render::request_gpu_timing(true);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            flags: mako_render::instance_flags(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let mut renderer = pollster::block_on(mako_render::Renderer::offscreen(
            &instance,
            (2560, 1440),
            &mako_render::checker_atlas(),
        ))
        .expect("offscreen renderer");
        println!(
            "{} ({:?})",
            renderer.adapter_info().name,
            renderer.adapter_info().backend
        );
        renderer
            .world_mut()
            .set_render_distance(Some(u32::from(view)));
        let mut queue = MeshQueue::default();
        let started = Instant::now();
        let (mut session, mut world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        let mut initial = Vec::new();
        for (pos, _) in world.columns() {
            for y in 0..16 {
                initial.push(mako_world::SectionPos {
                    x: pos.x,
                    y,
                    z: pos.z,
                });
            }
        }
        queue.push(&initial);
        session.set_view(view);
        let eye = glam::Vec3::new(spawn[0] as f32, spawn[1] as f32 + 1.62, spawn[2] as f32);
        let mut camera = mako_render::Camera::new(eye, 0.0, -0.1);
        let half_fov = ((camera.fov_y * 0.5).tan() * 2560.0 / 1440.0).atan();
        let look = Look::new(spawn[0], spawn[2], camera.yaw, half_fov);
        session.set_look(look);
        let mut front = None;
        let mut frames = Vec::new();
        let mut renders = Vec::new();
        let mut pumps = Vec::new();
        let mut ready = [None, None, None];
        let mut settled = None;
        let mut intakes = Vec::new();
        let mut relit = Vec::new();
        while started.elapsed() < Duration::from_secs(180) {
            let frame = Instant::now();
            session.grow(spawn[0], spawn[2]);
            session.deliver(|(cx, cz, column)| {
                world.insert_lit_column(ColumnPos { x: cx, z: cz }, column, &mut relit);
                queue.push(&relit);
                relit.clear();
            });
            intakes.push(frame.elapsed());
            if settled.is_none() && session.settled() {
                settled = Some(started.elapsed());
            }
            let render = Instant::now();
            renderer.render(&camera);
            renders.push(render.elapsed());
            let pump = Instant::now();
            queue.pump(&world, renderer.world_mut(), eye, Duration::from_millis(2));
            pumps.push(pump.elapsed());
            for (slot, radius) in ready.iter_mut().take(2).zip([8, 12]) {
                if slot.is_none()
                    && session.square_ready(&world, &queue, (spawn[0], spawn[2]), radius)
                {
                    *slot = Some(started.elapsed());
                }
            }
            if front.is_none()
                && session.view_ready(&world, &queue, &look, |pos| renderer.world().sees(pos))
            {
                front = Some(started.elapsed());
            }
            if ready[2].is_none() && session.settled() && queue.is_empty() {
                ready[2] = Some(started.elapsed());
            }
            frames.push(frame.elapsed());
            if ready[2].is_some() {
                break;
            }
        }
        println!(
            "view {view}: r8 {:?} r12 {:?} front {:?} full {:?}, {} load frames",
            ready[0],
            ready[1],
            front,
            ready[2],
            frames.len()
        );
        println!("  load frame  {}", summary(&mut frames));
        println!("  terrain settled {settled:?}");
        println!("  load intake {}", summary(&mut intakes));
        println!("  load render {}", summary(&mut renders));
        println!("  load pump   {}", summary(&mut pumps));
        let stats = renderer.world().stats();
        println!(
            "  resident: {} sections, {:.1} M vertices, {} pages",
            stats.sections,
            stats.resident_vertices as f64 / 1e6,
            stats.pages
        );
        if let Some(dir) = std::env::var_os("MAKO_LOAD_CAPTURE") {
            use std::f32::consts::{FRAC_PI_2, PI};
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).expect("capture folder");
            let mut views = vec![
                (eye, 0.0, -0.1),
                (eye, FRAC_PI_2, -0.1),
                (eye, PI, -0.1),
                (eye, 3.0 * FRAC_PI_2, -0.1),
                (eye, 0.7, -0.9),
                (eye + glam::Vec3::Y * 60.0, 2.0, -0.6),
                (eye + glam::Vec3::Y * -30.0, 0.5, 0.0),
                (eye + glam::Vec3::Y * -12.0, 5.5, 0.2),
            ];
            if let Some(cave) = find_cave(&world, eye) {
                println!("  cave at {cave}");
                for yaw in [0.0, FRAC_PI_2, PI, 3.0 * FRAC_PI_2] {
                    views.push((cave, yaw, -0.2));
                }
            }
            let differ = |a: &[u8], b: &[u8]| {
                a.as_chunks::<4>()
                    .0
                    .iter()
                    .zip(b.as_chunks::<4>().0)
                    .filter(|(a, b)| a != b)
                    .count()
            };
            for (index, (at, yaw, pitch)) in views.into_iter().enumerate() {
                let shot_camera = mako_render::Camera::new(at, yaw, pitch);
                let mut shots = Vec::new();
                for (name, gpu, occlusion) in [
                    ("gpu", true, true),
                    ("cpu", false, true),
                    ("all", false, false),
                    ("gpufrustum", true, false),
                ] {
                    renderer.world_mut().set_gpu_culling(gpu);
                    renderer.set_occlusion_culling(occlusion);
                    for _ in 0..3 {
                        renderer.render(&shot_camera);
                    }
                    let image = renderer.capture(&shot_camera).expect("capture");
                    let shot = mako_render::Screenshot {
                        width: image.width,
                        height: image.height,
                        rgba: image.rgba,
                    };
                    crate::screenshot::write_png(&dir.join(format!("{name}-{index}.png")), &shot)
                        .expect("png");
                    shots.push(shot.rgba);
                }
                renderer.set_occlusion_culling(true);
                renderer.world_mut().set_gpu_culling(true);
                let mut unstable = 0;
                for round in 0..6 {
                    for _ in 0..=round % 2 {
                        renderer.render(&shot_camera);
                    }
                    let image = renderer.capture(&shot_camera).expect("capture");
                    unstable = unstable.max(differ(&image.rgba, &shots[0]));
                }
                println!(
                    "  view {index}: pixels differing from no occlusion culling: GPU {}, CPU {}, GPU frustum only {}; GPU frame to frame {}",
                    differ(&shots[0], &shots[2]),
                    differ(&shots[1], &shots[2]),
                    differ(&shots[3], &shots[2]),
                    unstable
                );
                let mask: Vec<u8> = shots[0]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(shots[2].as_chunks::<4>().0)
                    .flat_map(|(a, b)| {
                        if a == b {
                            [0, 0, 0, 255]
                        } else {
                            [255, 0, 0, 255]
                        }
                    })
                    .collect();
                let mask = mako_render::Screenshot {
                    width: 2560,
                    height: 1440,
                    rgba: mask,
                };
                crate::screenshot::write_png(&dir.join(format!("diff-{index}.png")), &mask)
                    .expect("png");
            }
            renderer.world_mut().reset_gpu_culling();
        }
        renderer.set_gpu_timing(true);
        for turning in [false, true] {
            for _ in 0..30 {
                renderer.render(&camera);
            }
            renderer.reset_gpu_timings();
            let mut steady = Steady {
                frames: Vec::new(),
                prepare: Duration::ZERO,
                draw_calls: 0,
                visible: 0,
                quads: 0,
            };
            for _ in 0..400 {
                if turning {
                    camera.yaw += 0.01;
                }
                let frame = Instant::now();
                renderer.render(&camera);
                steady.frames.push(frame.elapsed());
                steady.prepare += renderer.last_timings().prepare;
                let stats = renderer.world().stats();
                steady.draw_calls += u64::from(stats.draw_calls);
                steady.visible += u64::from(stats.visible_sections);
                steady.quads += stats.drawn_quads;
            }
            steady.print(if turning { "turning" } else { "still" }, &renderer);
        }
    }

    #[test]
    #[ignore = "measurement, run with --release --ignored --nocapture"]
    fn column_generation_cost() {
        let terrain = Terrain::new(0);
        let (mut generate, mut light) = (Duration::ZERO, Duration::ZERO);
        let count = 256;
        for i in 0..count {
            let (cx, cz) = (i % 16 + 40, i / 16 - 30);
            let t = Instant::now();
            let column = column_at(&terrain, None, cx, cz);
            generate += t.elapsed();
            let t = Instant::now();
            let column = light_alone(column);
            light += t.elapsed();
            assert!(column.sections.iter().any(Option::is_some));
        }
        println!(
            "per column: generate {:.2} ms, light {:.2} ms",
            generate.as_secs_f64() * 1e3 / f64::from(count),
            light.as_secs_f64() * 1e3 / f64::from(count)
        );
    }

    #[test]
    fn an_edited_column_comes_back_through_the_terrain_threads() {
        let (mut session, mut world, spawn) = open(Terrain::new(0), ChunkStore::default(), None);
        session.set_view(2);
        settle(&mut session, &mut world, spawn[0], spawn[2]);
        let (bx, bz) = (floor_double(spawn[0]), floor_double(spawn[2]));
        world.set_block(bx, 200, bz, BlockState::new(20, 0));
        let pos = ColumnPos {
            x: bx.div_euclid(16),
            z: bz.div_euclid(16),
        };
        let column = world.remove_column(pos).expect("column");
        session.keep_edited(pos.x, pos.z, crate::saves::saved_chunk(&column));
        settle(&mut session, &mut world, spawn[0] + 320.0, spawn[2]);
        assert!(world.column(pos).is_none());
        settle(&mut session, &mut world, spawn[0], spawn[2]);
        assert_eq!(world.block(bx, 200, bz), BlockState::new(20, 0));
    }
}
