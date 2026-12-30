use super::super::zoom::zoom;
use super::blocks::{Blocks, State};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Pos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Pos {
    pub const SIDES: [(i32, i32, i32); 6] = [
        (0, -1, 0),
        (0, 1, 0),
        (0, 0, -1),
        (0, 0, 1),
        (-1, 0, 0),
        (1, 0, 0),
    ];

    pub fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    pub fn offset(self, x: i32, y: i32, z: i32) -> Self {
        Self::new(self.x + x, self.y + y, self.z + z)
    }

    pub fn sides(self) -> impl Iterator<Item = Self> {
        Self::SIDES
            .iter()
            .map(move |&(x, y, z)| self.offset(x, y, z))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heightmap {
    WorldSurfaceWg,
    OceanFloorWg,
    WorldSurface,
    OceanFloor,
    MotionBlocking,
    MotionBlockingNoLeaves,
}

const HEIGHTMAPS: [(&str, Heightmap); 6] = [
    ("WORLD_SURFACE_WG", Heightmap::WorldSurfaceWg),
    ("OCEAN_FLOOR_WG", Heightmap::OceanFloorWg),
    ("WORLD_SURFACE", Heightmap::WorldSurface),
    ("OCEAN_FLOOR", Heightmap::OceanFloor),
    ("MOTION_BLOCKING", Heightmap::MotionBlocking),
    (
        "MOTION_BLOCKING_NO_LEAVES",
        Heightmap::MotionBlockingNoLeaves,
    ),
];

impl Heightmap {
    pub fn from_name(name: &str) -> Option<Self> {
        HEIGHTMAPS
            .iter()
            .find_map(|&(n, kind)| (n == name).then_some(kind))
    }

    fn counts(self, blocks: &Blocks, state: State) -> bool {
        let info = blocks.info(state);
        match self {
            Self::WorldSurfaceWg | Self::WorldSurface => !info.air,
            Self::OceanFloorWg | Self::OceanFloor => info.solid,
            Self::MotionBlocking => info.solid || info.fluid.is_some(),
            Self::MotionBlockingNoLeaves => (info.solid || info.fluid.is_some()) && !info.leaves,
        }
    }

    fn is_live(self) -> bool {
        !matches!(self, Self::WorldSurfaceWg | Self::OceanFloorWg)
    }
}

pub trait Level {
    fn min_y(&self) -> i32;
    fn height(&self) -> i32;
    fn state(&self, at: Pos) -> State;
    fn set(&mut self, blocks: &Blocks, at: Pos, state: State) -> bool;
    fn set_below_heightmaps(&mut self, at: Pos, state: State) -> bool;
    fn surface(&self, kind: Heightmap, x: i32, z: i32) -> i32;
    fn biome(&self, at: Pos) -> u16;

    fn contains_y(&self, y: i32) -> bool {
        (self.min_y()..self.min_y() + self.height()).contains(&y)
    }
}

pub struct RegionChunk {
    pub states: Vec<State>,
    pub biomes: Vec<u16>,
}

struct Column {
    states: Vec<State>,
    biomes: Vec<u16>,
    surfaces: [Vec<i32>; 6],
}

pub struct Region {
    origin: (i32, i32),
    size: (i32, i32),
    min_y: i32,
    height: i32,
    zoom_seed: i64,
    columns: Vec<Column>,
    center: (i32, i32),
}

impl Region {
    pub fn new(
        origin: (i32, i32),
        size: (i32, i32),
        (min_y, height): (i32, i32),
        zoom_seed: i64,
        blocks: &Blocks,
        chunks: Vec<RegionChunk>,
    ) -> Result<Self, String> {
        if size.0 < 1 || size.1 < 1 || chunks.len() != (size.0 * size.1) as usize {
            return Err("chunk count does not match the region".into());
        }
        let mut columns = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            if chunk.states.len() != height as usize * 256
                || chunk.biomes.len() != height as usize / 4 * 16
            {
                return Err("chunk with a wrong size".into());
            }
            let surfaces = HEIGHTMAPS.map(|(_, kind)| {
                (0..256)
                    .map(|cell| first_free(blocks, kind, &chunk.states, cell, height) + min_y)
                    .collect()
            });
            columns.push(Column {
                states: chunk.states,
                biomes: chunk.biomes,
                surfaces,
            });
        }
        Ok(Self {
            origin,
            size,
            min_y,
            height,
            zoom_seed,
            columns,
            center: origin,
        })
    }

    pub fn set_center(&mut self, cx: i32, cz: i32) {
        self.center = (cx, cz);
    }

    fn column_index(&self, cx: i32, cz: i32) -> Option<usize> {
        let (x, z) = (cx - self.origin.0, cz - self.origin.1);
        ((0..self.size.0).contains(&x) && (0..self.size.1).contains(&z))
            .then(|| (z * self.size.0 + x) as usize)
    }

    pub fn chunk(&self, cx: i32, cz: i32) -> Option<&[State]> {
        self.column_index(cx, cz)
            .map(|i| self.columns[i].states.as_slice())
    }

    pub fn chunk_biomes(&self, cx: i32, cz: i32) -> &[u16] {
        self.column_index(cx, cz)
            .map(|i| self.columns[i].biomes.as_slice())
            .unwrap_or_default()
    }

    fn writable(&self, at: Pos) -> Option<usize> {
        let (cx, cz) = (at.x >> 4, at.z >> 4);
        let near = (cx - self.center.0).abs() <= 1 && (cz - self.center.1).abs() <= 1;
        if !near || !self.contains_y(at.y) {
            return None;
        }
        self.column_index(cx, cz)
    }

    fn cell(at: Pos) -> usize {
        ((at.z & 15) * 16 + (at.x & 15)) as usize
    }
}

fn first_free(blocks: &Blocks, kind: Heightmap, states: &[State], cell: usize, top: i32) -> i32 {
    (0..top)
        .rev()
        .find(|&y| kind.counts(blocks, states[y as usize * 256 + cell]))
        .map_or(0, |y| y + 1)
}

impl Level for Region {
    fn min_y(&self) -> i32 {
        self.min_y
    }

    fn height(&self) -> i32 {
        self.height
    }

    fn state(&self, at: Pos) -> State {
        if !self.contains_y(at.y) {
            return Blocks::AIR;
        }
        let Some(column) = self.column_index(at.x >> 4, at.z >> 4) else {
            return Blocks::AIR;
        };
        self.columns[column].states[(at.y - self.min_y) as usize * 256 + Self::cell(at)]
    }

    fn set_below_heightmaps(&mut self, at: Pos, state: State) -> bool {
        let Some(index) = self.writable(at) else {
            return false;
        };
        let cell = (at.y - self.min_y) as usize * 256 + Self::cell(at);
        self.columns[index].states[cell] = state;
        true
    }

    fn set(&mut self, blocks: &Blocks, at: Pos, state: State) -> bool {
        let Some(index) = self.writable(at) else {
            return false;
        };
        let cell = Self::cell(at);
        let y = at.y - self.min_y;
        let column = &mut self.columns[index];
        column.states[y as usize * 256 + cell] = state;
        for ((_, kind), surface) in HEIGHTMAPS.iter().zip(&mut column.surfaces) {
            if !kind.is_live() {
                continue;
            }
            if kind.counts(blocks, state) {
                surface[cell] = surface[cell].max(at.y + 1);
            } else if surface[cell] == at.y + 1 {
                surface[cell] = first_free(blocks, *kind, &column.states, cell, y) + self.min_y;
            }
        }
        true
    }

    fn surface(&self, kind: Heightmap, x: i32, z: i32) -> i32 {
        let Some(index) = self.column_index(x >> 4, z >> 4) else {
            return self.min_y;
        };
        self.columns[index].surfaces[kind as usize][Self::cell(Pos::new(x, 0, z))]
    }

    fn biome(&self, at: Pos) -> u16 {
        let (qx, qy, qz) = zoom(self.zoom_seed, at.x, at.y, at.z);
        let cx = (qx >> 2).clamp(self.origin.0, self.origin.0 + self.size.0 - 1);
        let cz = (qz >> 2).clamp(self.origin.1, self.origin.1 + self.size.1 - 1);
        let y = (qy - (self.min_y >> 2)).clamp(0, self.height / 4 - 1);
        let index = (y * 16 + (qz & 3) * 4 + (qx & 3)) as usize;
        self.chunk_biomes(cx, cz)
            .get(index)
            .copied()
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn worldgen_heightmaps_stay_and_live_ones_follow() {
        let mut blocks = Blocks::new(HashMap::new());
        let stone = blocks.intern("minecraft:stone");
        let water = blocks.intern("minecraft:water[level=0]");
        let mut states = vec![Blocks::AIR; 32 * 256];
        states[..4 * 256].fill(stone);
        states[4 * 256..6 * 256].fill(water);
        let chunk = RegionChunk {
            states,
            biomes: vec![0; 8 * 16],
        };
        let mut region =
            Region::new((0, 0), (1, 1), (-16, 32), 1, &blocks, vec![chunk]).expect("region");
        assert_eq!(region.surface(Heightmap::OceanFloorWg, 3, 3), -12);
        assert_eq!(region.surface(Heightmap::WorldSurfaceWg, 3, 3), -10);
        assert!(region.set(&blocks, Pos::new(3, -5, 3), stone));
        assert_eq!(region.surface(Heightmap::OceanFloor, 3, 3), -4);
        assert_eq!(region.surface(Heightmap::OceanFloorWg, 3, 3), -12);
        assert!(region.set(&blocks, Pos::new(3, -5, 3), Blocks::AIR));
        assert_eq!(region.surface(Heightmap::OceanFloor, 3, 3), -12);
        assert_eq!(region.surface(Heightmap::MotionBlocking, 3, 3), -10);
        assert!(!region.set(&blocks, Pos::new(-1, 0, 0), stone));
        assert!(region.set_below_heightmaps(Pos::new(3, 5, 3), stone));
        assert_eq!(region.state(Pos::new(3, 5, 3)), stone);
        assert_eq!(region.surface(Heightmap::WorldSurface, 3, 3), -10);
    }
}
