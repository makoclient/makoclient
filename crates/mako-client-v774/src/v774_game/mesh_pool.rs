//! Builds the 1.21.11 section meshes on worker threads, so that loading chunks does not hold up
//! the frames.
//!
//! The render thread copies what a mesh reads (the sections of the column and of its eight
//! neighbours), a worker builds the meshes from the copy, and the render thread uploads what came
//! back, a little each frame. A result counts only while `flights` names its ticket: a section
//! that was meshed on the render thread, unloaded or cleared in the meantime drops it.

use std::collections::VecDeque;
use std::collections::hash_map::Entry;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SendError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use mako_render::mesh_queue::{UPLOAD_BYTES_PER_FRAME, mesh_worker_count};
use mako_render::v774::{MesherV774, ModelSetV774};
use mako_render::vertex::PackedVertex;
use mako_render::{SectionMesh, TerrainSettings};
use mako_sysmem::background;
use mako_world::SectionPos;
use mako_world_v774::{
    AIR, BiomeSection, BlockRegistry, Column, Dimension, LightSection, RegistryLookups, Section,
    World,
};
use rustc_hash::{FxHashMap, FxHashSet};

use super::dirty::DirtyQueue;
use super::lids::Lids;
use super::signs::Signs;

/// Columns waiting per worker: enough work for a frame, little enough that a new nearer column
/// does not wait long.
const JOBS_PER_WORKER: usize = 6;
/// Built sections that may wait for their upload before no more are asked for.
const MAX_READY: usize = 512;
/// How long a column waits for its neighbours before it is meshed without them.
const PARK_TIMEOUT: Duration = Duration::from_millis(250);

/// How much of a frame the meshes may take.
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    submit: Duration,
    upload: Duration,
    bytes: usize,
}

impl Budget {
    pub const PLAYING: Self = Self {
        submit: Duration::from_micros(1000),
        upload: Duration::from_micros(2000),
        bytes: UPLOAD_BYTES_PER_FRAME,
    };
    /// Behind the loading screen nothing else needs the frame.
    pub const LOADING: Self = Self {
        submit: Duration::from_micros(4000),
        upload: Duration::from_micros(6000),
        bytes: 8 * UPLOAD_BYTES_PER_FRAME,
    };
}

/// What the meshes are built from.
pub struct Scene<'a> {
    pub world: &'a World,
    pub registry: &'a Arc<BlockRegistry>,
    pub models: &'a Arc<ModelSetV774>,
    pub settings: TerrainSettings,
    pub biome_blend: u8,
    /// The chests and signs the mesh leaves a part out of.
    pub lids: &'a Lids,
    pub signs: &'a Signs,
}

enum Job {
    Mesh(Box<MeshJob>),
    /// A mesh that came too late: a large buffer to free.
    Free(Box<SectionMesh>),
}

struct MeshJob {
    epoch: u64,
    column: (i32, i32),
    /// Section y and ticket.
    sections: Vec<(i32, u64)>,
    dimension: Dimension,
    has_sky_light: bool,
    columns: Vec<((i32, i32), Arc<Column>)>,
    lidless: Vec<[i32; 3]>,
    biomes: Arc<RegistryLookups>,
    registry: Arc<BlockRegistry>,
    models: Arc<ModelSetV774>,
    settings: TerrainSettings,
    biome_blend: u8,
}

struct Outcome {
    pos: SectionPos,
    ticket: u64,
    mesh: SectionMesh,
}

#[derive(Default)]
struct Shared {
    done: Mutex<Vec<Outcome>>,
    /// Jobs of an older epoch are not worth starting.
    epoch: AtomicU64,
    /// Mesh jobs sent and not finished.
    queued: AtomicUsize,
}

/// A section a worker is building, until its mesh is uploaded.
struct Flight {
    ticket: u64,
    /// It changed since the copy was made and has to be built once more.
    again: bool,
}

struct Parked {
    since: Instant,
    ys: Vec<i32>,
}

/// A copied column and the sections of it that are real.
type Copied = (Range<usize>, Arc<Column>);

pub struct MeshPool {
    jobs: Sender<Job>,
    shared: Arc<Shared>,
    tickets: u64,
    flights: FxHashMap<SectionPos, Flight>,
    /// Columns that wait for their neighbours.
    parked: FxHashMap<(i32, i32), Parked>,
    /// Columns that waited long enough.
    overdue: FxHashSet<(i32, i32)>,
    /// Columns that were meshed without all their neighbours: their corners have the wrong light
    /// and biome colours until they are built again.
    incomplete: FxHashSet<(i32, i32)>,
    /// A column was loaded since the parked ones were last looked at.
    arrivals: bool,
    ready: VecDeque<Outcome>,
    arrived: Vec<Outcome>,
    /// The columns copied for this frame's jobs.
    copies: FxHashMap<(i32, i32), Copied>,
    biomes: Arc<RegistryLookups>,
    has_sky_light: bool,
}

impl MeshPool {
    /// `None` when no thread could be started.
    pub fn start() -> Option<Self> {
        let (jobs, queue) = mpsc::channel();
        let queue = Arc::new(Mutex::new(queue));
        let shared = Arc::<Shared>::default();
        let mut started = 0;
        for i in 0..mesh_worker_count() {
            let (queue, shared) = (Arc::clone(&queue), Arc::clone(&shared));
            let spawned = std::thread::Builder::new()
                .name(format!("mako-mesh-{i}"))
                .spawn(move || work(&queue, &shared));
            match spawned {
                Ok(_) => started += 1,
                Err(error) => log::warn!("could not start a mesh worker: {error}"),
            }
        }
        (started > 0).then(|| Self {
            jobs,
            shared,
            tickets: 0,
            flights: FxHashMap::default(),
            parked: FxHashMap::default(),
            overdue: FxHashSet::default(),
            incomplete: FxHashSet::default(),
            arrivals: false,
            ready: VecDeque::new(),
            arrived: Vec::new(),
            copies: FxHashMap::default(),
            biomes: Arc::default(),
            has_sky_light: true,
        })
    }

    /// The biomes of the server's registries, for their colours.
    pub fn set_biomes(&mut self, registries: &RegistryLookups) {
        self.biomes = Arc::new(registries.only_biomes());
    }

    pub fn set_has_sky_light(&mut self, has_sky_light: bool) {
        self.has_sky_light = has_sky_light;
    }

    /// Call when a column was loaded: a parked neighbour may be complete now.
    pub fn column_loaded(&mut self) {
        self.arrivals = true;
    }

    /// The sections a worker or a missing neighbour still holds back.
    pub fn pending(&self) -> usize {
        let parked: usize = self.parked.values().map(|parked| parked.ys.len()).sum();
        self.flights.len() + parked
    }

    pub fn is_idle(&self) -> bool {
        self.flights.is_empty() && self.parked.is_empty()
    }

    /// Whether a mesh of the column is still to come.
    pub fn has_column(&self, x: i32, z: i32) -> bool {
        self.parked.contains_key(&(x, z)) || self.flights.keys().any(|p| p.x == x && p.z == z)
    }

    /// Whether the mesh of this section is still to come.
    pub fn has_section(&self, pos: SectionPos) -> bool {
        self.flights.contains_key(&pos)
            || self
                .parked
                .get(&(pos.x, pos.z))
                .is_some_and(|parked| parked.ys.contains(&pos.y))
    }

    /// The caller meshes this section itself: what a worker makes of it is older.
    pub fn supersede(&mut self, pos: SectionPos) {
        self.flights.remove(&pos);
    }

    /// The column was unloaded; `ys` are the sections of the dimension.
    pub fn remove_column(&mut self, x: i32, z: i32, ys: Range<i32>) {
        self.parked.remove(&(x, z));
        self.overdue.remove(&(x, z));
        self.incomplete.remove(&(x, z));
        if self.flights.is_empty() {
            return;
        }
        for y in ys {
            self.flights.remove(&SectionPos { x, y, z });
        }
    }

    pub fn clear(&mut self) {
        self.shared.epoch.fetch_add(1, Ordering::Relaxed);
        self.flights.clear();
        self.parked.clear();
        self.overdue.clear();
        self.incomplete.clear();
        while let Some(outcome) = self.ready.pop_front() {
            self.free(outcome.mesh);
        }
    }

    /// One frame's work: hands `apply` the meshes that came back and sends the workers the
    /// nearest columns of `dirty`.
    pub fn pump(
        &mut self,
        dirty: &mut DirtyQueue,
        scene: &Scene<'_>,
        budget: Budget,
        apply: &mut dyn FnMut(SectionPos, SectionMesh),
    ) {
        if !self.arrivals && dirty.is_empty() && self.is_idle() {
            return;
        }
        let now = Instant::now();
        self.unpark(dirty, scene.world, now);
        self.collect();
        self.upload(dirty, budget, now, apply);
        self.submit(dirty, scene, budget.submit, apply);
    }

    fn unpark(&mut self, dirty: &mut DirtyQueue, world: &World, now: Instant) {
        let arrivals = std::mem::take(&mut self.arrivals);
        let overdue = &mut self.overdue;
        self.parked.retain(|&(x, z), parked| {
            let late = now.duration_since(parked.since) >= PARK_TIMEOUT;
            if !late && !(arrivals && neighbours_loaded(world, x, z)) {
                return true;
            }
            if late {
                overdue.insert((x, z));
            }
            for &y in &parked.ys {
                dirty.insert(SectionPos { x, y, z });
            }
            false
        });
        if arrivals {
            let bottom = world.dimension.min_section_y();
            let ys = bottom..bottom + world.dimension.sections() as i32;
            self.incomplete.retain(|&(x, z)| {
                let complete = neighbours_loaded(world, x, z);
                if complete {
                    dirty.insert_column(x, z, ys.clone());
                }
                !complete
            });
        }
    }

    fn park(&mut self, (x, z): (i32, i32), ys: Vec<i32>) {
        match self.parked.entry((x, z)) {
            Entry::Vacant(entry) => {
                entry.insert(Parked {
                    since: Instant::now(),
                    ys,
                });
            }
            Entry::Occupied(mut entry) => {
                let waiting = &mut entry.get_mut().ys;
                for y in ys {
                    if !waiting.contains(&y) {
                        waiting.push(y);
                    }
                }
            }
        }
    }

    fn collect(&mut self) {
        std::mem::swap(
            &mut *self
                .shared
                .done
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            &mut self.arrived,
        );
        self.ready.extend(self.arrived.drain(..));
    }

    fn upload(
        &mut self,
        dirty: &mut DirtyQueue,
        budget: Budget,
        begun: Instant,
        apply: &mut dyn FnMut(SectionPos, SectionMesh),
    ) {
        let mut bytes = 0;
        while let Some(Outcome { pos, ticket, mesh }) = self.ready.pop_front() {
            if let Entry::Occupied(flight) = self.flights.entry(pos)
                && flight.get().ticket == ticket
            {
                if flight.remove().again {
                    dirty.insert(pos);
                }
                bytes += mesh.vertices.len() * size_of::<PackedVertex>();
                apply(pos, mesh);
            } else {
                self.free(mesh);
            }
            if bytes >= budget.bytes || begun.elapsed() >= budget.upload {
                break;
            }
        }
    }

    fn free(&self, mesh: SectionMesh) {
        if mesh.vertices.capacity() > 0 {
            // Without a worker to take it, the mesh is dropped right here.
            let _ = self.jobs.send(Job::Free(Box::new(mesh)));
        }
    }

    fn submit(
        &mut self,
        dirty: &mut DirtyQueue,
        scene: &Scene<'_>,
        budget: Duration,
        apply: &mut dyn FnMut(SectionPos, SectionMesh),
    ) {
        let begun = Instant::now();
        let cap = mesh_worker_count() * JOBS_PER_WORKER;
        while self.shared.queued.load(Ordering::Relaxed) < cap
            && self.ready.len() < MAX_READY
            && begun.elapsed() < budget
        {
            let Some(((x, z), ys)) = dirty.pop_column() else {
                break;
            };
            let late = self.overdue.remove(&(x, z));
            if !neighbours_loaded(scene.world, x, z) {
                if !late {
                    self.park((x, z), ys);
                    continue;
                }
                self.incomplete.insert((x, z));
            }
            let sections = self.board(scene, (x, z), ys, apply);
            let Some(job) = self.job(scene, (x, z), sections) else {
                continue;
            };
            self.shared.queued.fetch_add(1, Ordering::Relaxed);
            if let Err(SendError(Job::Mesh(job))) = self.jobs.send(Job::Mesh(Box::new(job))) {
                self.shared.queued.fetch_sub(1, Ordering::Relaxed);
                for (y, _) in job.sections {
                    let pos = SectionPos { x, y, z };
                    self.flights.remove(&pos);
                    dirty.insert(pos);
                }
                break;
            }
        }
        self.copies.clear();
    }

    /// Gives the sections that need a worker their tickets. The ones with nothing in them are
    /// done at once: an empty mesh drops what stood there and records the section as open.
    fn board(
        &mut self,
        scene: &Scene<'_>,
        (x, z): (i32, i32),
        ys: Vec<i32>,
        apply: &mut dyn FnMut(SectionPos, SectionMesh),
    ) -> Vec<(i32, u64)> {
        let column = scene.world.column(x, z);
        let bottom = scene.world.dimension.min_section_y();
        let mut sections = Vec::with_capacity(ys.len());
        for y in ys {
            let pos = SectionPos { x, y, z };
            let section = column
                .zip(usize::try_from(y - bottom).ok())
                .and_then(|(column, index)| column.sections.get(index));
            let empty = match section {
                Some(Section::Uniform(state)) => scene.registry.is_air(*state),
                Some(_) => false,
                None => true,
            };
            if empty {
                self.flights.remove(&pos);
                apply(pos, SectionMesh::default());
                continue;
            }
            match self.flights.entry(pos) {
                Entry::Occupied(mut flight) => flight.get_mut().again = true,
                Entry::Vacant(entry) => {
                    self.tickets += 1;
                    entry.insert(Flight {
                        ticket: self.tickets,
                        again: false,
                    });
                    sections.push((y, self.tickets));
                }
            }
        }
        sections
    }

    fn job(
        &mut self,
        scene: &Scene<'_>,
        (x, z): (i32, i32),
        sections: Vec<(i32, u64)>,
    ) -> Option<MeshJob> {
        let world = scene.world;
        let bottom = world.dimension.min_section_y();
        let lowest = sections.iter().map(|(y, _)| *y).min()?;
        let highest = sections.iter().map(|(y, _)| *y).max()?;
        // The mesher reads one section past each side.
        let from = usize::try_from(lowest - bottom - 1).unwrap_or(0);
        let to = usize::try_from(highest - bottom + 2).unwrap_or(0);
        let mut columns = Vec::with_capacity(9);
        for dz in -1..=1 {
            for dx in -1..=1 {
                let at = (x + dx, z + dz);
                if let Some(column) = copied(&mut self.copies, world, at, from..to) {
                    columns.push((at, column));
                }
            }
        }
        let lidless = scene
            .lids
            .positions()
            .chain(scene.signs.hidden(x, z))
            .filter(|at| (at[0] >> 4, at[2] >> 4) == (x, z) && world.is_lidless(*at))
            .collect();
        Some(MeshJob {
            epoch: self.shared.epoch.load(Ordering::Relaxed),
            column: (x, z),
            sections,
            dimension: world.dimension,
            has_sky_light: self.has_sky_light,
            columns,
            lidless,
            biomes: Arc::clone(&self.biomes),
            registry: Arc::clone(scene.registry),
            models: Arc::clone(scene.models),
            settings: scene.settings,
            biome_blend: scene.biome_blend,
        })
    }
}

impl Drop for MeshPool {
    fn drop(&mut self) {
        // The workers skip what is still queued and end once the sender is gone.
        self.shared.epoch.fetch_add(1, Ordering::Relaxed);
    }
}

fn neighbours_loaded(world: &World, x: i32, z: i32) -> bool {
    (-1..=1).all(|dz| (-1..=1).all(|dx| world.column(x + dx, z + dz).is_some()))
}

/// The column's copy made earlier this frame when it reaches far enough, else a new one.
fn copied(
    copies: &mut FxHashMap<(i32, i32), Copied>,
    world: &World,
    at: (i32, i32),
    range: Range<usize>,
) -> Option<Arc<Column>> {
    if let Some((held, column)) = copies.get(&at)
        && held.start <= range.start
        && held.end >= range.end
    {
        return Some(Arc::clone(column));
    }
    let column = Arc::new(part_of(world.column(at.0, at.1)?, range.clone()));
    copies.insert(at, (range, Arc::clone(&column)));
    Some(column)
}

/// The column with only the block sections of `range` and the light round them; the rest is
/// empty.
fn part_of(column: &Column, range: Range<usize>) -> Column {
    // Light section `i` belongs to block section `i - 1`, and a mesh reads one past each side.
    let light = range.start..range.end + 1;
    let mut sky_light = only(&column.sky_light, &light, LightSection::Absent);
    let absent = |section: &LightSection| matches!(section, LightSection::Absent);
    // A section without sky light reads the first one above it that has some.
    if column.sky_light.get(range.end).is_some_and(absent)
        && let Some((i, above)) = column
            .sky_light
            .iter()
            .enumerate()
            .skip(light.end)
            .find(|(_, section)| !absent(section))
    {
        sky_light[i] = above.clone();
    }
    Column {
        sections: only(&column.sections, &range, Section::Uniform(AIR)),
        biomes: only(&column.biomes, &range, BiomeSection::Uniform(0)),
        sky_light,
        block_light: only(&column.block_light, &light, LightSection::Uniform(0)),
        block_entities: FxHashMap::default(),
    }
}

/// The items in `range`, with `empty` in place of the others.
fn only<T: Clone>(items: &[T], range: &Range<usize>, empty: T) -> Vec<T> {
    items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            if range.contains(&i) {
                item.clone()
            } else {
                empty.clone()
            }
        })
        .collect()
}

fn work(queue: &Mutex<Receiver<Job>>, shared: &Shared) {
    background::lower_current_thread();
    let mut bench = Bench::new();
    loop {
        let job = {
            let queue = queue.lock().unwrap_or_else(PoisonError::into_inner);
            queue.recv()
        };
        match job {
            Ok(Job::Mesh(job)) => {
                bench.build(*job, &shared.epoch, |outcome| {
                    shared
                        .done
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(outcome);
                });
                shared.queued.fetch_sub(1, Ordering::Relaxed);
            }
            Ok(Job::Free(mesh)) => drop(mesh),
            Err(_) => break,
        }
    }
}

/// What a worker keeps between jobs: its mesher, and a world of the copied columns to mesh from.
struct Bench {
    mesher: MesherV774,
    world: World,
    biomes: Option<Arc<RegistryLookups>>,
}

impl Bench {
    fn new() -> Self {
        Self {
            mesher: MesherV774::new(),
            world: World::new(Dimension::OVERWORLD),
            biomes: None,
        }
    }

    fn build(&mut self, job: MeshJob, epoch: &AtomicU64, mut done: impl FnMut(Outcome)) {
        let stale = || epoch.load(Ordering::Relaxed) != job.epoch;
        if stale() {
            return;
        }
        let known = self
            .biomes
            .as_ref()
            .is_some_and(|biomes| Arc::ptr_eq(biomes, &job.biomes));
        if !known {
            self.world.registries = RegistryLookups::clone(&job.biomes);
            self.biomes = Some(Arc::clone(&job.biomes));
        }
        self.world.reset(job.dimension);
        self.world.set_has_sky_light(job.has_sky_light);
        for ((x, z), column) in job.columns {
            self.world.insert_column(x, z, Arc::unwrap_or_clone(column));
        }
        for at in job.lidless {
            self.world.set_lidless(at, true);
        }
        self.mesher.set_settings(job.settings);
        self.mesher.set_biome_blend(job.biome_blend);
        let (x, z) = job.column;
        for (y, ticket) in job.sections {
            if stale() {
                break;
            }
            let pos = SectionPos { x, y, z };
            let slot = background::slot();
            let mut mesh = self
                .mesher
                .mesh_section(&self.world, &job.registry, &job.models, pos);
            mesh.digest = mesh.contents();
            drop(slot);
            done(Outcome { pos, ticket, mesh });
        }
        self.world.reset(job.dimension);
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::chunk::{LIGHT_ARRAY_BYTES, SECTION_BLOCKS};

    use super::*;

    const REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]}
    }"#;
    const STONE: &str = r##"{
        "textures": {"all": "minecraft:block/stone"},
        "elements": [{
            "from": [0, 0, 0], "to": [16, 16, 16],
            "faces": {
                "down": {"texture": "#all", "cullface": "down"},
                "up": {"texture": "#all", "cullface": "up"},
                "north": {"texture": "#all", "cullface": "north"},
                "south": {"texture": "#all", "cullface": "south"},
                "west": {"texture": "#all", "cullface": "west"},
                "east": {"texture": "#all", "cullface": "east"}
            }
        }]
    }"##;

    fn file(path: &str) -> Option<Vec<u8>> {
        let text = match path {
            "assets/minecraft/blockstates/stone.json" => {
                r#"{"variants": {"": {"model": "minecraft:block/stone"}}}"#
            }
            "assets/minecraft/models/block/stone.json" => STONE,
            _ => return None,
        };
        Some(text.as_bytes().to_vec())
    }

    fn light(seed: usize) -> LightSection {
        let bytes: Vec<u8> = (0..LIGHT_ARRAY_BYTES)
            .map(|i| (i * 31 + seed * 17) as u8)
            .collect();
        LightSection::from_bytes(&bytes).unwrap()
    }

    /// Seven sections of loose stone; the sky light of most is left to the section above.
    fn column(seed: usize) -> Column {
        let dimension = Dimension::OVERWORLD;
        let section = |s: usize| {
            if s > 6 {
                return Section::Uniform(AIR);
            }
            let states: [u32; SECTION_BLOCKS] =
                std::array::from_fn(|i| u32::from((i * 7 + i / 48 + seed * 13 + s) % 5 < 2));
            Section::from_states(&states)
        };
        Column {
            sections: (0..dimension.sections()).map(section).collect(),
            biomes: vec![BiomeSection::Uniform(0); dimension.sections()],
            sky_light: (0..dimension.light_sections())
                .map(|s| match s {
                    2 | 11 => light(seed + s),
                    _ => LightSection::Absent,
                })
                .collect(),
            block_light: (0..dimension.light_sections())
                .map(|s| match s {
                    3..=5 => light(seed * 3 + s),
                    _ => LightSection::Uniform(0),
                })
                .collect(),
            block_entities: FxHashMap::default(),
        }
    }

    struct Stage {
        world: World,
        registry: Arc<BlockRegistry>,
        models: Arc<ModelSetV774>,
        lids: Lids,
        signs: Signs,
    }

    impl Stage {
        fn new(reach: i32) -> Self {
            let registry = BlockRegistry::from_blocks_report(REPORT).unwrap();
            let models = ModelSetV774::build(&registry, &mut file);
            let mut world = World::new(Dimension::OVERWORLD);
            for z in -reach..=reach {
                for x in -reach..=reach {
                    world.insert_column(x, z, column(((x + 5) * 11 + z + 5) as usize));
                }
            }
            Self {
                world,
                registry: Arc::new(registry),
                models: Arc::new(models),
                lids: Lids::default(),
                signs: Signs::default(),
            }
        }

        fn scene(&self) -> Scene<'_> {
            Scene {
                world: &self.world,
                registry: &self.registry,
                models: &self.models,
                settings: TerrainSettings::default(),
                biome_blend: 2,
                lids: &self.lids,
                signs: &self.signs,
            }
        }

        fn ys(&self) -> Range<i32> {
            let bottom = self.world.dimension.min_section_y();
            bottom..bottom + self.world.dimension.sections() as i32
        }

        /// Pumps until nothing is left to do; the meshes in the order they arrived.
        fn finish(
            &self,
            pool: &mut MeshPool,
            dirty: &mut DirtyQueue,
        ) -> Vec<(SectionPos, SectionMesh)> {
            let begun = Instant::now();
            let mut built = Vec::new();
            loop {
                pool.pump(dirty, &self.scene(), Budget::LOADING, &mut |pos, mesh| {
                    built.push((pos, mesh));
                });
                if dirty.is_empty() && pool.is_idle() {
                    return built;
                }
                assert!(begun.elapsed() < Duration::from_secs(60));
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn at(y: i32) -> SectionPos {
        SectionPos { x: 0, y, z: 0 }
    }

    #[test]
    fn the_workers_build_what_the_render_thread_would() {
        let stage = Stage::new(1);
        let mut pool = MeshPool::start().unwrap();
        let mut dirty = DirtyQueue::default();
        let mut mesher = MesherV774::new();
        let mut check = |built: Vec<(SectionPos, SectionMesh)>, count: usize| {
            assert_eq!(built.len(), count);
            for (pos, mesh) in built {
                let mut own =
                    mesher.mesh_section(&stage.world, &stage.registry, &stage.models, pos);
                // An empty section never reaches a worker.
                assert!(mesh.digest != 0 || mesh == SectionMesh::default());
                if mesh.digest != 0 {
                    own.digest = own.contents();
                }
                assert!(mesh == own, "{pos:?}");
            }
        };
        // One section alone is built from a thin slice of the columns.
        for y in stage.ys() {
            dirty.insert(at(y));
            check(stage.finish(&mut pool, &mut dirty), 1);
        }
        dirty.insert_column(0, 0, stage.ys());
        check(stage.finish(&mut pool, &mut dirty), stage.ys().len());
    }

    #[test]
    fn a_section_that_changes_while_it_is_built_is_built_again() {
        let stage = Stage::new(1);
        let mut pool = MeshPool::start().unwrap();
        let mut dirty = DirtyQueue::default();
        dirty.insert(at(-4));
        pool.pump(&mut dirty, &stage.scene(), Budget::LOADING, &mut |_, _| {});
        assert!(pool.has_section(at(-4)) && pool.has_column(0, 0));
        dirty.insert(at(-4));
        assert_eq!(stage.finish(&mut pool, &mut dirty).len(), 2);
        assert!(!pool.has_section(at(-4)) && !pool.has_column(0, 0));
    }

    #[test]
    fn a_result_for_a_section_that_is_gone_is_dropped() {
        let stage = Stage::new(1);
        let mut pool = MeshPool::start().unwrap();
        let mut dirty = DirtyQueue::default();
        let drops: [fn(&mut MeshPool, Range<i32>); 3] = [
            |pool, ys| pool.remove_column(0, 0, ys),
            |pool, _| pool.supersede(at(-4)),
            |pool, _| pool.clear(),
        ];
        for drop_it in drops {
            dirty.insert(at(-4));
            pool.pump(&mut dirty, &stage.scene(), Budget::LOADING, &mut |_, _| {});
            drop_it(&mut pool, stage.ys());
            assert!(pool.is_idle());
            // The next job makes the late result arrive with it.
            dirty.insert(at(-3));
            let built = stage.finish(&mut pool, &mut dirty);
            assert_eq!(built.len(), 1);
            assert_eq!(built[0].0, at(-3));
        }
    }

    #[test]
    fn a_column_without_its_neighbours_waits_for_them_but_not_forever() {
        let mut stage = Stage::new(0);
        let mut pool = MeshPool::start().unwrap();
        let mut dirty = DirtyQueue::default();
        dirty.insert(at(-4));
        let mut early = Vec::new();
        pool.pump(
            &mut dirty,
            &stage.scene(),
            Budget::LOADING,
            &mut |pos, _| early.push(pos),
        );
        assert!(dirty.is_empty() && pool.has_section(at(-4)));
        for parked in pool.parked.values_mut() {
            parked.since = parked.since.checked_sub(PARK_TIMEOUT).unwrap();
        }
        assert_eq!(stage.finish(&mut pool, &mut dirty).len(), 1);
        // With the last neighbour it goes on at once.
        dirty.insert(at(-3));
        pool.pump(
            &mut dirty,
            &stage.scene(),
            Budget::LOADING,
            &mut |pos, _| early.push(pos),
        );
        assert!(early.is_empty());
        stage.world = Stage::new(1).world;
        pool.column_loaded();
        pool.pump(&mut dirty, &stage.scene(), Budget::LOADING, &mut |_, _| {});
        assert!(pool.parked.is_empty() && pool.has_section(at(-3)));
    }

    #[test]
    fn a_column_that_did_not_wait_is_built_again_with_its_last_neighbour() {
        let mut stage = Stage::new(1);
        let whole = Stage::new(1).world;
        let corners = [(-1, -1), (1, -1), (-1, 1), (1, 1)];
        for (x, z) in corners {
            stage.world.unload(x, z);
        }
        let mut pool = MeshPool::start().unwrap();
        let mut dirty = DirtyQueue::default();
        dirty.insert_column(0, 0, stage.ys());
        pool.pump(&mut dirty, &stage.scene(), Budget::LOADING, &mut |_, _| {});
        for parked in pool.parked.values_mut() {
            parked.since = parked.since.checked_sub(PARK_TIMEOUT).unwrap();
        }
        let early = stage.finish(&mut pool, &mut dirty);
        assert_eq!(early.len(), stage.ys().len());
        let mut mesher = MesherV774::new();
        let mut right = |pos| {
            let mut mesh = mesher.mesh_section(&whole, &stage.registry, &stage.models, pos);
            mesh.digest = mesh.contents();
            mesh
        };
        let of = |built: &[(SectionPos, SectionMesh)], y| {
            let found = built.iter().find(|(pos, _)| *pos == at(y));
            found.map(|(_, mesh)| mesh.clone()).unwrap()
        };
        assert!(of(&early, -4) != right(at(-4)));
        for (i, (x, z)) in corners.into_iter().enumerate() {
            let column = whole.column(x, z).unwrap().clone();
            stage.world.insert_column(x, z, column);
            pool.column_loaded();
            let built = stage.finish(&mut pool, &mut dirty);
            if i < 3 {
                assert!(built.is_empty());
            } else {
                assert_eq!(built.len(), stage.ys().len());
                assert!(of(&built, -4) == right(at(-4)));
            }
        }
        // Once is enough.
        pool.column_loaded();
        assert!(stage.finish(&mut pool, &mut dirty).is_empty());
    }
}
