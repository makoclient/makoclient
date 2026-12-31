use std::sync::{Arc, Condvar, Mutex, PoisonError};

use mako_integrated_server::{ChunkStore, CrownColumn, SavedChunk, Terrain};
use mako_render::{Canopy, SurfaceSample, SurfaceSource, VoxelChunk};
use mako_world::light::light_tables;
use mako_world::{BlockState, Section};
use rustc_hash::{FxHashMap, FxHashSet};

const WATER_IDS: [u16; 2] = [8, 9];
const SNOW_LAYER: u16 = 78;
const ICE: u16 = 79;
const SEA: i32 = 63;
const NO_TOP: i16 = i16::MIN;
const EXACT_TREES_UP_TO: i32 = 1;
const CACHE_CHUNKS: usize = 8192;
const VOXEL_CACHE_CHUNKS: usize = 6144;
const PLAINS: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SavedColumn {
    height: i16,
    state: u16,
    water: i16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CrownTop {
    top: i16,
    state: u16,
    bottom: i16,
    log: u16,
}

const NO_CROWN: CrownTop = CrownTop {
    top: NO_TOP,
    state: 0,
    bottom: NO_TOP,
    log: 0,
};

type CanopyMap = [CrownTop; 256];
type CrownCache = FxHashMap<(i32, i32), Arc<Vec<CrownColumn>>>;
type SavedParts = ((i32, i32), Box<[SavedColumn; 256]>, Arc<VoxelChunk>);

#[derive(Default)]
struct VoxelCache {
    ready: FxHashMap<(i32, i32), Arc<VoxelChunk>>,
    building: FxHashSet<(i32, i32)>,
}

pub struct WorldSurface {
    terrain: Terrain,
    saved: FxHashMap<(i32, i32), Box<[SavedColumn; 256]>>,
    saved_voxels: FxHashMap<(i32, i32), Arc<VoxelChunk>>,
    crowns: Mutex<CrownCache>,
    canopies: Mutex<FxHashMap<(i32, i32), Arc<CanopyMap>>>,
    voxels: Mutex<VoxelCache>,
    voxel_ready: Condvar,
}

impl WorldSurface {
    pub fn new(terrain: Terrain, saved: &ChunkStore) -> Self {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        Self::read(terrain, saved, threads, || {})
    }

    /// Like `new`, for a world that is being played: the frames keep the processor they need.
    pub fn beside_the_game(terrain: Terrain, saved: &ChunkStore) -> Self {
        let lower = mako_sysmem::background::lower_current_thread;
        Self::read(terrain, saved, mako_sysmem::background::budget(), lower)
    }

    fn read(terrain: Terrain, saved: &ChunkStore, threads: usize, begin: fn()) -> Self {
        let positions: Vec<(i32, i32)> = saved.positions().collect();
        let per_thread = positions.len().div_ceil(threads).max(1);
        let parts: Vec<SavedParts> = std::thread::scope(|scope| {
            let parts: Vec<_> = positions
                .chunks(per_thread)
                .map(|part| {
                    scope.spawn(move || {
                        begin();
                        part.iter()
                            .filter_map(|&(cx, cz)| {
                                saved.get(cx, cz).map(|chunk| {
                                    (
                                        (cx, cz),
                                        saved_surfaces(chunk),
                                        Arc::new(saved_voxels(&terrain, cx, cz, chunk)),
                                    )
                                })
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            parts
                .into_iter()
                .flat_map(|part| part.join().unwrap_or_default())
                .collect()
        });
        let mut columns = FxHashMap::default();
        let mut voxels = FxHashMap::default();
        for (key, surface, chunk) in parts {
            columns.insert(key, surface);
            voxels.insert(key, chunk);
        }
        Self {
            terrain,
            saved: columns,
            saved_voxels: voxels,
            crowns: Mutex::new(FxHashMap::default()),
            canopies: Mutex::new(FxHashMap::default()),
            voxels: Mutex::new(VoxelCache::default()),
            voxel_ready: Condvar::new(),
        }
    }

    fn generated_voxels(&self, cx: i32, cz: i32) -> VoxelChunk {
        let column = self.terrain.chunk(cx, cz);
        VoxelChunk::build(biomes(&self.terrain, cx, cz), |lx, y, lz| {
            column.get(cx * 16 + lx as i32, y, cz * 16 + lz as i32)
        })
    }

    fn chunk_crowns(&self, cx: i32, cz: i32) -> Arc<Vec<CrownColumn>> {
        if let Some(found) = lock(&self.crowns).get(&(cx, cz)) {
            return found.clone();
        }
        let crowns = Arc::new(self.terrain.crowns(cx, cz));
        let mut cache = lock(&self.crowns);
        if cache.len() >= CACHE_CHUNKS {
            cache.clear();
        }
        cache.insert((cx, cz), crowns.clone());
        crowns
    }

    fn canopy_map(&self, cx: i32, cz: i32) -> Arc<CanopyMap> {
        if let Some(found) = lock(&self.canopies).get(&(cx, cz)) {
            return found.clone();
        }
        let mut map = [NO_CROWN; 256];
        let clamp = |y: i32| i16::try_from(y).unwrap_or(i16::MAX);
        for dz in -1..=1 {
            for dx in -1..=1 {
                for crown in self.chunk_crowns(cx + dx, cz + dz).iter() {
                    if crown.x.div_euclid(16) != cx || crown.z.div_euclid(16) != cz {
                        continue;
                    }
                    let slot =
                        &mut map[(crown.z.rem_euclid(16) * 16 + crown.x.rem_euclid(16)) as usize];
                    let top = clamp(crown.top);
                    let bottom = clamp(crown.leaves_from.unwrap_or(crown.top));
                    let log = crown.log.unwrap_or(0);
                    if slot.top == NO_TOP {
                        *slot = CrownTop {
                            top,
                            state: crown.state,
                            bottom,
                            log,
                        };
                        continue;
                    }
                    if top > slot.top {
                        slot.top = top;
                        slot.state = crown.state;
                    }
                    slot.bottom = slot.bottom.min(bottom);
                    if slot.log == 0 {
                        slot.log = log;
                    }
                }
            }
        }
        let map = Arc::new(map);
        let mut cache = lock(&self.canopies);
        if cache.len() >= CACHE_CHUNKS {
            cache.clear();
        }
        cache.insert((cx, cz), map.clone());
        map
    }

    fn exact_canopy(&self, x: i32, z: i32) -> Option<Canopy> {
        let map = self.canopy_map(x.div_euclid(16), z.div_euclid(16));
        let crown = map[(z.rem_euclid(16) * 16 + x.rem_euclid(16)) as usize];
        (crown.top != NO_TOP).then(|| {
            let mut canopy = canopy(i32::from(crown.top), crown.state);
            canopy.bottom = i32::from(crown.bottom);
            canopy.trunk = (crown.log != 0).then(|| {
                let log = BlockState(crown.log);
                (log.id(), log.meta())
            });
            canopy
        })
    }

    fn likely_canopy(&self, x: i32, z: i32, biome: u8, ground: i32) -> Option<Canopy> {
        let forest = self.terrain.forest(biome)?;
        (spread(x, z) < forest.cover).then(|| {
            let mut canopy = canopy(ground + forest.height, forest.state);
            canopy.bottom = ground + forest.height / 2 + 1;
            canopy
        })
    }
}

fn canopy(top: i32, state: u16) -> Canopy {
    let state = BlockState(state);
    Canopy {
        top,
        bottom: top,
        block: state.id(),
        data: state.meta(),
        trunk: None,
        snowy: false,
    }
}

fn spread(x: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (z as u32).wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn biomes(terrain: &Terrain, cx: i32, cz: i32) -> [u8; 256] {
    terrain
        .biomes(cx, cz)
        .map_or([PLAINS; 256], |biomes| *biomes)
}

fn saved_voxels(terrain: &Terrain, cx: i32, cz: i32, chunk: &SavedChunk) -> VoxelChunk {
    let mut sections: [Option<&Section>; 16] = [None; 16];
    for (y, section) in &chunk.sections {
        if let Some(slot) = sections.get_mut(usize::from(*y)) {
            *slot = Some(section);
        }
    }
    let highest = chunk
        .sections
        .iter()
        .map(|(y, _)| i32::from(*y) * 16 + 15)
        .max()
        .unwrap_or(-1);
    VoxelChunk::build_to(biomes(terrain, cx, cz), highest, |lx, y, lz| {
        let section = usize::try_from(y >> 4)
            .ok()
            .and_then(|s| sections.get(s).copied());
        section
            .flatten()
            .map_or(0, |section| section.get(lx, (y & 15) as usize, lz).0)
    })
}

fn keep_nearest(ready: &mut FxHashMap<(i32, i32), Arc<VoxelChunk>>, around: (i32, i32)) {
    let mut distances: Vec<i32> = ready
        .keys()
        .map(|(cx, cz)| (cx - around.0).abs().max((cz - around.1).abs()))
        .collect();
    let keep = VOXEL_CACHE_CHUNKS / 2;
    if distances.len() <= keep {
        return;
    }
    let (_, limit, _) = distances.select_nth_unstable(keep);
    let limit = *limit;
    ready.retain(|(cx, cz), _| (cx - around.0).abs().max((cz - around.1).abs()) < limit);
}

impl SurfaceSource for WorldSurface {
    fn sample(&self, x: i32, z: i32) -> SurfaceSample {
        self.sample_area(x, z, 1)
    }

    fn has_voxels(&self) -> bool {
        true
    }

    fn voxels(&self, cx: i32, cz: i32) -> Option<Arc<VoxelChunk>> {
        let key = (cx, cz);
        if let Some(saved) = self.saved_voxels.get(&key) {
            return Some(saved.clone());
        }
        let mut cache = lock(&self.voxels);
        loop {
            if let Some(found) = cache.ready.get(&key) {
                return Some(found.clone());
            }
            if cache.building.insert(key) {
                break;
            }
            cache = self
                .voxel_ready
                .wait(cache)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(cache);
        let chunk = Arc::new(self.generated_voxels(cx, cz));
        let mut cache = lock(&self.voxels);
        cache.building.remove(&key);
        if cache.ready.len() >= VOXEL_CACHE_CHUNKS {
            keep_nearest(&mut cache.ready, key);
        }
        cache.ready.insert(key, chunk.clone());
        drop(cache);
        self.voxel_ready.notify_all();
        Some(chunk)
    }

    fn sample_area(&self, x: i32, z: i32, footprint: i32) -> SurfaceSample {
        let surface = self.terrain.surface(x, z);
        if let Some(column) = self.saved.get(&(x.div_euclid(16), z.div_euclid(16))) {
            let saved = column[(z.rem_euclid(16) * 16 + x.rem_euclid(16)) as usize];
            let state = BlockState(saved.state);
            return SurfaceSample {
                height: i32::from(saved.height),
                block: state.id(),
                data: state.meta(),
                biome: surface.biome,
                water_level: (saved.water != NO_TOP).then_some(i32::from(saved.water)),
                canopy: None,
            };
        }
        let canopy = if footprint <= EXACT_TREES_UP_TO {
            self.exact_canopy(x, z)
        } else {
            self.likely_canopy(x, z, surface.biome, surface.height)
        };
        let snowy = |top: i32| self.terrain.snow_at(surface.biome, top + 1);
        let canopy = canopy.map(|c| Canopy {
            snowy: snowy(c.top),
            ..c
        });
        let snow =
            surface.water_level.is_none() && surface.height >= SEA - 1 && snowy(surface.height);
        let ice = surface.water_level.filter(|&level| snowy(level - 1));
        let (height, block, data, water_level) = match ice {
            Some(level) => (level, ICE, 0, None),
            None if snow => (surface.height, SNOW_LAYER, 0, None),
            None => (
                surface.height,
                surface.block,
                surface.data,
                surface.water_level,
            ),
        };
        SurfaceSample {
            height,
            block,
            data,
            biome: surface.biome,
            water_level,
            canopy,
        }
    }
}

fn saved_surfaces(chunk: &SavedChunk) -> Box<[SavedColumn; 256]> {
    let tables = light_tables();
    let mut sections: Vec<&(u8, Section)> = chunk.sections.iter().collect();
    sections.sort_unstable_by_key(|(y, _)| std::cmp::Reverse(*y));
    let mut out = Box::new(
        [SavedColumn {
            height: 0,
            state: BlockState::new(7, 0).0,
            water: NO_TOP,
        }; 256],
    );
    for lz in 0..16 {
        for lx in 0..16 {
            let mut water = NO_TOP;
            let mut snow = false;
            'column: for (section_y, section) in &sections {
                for ly in (0..16).rev() {
                    let state = section.get(lx, ly, lz);
                    if state.is_air() {
                        continue;
                    }
                    let y = i16::from(*section_y) * 16 + ly as i16;
                    if WATER_IDS.contains(&state.id()) {
                        if water == NO_TOP {
                            water = y;
                        }
                        continue;
                    }
                    if state.id() == SNOW_LAYER && water == NO_TOP {
                        snow = true;
                        continue;
                    }
                    if tables.opacity(state) == 0 {
                        continue;
                    }
                    out[lz * 16 + lx] = SavedColumn {
                        height: y,
                        state: if snow {
                            BlockState::new(SNOW_LAYER, 0).0
                        } else {
                            state.0
                        },
                        water,
                    };
                    break 'column;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use mako_integrated_server::SavedChunk;

    use super::*;

    #[test]
    fn unedited_columns_come_from_the_generator() {
        let terrain = Terrain::new(5);
        let source = WorldSurface::new(terrain, &ChunkStore::default());
        let sample = source.sample_area(-37, 1234, 4);
        let surface = terrain.surface(-37, 1234);
        assert_eq!(sample.height, surface.height);
        assert_eq!(sample.block, surface.block);
        assert_eq!(sample.water_level, surface.water_level);
    }

    #[test]
    fn voxel_chunks_match_the_generated_blocks_near_the_surface() {
        let terrain = Terrain::new(5);
        let source = WorldSurface::new(terrain, &ChunkStore::default());
        for (cx, cz) in [(0, 0), (-7, 12), (40, -3)] {
            let voxels = source.voxels(cx, cz).unwrap();
            assert!(Arc::ptr_eq(&voxels, &source.voxels(cx, cz).unwrap()));
            let column = terrain.chunk(cx, cz);
            for lz in 0..16 {
                for lx in 0..16 {
                    let (x, z) = (cx * 16 + lx as i32, cz * 16 + lz as i32);
                    for y in voxels.floor(lx, lz)..=255 {
                        assert_eq!(voxels.get(lx, y, lz), column.get(x, y, z), "{x} {y} {z}");
                    }
                }
            }
        }
    }

    #[test]
    fn saved_edits_replace_the_generated_voxels() {
        let terrain = Terrain::new(5);
        let source = WorldSurface::new(terrain, &edited_store());
        let voxels = source.voxels(2, -1).unwrap();
        assert_eq!(voxels.get(5, 4, 7), BlockState::new(98, 0).0);
        assert_eq!(voxels.get(9, 5, 9), BlockState::new(9, 0).0);
        assert_eq!(voxels.get(5, 6, 7), 0);
    }

    #[test]
    #[ignore]
    fn voxel_tile_cost() {
        use mako_render::lod_layout::{TILE_CELLS, TileKey};
        use mako_render::lod_mesh::build_tile;
        for (ring, tiles) in [(0u8, 0..48), (1, 0..24)] {
            let terrain = Terrain::new(1_808_009);
            let source = WorldSurface::new(terrain, &ChunkStore::default());
            let keys: Vec<TileKey> = tiles
                .map(|i| TileKey {
                    ring,
                    x: 11 + i % 8,
                    z: i / 8 - 3,
                    cuts: [None; 2],
                    voxel: true,
                })
                .collect();
            let started = std::time::Instant::now();
            let quads: usize = keys
                .iter()
                .map(|key| build_tile(&source, None, key).quads.len())
                .sum();
            let cold = started.elapsed();
            let started = std::time::Instant::now();
            for key in &keys {
                build_tile(&source, None, key);
            }
            let warm = started.elapsed();
            let cells = keys.len() * (TILE_CELLS * TILE_CELLS) as usize;
            let (bytes, chunks) = {
                let cache = lock(&source.voxels);
                let bytes: usize = cache.ready.values().map(|chunk| chunk.bytes()).sum();
                (bytes, cache.ready.len())
            };
            println!(
                "ring {ring}: {:.2} quads per cell, cold {:.1} ms per tile, warm {:.1} ms per tile, {} chunks, {:.1} KiB per chunk",
                quads as f64 / cells as f64,
                cold.as_secs_f64() * 1e3 / keys.len() as f64,
                warm.as_secs_f64() * 1e3 / keys.len() as f64,
                chunks,
                bytes as f64 / 1024.0 / chunks as f64,
            );
        }
    }

    fn edited_store() -> ChunkStore {
        let mut section = Section::empty();
        for lz in 0..16 {
            for lx in 0..16 {
                section.set(lx, 3, lz, BlockState::new(1, 0));
                section.set(lx, 4, lz, BlockState::new(98, 0));
            }
        }
        section.set(9, 5, 9, BlockState::new(9, 0));
        let mut store = ChunkStore::default();
        store.insert(
            2,
            -1,
            SavedChunk {
                sections: vec![(0, section)],
            },
        );
        store
    }

    #[test]
    fn saved_edits_replace_the_generated_surface_and_keep_the_biome() {
        let terrain = Terrain::new(5);
        let source = WorldSurface::new(terrain, &edited_store());
        let edited = source.sample(2 * 16 + 5, -16 + 7);
        assert_eq!((edited.height, edited.block), (4, 98));
        assert_eq!(edited.water_level, None);
        assert_eq!(edited.biome, terrain.surface(2 * 16 + 5, -16 + 7).biome);
        let pool = source.sample(2 * 16 + 9, -16 + 9);
        assert_eq!((pool.height, pool.water_level), (4, Some(5)));
        let beside = source.sample(3 * 16, -16);
        assert_eq!(beside.height, terrain.surface(3 * 16, -16).height);
    }

    #[test]
    fn many_saved_chunks_are_all_read() {
        let terrain = Terrain::new(5);
        let one = edited_store();
        let chunk = one.get(2, -1).unwrap().clone();
        let mut store = ChunkStore::default();
        for i in 0..4000 {
            store.insert(i % 64, i / 64, chunk.clone());
        }
        let source = WorldSurface::new(terrain, &store);
        assert_eq!(source.saved.len(), 4000);
        assert_eq!(source.sample(31 * 16, 62 * 16).block, 98);
    }

    #[test]
    fn trees_raise_the_far_surface_in_forests() {
        let terrain = Terrain::new(5);
        let source = WorldSurface::new(terrain, &ChunkStore::default());
        let (mut exact, mut likely, mut total) = (0, 0, 0);
        for i in 0..4000 {
            let (x, z) = (i * 7 % 2000 - 1000, i * 13 % 2000 - 1000);
            if terrain
                .forest(terrain.surface(x, z).biome)
                .is_none_or(|f| f.cover < 0.5)
            {
                continue;
            }
            total += 1;
            let near = source.sample_area(x, z, 1);
            let far = source.sample_area(x, z, 8);
            exact += usize::from(near.canopy.is_some_and(|c| c.top > near.height));
            likely += usize::from(far.canopy.is_some_and(|c| c.top > far.height));
        }
        assert!(total > 100, "{total}");
        assert!(exact * 4 > total, "{exact} of {total}");
        assert!(likely * 2 > total, "{likely} of {total}");
    }

    #[test]
    fn cold_land_is_snow_and_cold_water_is_ice_in_the_distance() {
        let terrain = Terrain::new(5);
        let source = WorldSurface::new(terrain, &ChunkStore::default());
        let (mut snow, mut ice) = (0, 0);
        for i in 0..20_000 {
            let (x, z) = (i * 37 % 8000 - 4000, i * 53 % 8000 - 4000);
            let surface = terrain.surface(x, z);
            let sample = source.sample_area(x, z, 8);
            match surface.water_level {
                Some(level) if terrain.snow_at(surface.biome, level - 1) => {
                    assert_eq!((sample.block, sample.water_level), (ICE, None));
                    ice += 1;
                }
                None if surface.height >= SEA - 1
                    && terrain.snow_at(surface.biome, surface.height + 1) =>
                {
                    assert_eq!(sample.block, SNOW_LAYER);
                    snow += 1;
                }
                _ => assert_ne!(sample.block, SNOW_LAYER),
            }
        }
        assert!(snow > 50, "{snow}");
        assert!(ice + snow > 50, "{ice}");
    }
}
