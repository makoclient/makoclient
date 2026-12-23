use std::sync::{Arc, OnceLock};

use mako_world::BlockState;
use mako_world::blocks::{RenderKind, render_tables, tint};
use mako_world::light::light_tables;

use crate::biome_colors::{self, BiomeColors, ColumnNoise, Kind as TintKind};
use crate::block_variants::variant_choice;
use crate::lod_layout::{TILE_CELLS, TileKey};
use crate::lod_mesh::{
    FULL_LIGHT, FaceLook, LodPalette, LodQuad, NO_MATERIAL, Paint, SurfaceSource, TileMesh,
    WATER_TOP, cell_included, face, fallback_color, flag, flat_look_tinted, merge_runs,
    pack_height, slot, water_color,
};

const AIR: u16 = 0;
const STONE: u16 = 1 << 4;
const BEDROCK: u16 = 7 << 4;
const WATER_STILL: u16 = 9 << 4;
const WORLD_TOP: i32 = 255;
const FLOOR_DEPTH: i32 = 8;
const EDGE_DEPTH: i32 = 8;
const COOLING_START: i32 = 64;
const WATER_SIDE_SHADE: f32 = 0.6;

#[derive(Debug, Clone)]
pub struct VoxelChunk {
    floors: [i16; 256],
    starts: [u32; 257],
    states: Box<[u16]>,
    under: [u16; 256],
    biomes: [u8; 256],
}

impl VoxelChunk {
    pub fn build(biomes: [u8; 256], block: impl Fn(usize, i32, usize) -> u16) -> Self {
        Self::build_to(biomes, WORLD_TOP, block)
    }

    pub fn build_to(
        biomes: [u8; 256],
        highest: i32,
        block: impl Fn(usize, i32, usize) -> u16,
    ) -> Self {
        let infos = infos();
        let mut tops = [-1i32; 256];
        let mut grounds = [0i32; 256];
        for lz in 0..16 {
            for lx in 0..16 {
                let column = lz * 16 + lx;
                let mut y = highest.min(WORLD_TOP);
                while y >= 0 {
                    let state = block(lx, y, lz);
                    if state != AIR {
                        if tops[column] < 0 {
                            tops[column] = y;
                        }
                        if infos[usize::from(state)].ground {
                            grounds[column] = y;
                            break;
                        }
                    }
                    y -= 1;
                }
            }
        }
        let mut floors = [0i16; 256];
        let mut starts = [0u32; 257];
        let mut under = [BEDROCK; 256];
        let mut states = Vec::new();
        for lz in 0..16 {
            for lx in 0..16 {
                let column = lz * 16 + lx;
                let mut lowest = grounds[column];
                for dz in -1..=1i32 {
                    for dx in -1..=1i32 {
                        let (nx, nz) = (lx as i32 + dx, lz as i32 + dz);
                        if (0..16).contains(&nx) && (0..16).contains(&nz) {
                            lowest = lowest.min(grounds[(nz * 16 + nx) as usize]);
                        }
                    }
                }
                let edge = lx == 0 || lz == 0 || lx == 15 || lz == 15;
                let depth = FLOOR_DEPTH + if edge { EDGE_DEPTH } else { 0 };
                let top = tops[column];
                let floor = (lowest - depth).clamp(0, (top + 1).max(0));
                floors[column] = floor as i16;
                starts[column] = states.len() as u32;
                for y in floor..=top {
                    states.push(block(lx, y, lz));
                }
                if floor > 0 {
                    let below = block(lx, floor - 1, lz);
                    under[column] = if infos[usize::from(below)].kind == Kind::Solid {
                        below
                    } else {
                        STONE
                    };
                }
            }
        }
        starts[256] = states.len() as u32;
        Self {
            floors,
            starts,
            states: states.into_boxed_slice(),
            under,
            biomes,
        }
    }

    pub fn get(&self, lx: usize, y: i32, lz: usize) -> u16 {
        let column = lz * 16 + lx;
        let floor = i32::from(self.floors[column]);
        if y < floor {
            return if y < 0 { BEDROCK } else { self.under[column] };
        }
        let at = self.starts[column] as usize + (y - floor) as usize;
        if at >= self.starts[column + 1] as usize {
            AIR
        } else {
            self.states[at]
        }
    }

    pub fn floor(&self, lx: usize, lz: usize) -> i32 {
        i32::from(self.floors[lz * 16 + lx])
    }

    pub fn top(&self, lx: usize, lz: usize) -> i32 {
        let column = lz * 16 + lx;
        self.floor(lx, lz) + (self.starts[column + 1] - self.starts[column]) as i32 - 1
    }

    pub fn biome(&self, lx: usize, lz: usize) -> u8 {
        self.biomes[lz * 16 + lx]
    }

    pub fn bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.states.len() * 2
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Air,
    Solid,
    Leaves,
    Clear,
    Partial,
    Water,
    Lava,
    Cross,
}

#[derive(Debug, Clone, Copy)]
struct Info {
    kind: Kind,
    opacity: u8,
    ao_solid: bool,
    neighbour_light: bool,
    ground: bool,
    height: f32,
    rotate_top: bool,
}

fn infos() -> &'static [Info] {
    static INFOS: OnceLock<Vec<Info>> = OnceLock::new();
    INFOS.get_or_init(|| {
        let tables = render_tables();
        let light = light_tables();
        (0..=u16::MAX)
            .map(|raw| {
                let state = BlockState(raw);
                let render = tables.state(state);
                let id = state.id();
                let meta = state.meta();
                let opacity = light.opacity(state);
                let (kind, height) = if state.is_air() {
                    (Kind::Air, 1.0)
                } else {
                    match id {
                        8 | 9 => (Kind::Water, 1.0),
                        10 | 11 => (Kind::Lava, 1.0),
                        18 | 161 => (Kind::Leaves, 1.0),
                        78 => (Kind::Partial, f32::from((meta & 7) + 1) / 8.0),
                        44 | 126 if meta & 8 == 0 => (Kind::Partial, 0.5),
                        171 => (Kind::Partial, 1.0 / 16.0),
                        60 => (Kind::Partial, 15.0 / 16.0),
                        81 => (Kind::Clear, 1.0),
                        _ => match render.kind {
                            RenderKind::Air | RenderKind::Unsupported => (Kind::Air, 1.0),
                            RenderKind::Cross => (Kind::Cross, 1.0),
                            RenderKind::Solid if render.occludes => (Kind::Solid, 1.0),
                            RenderKind::Solid | RenderKind::Translucent => (Kind::Clear, 1.0),
                            RenderKind::Cutout if render.occludes => (Kind::Solid, 1.0),
                            RenderKind::Cutout => (Kind::Air, 1.0),
                        },
                    }
                };
                let tree = matches!(id, 17 | 162 | 18 | 161 | 99 | 100);
                Info {
                    kind,
                    opacity,
                    ao_solid: render.occludes,
                    neighbour_light: !render.occludes && opacity >= 15,
                    ground: opacity >= 15 && !tree && kind == Kind::Solid,
                    height,
                    rotate_top: matches!(id, 2 | 3 | 12),
                }
            })
            .collect()
    })
}

fn info(state: u16) -> &'static Info {
    &infos()[usize::from(state)]
}

fn representative(states: &[u16; 4]) -> u16 {
    let most = |wanted: &dyn Fn(Kind) -> bool| -> Option<(u16, usize)> {
        let mut best: Option<(u16, usize)> = None;
        for state in states {
            if !wanted(info(*state).kind) {
                continue;
            }
            let count = states.iter().filter(|s| *s == state).count();
            if best.is_none_or(|(_, c)| count > c) {
                best = Some((*state, count));
            }
        }
        best
    };
    let count =
        |wanted: &dyn Fn(Kind) -> bool| states.iter().filter(|s| wanted(info(**s).kind)).count();
    let solid = |k: Kind| matches!(k, Kind::Solid | Kind::Leaves | Kind::Clear | Kind::Lava);
    if count(&solid) >= 2 {
        return most(&solid).map_or(AIR, |(s, _)| s);
    }
    if count(&|k| k == Kind::Partial) >= 2 {
        return most(&|k| k == Kind::Partial).map_or(AIR, |(s, _)| s);
    }
    let water = count(&|k| k == Kind::Water);
    if water >= 1 && water + count(&solid) >= 2 {
        return WATER_STILL;
    }
    AIR
}

struct Grid {
    cell: i32,
    margin: i32,
    width: i32,
    origin: (i32, i32),
    low: i32,
    high: i32,
    states: Vec<u16>,
    light: Vec<u8>,
    biomes: Vec<u8>,
    noise: Vec<ColumnNoise>,
}

impl Grid {
    fn layer(&self) -> usize {
        (self.width * self.width) as usize
    }

    fn index(&self, i: i32, y: i32, j: i32) -> Option<usize> {
        if i < 0 || j < 0 || i >= self.width || j >= self.width || y < self.low || y > self.high {
            return None;
        }
        Some((y - self.low) as usize * self.layer() + (j * self.width + i) as usize)
    }

    fn state(&self, i: i32, y: i32, j: i32) -> u16 {
        match self.index(i, y, j) {
            Some(at) => self.states[at],
            None if y > self.high => AIR,
            None if y < self.low => STONE,
            None => AIR,
        }
    }

    fn sky(&self, i: i32, y: i32, j: i32) -> u8 {
        match self.index(i, y, j) {
            Some(at) => self.light[at],
            None if y > self.high => 15,
            None => 0,
        }
    }

    fn sample(&self, i: i32, y: i32, j: i32) -> (u8, bool) {
        let info = info(self.state(i, y, j));
        if !info.neighbour_light {
            return (self.sky(i, y, j), info.ao_solid);
        }
        let light = [
            (1, 0, 0),
            (-1, 0, 0),
            (0, 1, 0),
            (0, -1, 0),
            (0, 0, 1),
            (0, 0, -1),
        ]
        .iter()
        .fold(self.sky(i, y, j), |best, (dx, dy, dz)| {
            best.max(self.sky(i + dx, y + dy, j + dz))
        });
        (light, info.ao_solid)
    }

    fn column(&self, i: i32, j: i32) -> usize {
        (j * self.width + i) as usize
    }

    fn block_x(&self, i: i32) -> i32 {
        self.origin.0 + (i - self.margin) * self.cell
    }

    fn block_z(&self, j: i32) -> i32 {
        self.origin.1 + (j - self.margin) * self.cell
    }
}

struct Chunks {
    min: (i32, i32),
    span: i32,
    chunks: Vec<Arc<VoxelChunk>>,
}

impl Chunks {
    fn at(&self, x: i32, z: i32) -> (&VoxelChunk, usize, usize) {
        let (cx, cz) = (x.div_euclid(16) - self.min.0, z.div_euclid(16) - self.min.1);
        let chunk = &self.chunks[(cz * self.span + cx) as usize];
        (chunk, x.rem_euclid(16) as usize, z.rem_euclid(16) as usize)
    }
}

fn load_chunks(source: &dyn SurfaceSource, min: (i32, i32), max: (i32, i32)) -> Option<Chunks> {
    let (cx0, cz0) = (min.0.div_euclid(16), min.1.div_euclid(16));
    let (cx1, cz1) = ((max.0 - 1).div_euclid(16), (max.1 - 1).div_euclid(16));
    let span = cx1 - cx0 + 1;
    let mut chunks = Vec::with_capacity((span * (cz1 - cz0 + 1)) as usize);
    for cz in cz0..=cz1 {
        for cx in cx0..=cx1 {
            chunks.push(source.voxels(cx, cz)?);
        }
    }
    Some(Chunks {
        min: (cx0, cz0),
        span,
        chunks,
    })
}

fn build_grid(source: &dyn SurfaceSource, key: &TileKey) -> Option<Grid> {
    let cell = key.cell();
    let margin = if cell == 1 { 6 } else { 4 };
    let width = TILE_CELLS + 2 * margin;
    let origin = key.origin();
    let min = (origin.0 - margin * cell, origin.1 - margin * cell);
    let max = (min.0 + width * cell, min.1 + width * cell);
    let chunks = load_chunks(source, min, max)?;
    let (mut low, mut high) = (i32::MAX, i32::MIN);
    for z in min.1..max.1 {
        for x in min.0..max.0 {
            let (chunk, lx, lz) = chunks.at(x, z);
            low = low.min(chunk.floor(lx, lz) - 1);
            high = high.max(chunk.top(lx, lz) + 1);
        }
    }
    let low = low.clamp(0, WORLD_TOP);
    let high = high.clamp(low, WORLD_TOP);
    let colors = biome_colors::installed();
    let mut grid = Grid {
        cell,
        margin,
        width,
        origin,
        low,
        high,
        states: vec![AIR; (width * width) as usize * (high - low + 1) as usize],
        light: Vec::new(),
        biomes: vec![1; (width * width) as usize],
        noise: Vec::with_capacity((width * width) as usize),
    };
    let layer = grid.layer();
    for j in 0..width {
        for i in 0..width {
            let column = grid.column(i, j);
            let (x, z) = (grid.block_x(i), grid.block_z(j));
            grid.noise.push(colors.map_or(
                ColumnNoise {
                    swamp: 0.0,
                    temperature: 0.0,
                },
                |c| c.column_noise(x, z),
            ));
            if cell == 1 {
                let (chunk, lx, lz) = chunks.at(x, z);
                grid.biomes[column] = chunk.biome(lx, lz);
                for y in low..=high {
                    grid.states[(y - low) as usize * layer + column] = chunk.get(lx, y, lz);
                }
            } else {
                let parts: [(&VoxelChunk, usize, usize); 4] = [
                    chunks.at(x, z),
                    chunks.at(x + 1, z),
                    chunks.at(x, z + 1),
                    chunks.at(x + 1, z + 1),
                ];
                grid.biomes[column] = parts[0].0.biome(parts[0].1, parts[0].2);
                for y in low..=high {
                    let states = parts.map(|(chunk, lx, lz)| chunk.get(lx, y, lz));
                    grid.states[(y - low) as usize * layer + column] = representative(&states);
                }
            }
        }
    }
    sky_light(&mut grid);
    Some(grid)
}

fn sky_light(grid: &mut Grid) {
    let layer = grid.layer();
    let width = grid.width;
    grid.light = vec![0; grid.states.len()];
    let mut heights = vec![grid.high + 1; layer];
    for j in 0..width {
        for i in 0..width {
            let column = grid.column(i, j);
            let mut y = grid.high;
            while y >= grid.low {
                let at = (y - grid.low) as usize * layer + column;
                if info(grid.states[at]).opacity > 0 {
                    break;
                }
                grid.light[at] = 15;
                y -= 1;
            }
            heights[column] = y + 1;
        }
    }
    let mut queue: Vec<u32> = Vec::new();
    for j in 0..width {
        for i in 0..width {
            let column = grid.column(i, j);
            let own = heights[column];
            let mut reach = own;
            for (di, dj) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (ni, nj) = (i + di, j + dj);
                if (0..width).contains(&ni) && (0..width).contains(&nj) {
                    reach = reach.max(heights[grid.column(ni, nj)]);
                }
            }
            for y in own..=reach.min(grid.high) {
                queue.push(((y - grid.low) as usize * layer + column) as u32);
            }
        }
    }
    let mut head = 0;
    while head < queue.len() {
        let at = queue[head] as usize;
        head += 1;
        let level = grid.light[at];
        if level <= 1 {
            continue;
        }
        let y = (at / layer) as i32 + grid.low;
        let rest = (at % layer) as i32;
        let (i, j) = (rest % width, rest / width);
        for (dx, dy, dz) in [
            (1, 0, 0),
            (-1, 0, 0),
            (0, 0, 1),
            (0, 0, -1),
            (0, -1, 0),
            (0, 1, 0),
        ] {
            let Some(next) = grid.index(i + dx, y + dy, j + dz) else {
                continue;
            };
            let opacity = info(grid.states[next]).opacity;
            if opacity >= 15 {
                continue;
            }
            let value = level.saturating_sub(opacity.max(1));
            if value > grid.light[next] {
                grid.light[next] = value;
                queue.push(next as u32);
            }
        }
    }
}

struct Tints<'a> {
    grid: &'a Grid,
    colors: Option<&'static BiomeColors>,
}

impl Tints<'_> {
    fn color(&self, kind: u8, i: i32, y: i32, j: i32) -> [u8; 3] {
        let kind = tint::blended(kind);
        let biome_kind = match kind {
            tint::NONE => return [255; 3],
            tint::GRASS => TintKind::Grass,
            tint::FOLIAGE => TintKind::Foliage,
            tint::WATER => TintKind::Water,
            fixed => return tint::color(fixed),
        };
        let Some(colors) = self.colors else {
            return tint::color(kind);
        };
        let y = if y <= COOLING_START { COOLING_START } else { y };
        let mut sum = [0u32; 3];
        for dj in -1..=1 {
            for di in -1..=1 {
                let (ni, nj) = (
                    (i + di).clamp(0, self.grid.width - 1),
                    (j + dj).clamp(0, self.grid.width - 1),
                );
                let column = self.grid.column(ni, nj);
                let c = colors.color_at(
                    biome_kind,
                    self.grid.biomes[column],
                    y,
                    self.grid.noise[column],
                );
                for (s, c) in sum.iter_mut().zip(c) {
                    *s += u32::from(c);
                }
            }
        }
        sum.map(|s| (s / 9) as u8)
    }
}

#[derive(Clone, Copy)]
struct Dir {
    face: u8,
    normal: (i32, i32, i32),
    t1: (i32, i32, i32),
    t2: (i32, i32, i32),
    slot: usize,
}

const DIRS: [Dir; 6] = [
    Dir {
        face: face::UP,
        normal: (0, 1, 0),
        t1: (1, 0, 0),
        t2: (0, 0, 1),
        slot: slot::UP,
    },
    Dir {
        face: face::DOWN,
        normal: (0, -1, 0),
        t1: (1, 0, 0),
        t2: (0, 0, 1),
        slot: slot::DOWN,
    },
    Dir {
        face: face::NORTH,
        normal: (0, 0, -1),
        t1: (1, 0, 0),
        t2: (0, 1, 0),
        slot: slot::SIDE,
    },
    Dir {
        face: face::SOUTH,
        normal: (0, 0, 1),
        t1: (1, 0, 0),
        t2: (0, 1, 0),
        slot: slot::SIDE,
    },
    Dir {
        face: face::WEST,
        normal: (-1, 0, 0),
        t1: (0, 0, 1),
        t2: (0, 1, 0),
        slot: slot::SIDE,
    },
    Dir {
        face: face::EAST,
        normal: (1, 0, 0),
        t1: (0, 0, 1),
        t2: (0, 1, 0),
        slot: slot::SIDE,
    },
];

fn corner_lights(grid: &Grid, (i, y, j): (i32, i32, i32), dir: &Dir) -> [u8; 4] {
    let q = (i + dir.normal.0, y + dir.normal.1, j + dir.normal.2);
    let mut light = [[0u8; 3]; 3];
    let mut solid = [[false; 3]; 3];
    for (a, (light_row, solid_row)) in light.iter_mut().zip(&mut solid).enumerate() {
        for b in 0..3 {
            let (da, db) = (a as i32 - 1, b as i32 - 1);
            (light_row[b], solid_row[b]) = grid.sample(
                q.0 + da * dir.t1.0 + db * dir.t2.0,
                q.1 + da * dir.t1.1 + db * dir.t2.1,
                q.2 + da * dir.t1.2 + db * dir.t2.2,
            );
        }
    }
    let center = light[1][1];
    [(0, 0), (2, 0), (0, 2), (2, 2)].map(|(a, b)| {
        let solid1 = solid[a][1];
        let solid2 = solid[1][b];
        let (corner_light, corner_solid) = if solid1 && solid2 {
            (light[a][1], solid1)
        } else {
            (light[a][b], solid[a][b])
        };
        let mut sky = u32::from(center);
        for l in [light[a][1], light[1][b], corner_light] {
            sky += u32::from(if l == 0 { center } else { l });
        }
        let ao =
            u8::from(solid[1][1]) + u8::from(solid1) + u8::from(solid2) + u8::from(corner_solid);
        ((sky.min(60) as u8) << 2) | ao.min(3)
    })
}

fn flat_light(level: u8) -> [u8; 4] {
    [(level.min(15) * 4) << 2; 4]
}

fn hides(own: Kind, own_state: u16, neighbour: u16) -> bool {
    let other = info(neighbour).kind;
    match other {
        Kind::Solid | Kind::Leaves | Kind::Lava => true,
        Kind::Water => own != Kind::Water,
        Kind::Clear => own == Kind::Clear && own_state == neighbour,
        Kind::Air | Kind::Partial | Kind::Cross => false,
    }
}

fn brightness(level: u8) -> f32 {
    let b = f32::from(level.min(15)) / 15.0;
    b / (4.0 - 3.0 * b)
}

struct Mesher<'a> {
    grid: &'a Grid,
    tints: Tints<'a>,
    palette: Option<&'a LodPalette>,
    textured: bool,
    quads: Vec<LodQuad>,
    min_y: f32,
    max_y: f32,
}

impl Mesher<'_> {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        face: u8,
        a: i32,
        b: i32,
        low: f32,
        high: f32,
        paint: Paint,
        light: [u8; 4],
        flags: u8,
    ) {
        let (low_packed, high_packed) = (pack_height(low), pack_height(high));
        if face != face::UP && face != face::DOWN && high_packed <= low_packed {
            return;
        }
        self.min_y = self.min_y.min(low);
        self.max_y = self.max_y.max(high);
        self.quads.push(LodQuad {
            cell: [a as u8, b as u8, 1, face],
            y: [low_packed, high_packed],
            color: [paint.color[0], paint.color[1], paint.color[2], flags],
            material: [paint.material, 0],
            light,
        });
    }

    fn look(&self, state: u16, slot: usize) -> Option<FaceLook> {
        self.palette
            .and_then(|p| p.face_look(BlockState(state), slot))
    }

    fn paint(&self, state: u16, slot: usize, (i, y, j): (i32, i32, i32)) -> Paint {
        let block = BlockState(state);
        let biome = self.grid.biomes[self.grid.column(i, j)];
        match self.look(state, slot) {
            Some(look) if self.textured && look.material != NO_MATERIAL => Paint {
                color: self.tints.color(look.tint, i, y, j),
                material: look.material,
            },
            Some(look) => Paint::flat(flat_look_tinted(
                &look,
                self.tints.color(look.tint, i, y, j),
            )),
            None => Paint::flat(fallback_color(block.id(), block.meta(), biome).map(f32::from)),
        }
    }

    fn top_color(&self, state: u16, (i, y, j): (i32, i32, i32)) -> [f32; 3] {
        let block = BlockState(state);
        match self.look(state, slot::UP) {
            Some(look) => flat_look_tinted(&look, self.tints.color(look.tint, i, y, j)),
            None => fallback_color(
                block.id(),
                block.meta(),
                self.grid.biomes[self.grid.column(i, j)],
            )
            .map(f32::from),
        }
    }

    fn cube(&mut self, at: (i32, i32, i32), tile: (i32, i32), state: u16, kind: Kind) {
        let (i, y, j) = at;
        let own = info(state);
        let top = if kind == Kind::Partial {
            own.height
        } else {
            1.0
        };
        let cell = self.grid.cell;
        let rotate = self.textured && cell == 1 && own.rotate_top;
        for dir in &DIRS {
            let neighbour = self
                .grid
                .state(i + dir.normal.0, y + dir.normal.1, j + dir.normal.2);
            let exposed = if kind == Kind::Partial && dir.face == face::UP {
                true
            } else if dir.face == face::UP && info(neighbour).kind == Kind::Partial {
                false
            } else {
                !hides(kind, state, neighbour)
            };
            if !exposed {
                continue;
            }
            let paint = self.paint(state, dir.slot, at);
            let light = if kind == Kind::Lava {
                [FULL_LIGHT; 4]
            } else {
                corner_lights(self.grid, at, dir)
            };
            let y = y as f32;
            let (a, b, low, high) = match dir.face {
                face::UP => (tile.0, tile.1, y + top, y + top),
                face::DOWN => (tile.0, tile.1, y, y),
                face::NORTH => (tile.0, tile.1, y, y + top),
                face::SOUTH => (tile.0, tile.1 + 1, y, y + top),
                face::WEST => (tile.1, tile.0, y, y + top),
                _ => (tile.1, tile.0 + 1, y, y + top),
            };
            let flags = if rotate && dir.face == face::UP {
                let wx = self.grid.block_x(i);
                let wz = self.grid.block_z(j);
                (variant_choice([wx, at.1, wz], 4) as u8) << flag::ROTATION_SHIFT
            } else {
                0
            };
            self.push(dir.face, a, b, low, high, paint, light, flags);
        }
    }

    fn water(&mut self, at: (i32, i32, i32), tile: (i32, i32)) {
        let (i, y, j) = at;
        let above = self.grid.state(i, y + 1, j);
        let above_kind = info(above).kind;
        let covered = matches!(
            above_kind,
            Kind::Water | Kind::Solid | Kind::Leaves | Kind::Lava
        );
        let surface = if above_kind == Kind::Water {
            1.0
        } else {
            WATER_TOP
        };
        let biome = self.grid.biomes[self.grid.column(i, j)];
        let textured_water = self
            .look(WATER_STILL, slot::UP)
            .filter(|look| self.textured && look.material != NO_MATERIAL);
        if !covered {
            let mut bottom = y - 1;
            while bottom > self.grid.low && info(self.grid.state(i, bottom, j)).kind == Kind::Water
            {
                bottom -= 1;
            }
            let ground = self.grid.state(i, bottom, j);
            let level = self.grid.sky(i, bottom + 1, j);
            let seen = self
                .top_color(ground, (i, bottom, j))
                .map(|c| c * brightness(level));
            let paint = match textured_water {
                Some(look) => Paint {
                    color: seen.map(|c| c.round().clamp(0.0, 255.0) as u8),
                    material: look.material,
                },
                None => {
                    let water = water_color(biome, (y - bottom) as f32);
                    Paint::flat([0, 1, 2].map(|k| seen[k] * 0.3 + water[k] * 0.7))
                }
            };
            let level = self.grid.sky(i, y + 1, j);
            let top = y as f32 + surface;
            self.push(
                face::UP,
                tile.0,
                tile.1,
                top,
                top,
                paint,
                flat_light(level),
                if textured_water.is_some() {
                    flag::WATER
                } else {
                    0
                },
            );
        }
        for dir in &DIRS[2..] {
            let neighbour = self.grid.state(i + dir.normal.0, y, j + dir.normal.2);
            if hides(Kind::Water, WATER_STILL, neighbour) || info(neighbour).kind == Kind::Water {
                continue;
            }
            let water = water_color(biome, 4.0).map(|c| c * WATER_SIDE_SHADE);
            let paint = match textured_water {
                Some(look) => Paint {
                    color: water.map(|c| c.round() as u8),
                    material: look.material,
                },
                None => Paint::flat(water),
            };
            let level = self
                .grid
                .sky(i + dir.normal.0, y, j + dir.normal.2)
                .max(self.grid.sky(i, y, j));
            let y = y as f32;
            let (a, b) = match dir.face {
                face::NORTH => (tile.0, tile.1),
                face::SOUTH => (tile.0, tile.1 + 1),
                face::WEST => (tile.1, tile.0),
                _ => (tile.1, tile.0 + 1),
            };
            self.push(
                dir.face,
                a,
                b,
                y,
                y + surface,
                paint,
                flat_light(level),
                if textured_water.is_some() {
                    flag::WATER
                } else {
                    0
                },
            );
        }
    }

    fn cross(&mut self, at: (i32, i32, i32), tile: (i32, i32), state: u16) {
        let (i, y, j) = at;
        let block = BlockState(state);
        let tables = render_tables();
        let render = tables.state(block);
        let (material, tint_kind) = if render.top_half {
            let below = BlockState(self.grid.state(i, y - 1, j));
            let (texture, tint_kind) = tables.double_plant_top(below);
            (
                self.palette
                    .map_or(NO_MATERIAL, |p| p.texture_material(texture)),
                tint_kind,
            )
        } else {
            match self.look(state, slot::UP) {
                Some(look) => (look.material, look.tint),
                None => (NO_MATERIAL, tint::NONE),
            }
        };
        let tinted = self.tints.color(tint_kind, i, y, j);
        let paint = if self.textured && material != NO_MATERIAL {
            Paint {
                color: tinted,
                material,
            }
        } else {
            Paint::flat(tinted.map(|c| f32::from(c) * 0.6))
        };
        let light = flat_light(self.grid.sky(i, y, j));
        let (low, high) = (y as f32, y as f32 + 1.0);
        for face in [face::CROSS_A, face::CROSS_B] {
            self.push(face, tile.0, tile.1, low, high, paint, light, flag::CUTOUT);
        }
    }
}

pub fn build_voxel_tile(
    source: &dyn SurfaceSource,
    palette: Option<&LodPalette>,
    key: &TileKey,
) -> Option<TileMesh> {
    let grid = build_grid(source, key)?;
    let origin = key.origin();
    let cell = key.cell();
    let textured = palette.is_some_and(|p| p.atlas().is_some());
    let mut mesher = Mesher {
        grid: &grid,
        tints: Tints {
            grid: &grid,
            colors: biome_colors::installed(),
        },
        palette,
        textured,
        quads: Vec::with_capacity((TILE_CELLS * TILE_CELLS * 4) as usize),
        min_y: f32::MAX,
        max_y: f32::MIN,
    };
    let layer = grid.layer();
    for tj in 0..TILE_CELLS {
        for ti in 0..TILE_CELLS {
            if !cell_included(&key.cuts, origin, cell, ti, tj) {
                continue;
            }
            let (i, j) = (ti + grid.margin, tj + grid.margin);
            let column = grid.column(i, j);
            for y in grid.low..=grid.high {
                let state = grid.states[(y - grid.low) as usize * layer + column];
                let kind = info(state).kind;
                let at = (i, y, j);
                match kind {
                    Kind::Air => {}
                    Kind::Water => mesher.water(at, (ti, tj)),
                    Kind::Cross if cell == 1 => mesher.cross(at, (ti, tj), state),
                    Kind::Cross => {}
                    _ => mesher.cube(at, (ti, tj), state, kind),
                }
            }
        }
    }
    let mut quads = mesher.quads;
    merge_runs(&mut quads);
    let (min_y, max_y) = if quads.is_empty() {
        (0.0, 0.0)
    } else {
        (mesher.min_y, mesher.max_y)
    };
    Some(TileMesh {
        quads,
        min_y,
        max_y,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lod_layout::Rect;
    use crate::lod_mesh::SurfaceSample;

    const GRASS: u16 = 2 << 4;
    const DIRT: u16 = 3 << 4;
    const LOG: u16 = 17 << 4;
    const LEAVES: u16 = 18 << 4;
    const TALL_GRASS: u16 = (31 << 4) | 1;
    const SAND: u16 = 12 << 4;

    type Shape = fn(i32, i32, i32) -> u16;

    #[test]
    fn build_to_reads_nothing_above_the_highest_row() {
        let reads = std::cell::Cell::new(0usize);
        let block = |_: usize, y: i32, _: usize| {
            reads.set(reads.get() + 1);
            if y <= 10 { STONE } else { AIR }
        };
        let bounded = VoxelChunk::build_to([1; 256], 15, block);
        let bounded_reads = reads.replace(0);
        let full = VoxelChunk::build([1; 256], block);
        let full_reads = reads.get();
        assert!(bounded_reads * 8 < full_reads);
        assert_eq!(bounded.get(3, 10, 4), full.get(3, 10, 4));
        assert_eq!(bounded.top(3, 4), full.top(3, 4));
    }

    struct World(Shape);

    impl SurfaceSource for World {
        fn sample(&self, _: i32, _: i32) -> SurfaceSample {
            SurfaceSample {
                height: 64,
                block: 2,
                data: 0,
                biome: 1,
                water_level: None,
                canopy: None,
            }
        }

        fn has_voxels(&self) -> bool {
            true
        }

        fn voxels(&self, cx: i32, cz: i32) -> Option<Arc<VoxelChunk>> {
            let shape = self.0;
            Some(Arc::new(VoxelChunk::build([1; 256], |lx, y, lz| {
                shape(cx * 16 + lx as i32, y, cz * 16 + lz as i32)
            })))
        }
    }

    fn ground(y: i32, top: i32) -> u16 {
        match y {
            _ if y > top => AIR,
            _ if y == top => GRASS,
            _ if y >= top - 3 => DIRT,
            _ => STONE,
        }
    }

    fn flat(_: i32, y: i32, _: i32) -> u16 {
        ground(y, 64)
    }

    fn key(ring: u8) -> TileKey {
        TileKey {
            ring,
            x: 2,
            z: -3,
            cuts: [None; 2],
            voxel: true,
        }
    }

    fn origin() -> (i32, i32) {
        key(0).origin()
    }

    fn tile(shape: Shape, ring: u8) -> TileMesh {
        build_voxel_tile(&World(shape), None, &key(ring)).expect("voxel tile")
    }

    fn faces(mesh: &TileMesh, face: u8) -> Vec<&LodQuad> {
        mesh.quads.iter().filter(|q| q.face() == face).collect()
    }

    fn sky(light: u8) -> u8 {
        light >> 2
    }

    fn ao(light: u8) -> u8 {
        light & 3
    }

    #[test]
    fn a_voxel_chunk_keeps_the_surface_and_a_few_blocks_below() {
        let chunk = VoxelChunk::build([4; 256], |_, y, _| ground(y, 64));
        assert_eq!(chunk.get(3, 64, 7), GRASS);
        assert_eq!(chunk.get(3, 63, 7), DIRT);
        assert_eq!(chunk.get(3, 65, 7), AIR);
        assert_eq!(chunk.get(3, 200, 7), AIR);
        assert_eq!(chunk.get(3, 10, 7), STONE);
        assert_eq!(chunk.top(3, 7), 64);
        assert!(chunk.floor(3, 7) <= 64 - FLOOR_DEPTH);
        assert!(chunk.floor(0, 7) <= chunk.floor(3, 7) - EDGE_DEPTH);
        assert_eq!(chunk.biome(3, 7), 4);
        assert!(chunk.bytes() < 16 * 1024, "{}", chunk.bytes());
    }

    #[test]
    fn caves_below_the_floor_are_filled_with_stone() {
        let chunk = VoxelChunk::build([1; 256], |_, y, _| match y {
            30..=40 => AIR,
            _ => ground(y, 64),
        });
        assert_eq!(chunk.get(5, 35, 5), STONE);
    }

    #[test]
    fn flat_ground_is_one_sunlit_top_per_row_without_walls() {
        let mesh = tile(flat, 0);
        let tops = faces(&mesh, face::UP);
        assert_eq!(tops.len(), TILE_CELLS as usize);
        for top in &tops {
            assert_eq!(i32::from(top.cell[2]), TILE_CELLS);
            assert_eq!(top.high(), 65.0);
            assert_eq!(top.light, [FULL_LIGHT; 4]);
        }
        assert_eq!(mesh.quads.len(), tops.len());
    }

    #[test]
    fn a_cliff_shows_grass_dirt_and_stone_layers_with_dark_inner_corners() {
        fn cliff(x: i32, y: i32, _: i32) -> u16 {
            let (ox, _) = key(0).origin();
            ground(y, if x < ox + 12 { 80 } else { 64 })
        }
        let mesh = tile(cliff, 0);
        let wall: Vec<_> = faces(&mesh, face::EAST)
            .into_iter()
            .filter(|q| q.cell[1] == 12)
            .collect();
        let heights: Vec<f32> = wall.iter().map(|q| q.low()).collect();
        for y in 65..=80 {
            assert!(heights.contains(&(y as f32)), "no wall block at {y}");
        }
        let color_at = |y: f32| {
            let q = wall.iter().find(|q| q.low() == y).unwrap();
            [q.color[0], q.color[1], q.color[2]]
        };
        assert_eq!(color_at(80.0), fallback_color(2, 0, 1));
        assert_eq!(color_at(78.0), fallback_color(3, 0, 1));
        assert_eq!(color_at(70.0), fallback_color(1, 0, 1));
        let foot: Vec<_> = faces(&mesh, face::UP)
            .into_iter()
            .filter(|q| q.cell[0] == 12 && q.high() == 65.0)
            .collect();
        assert!(!foot.is_empty());
        assert!(
            foot.iter()
                .all(|q| ao(q.light[0]) > 0 && ao(q.light[2]) > 0)
        );
        assert!(
            foot.iter()
                .all(|q| ao(q.light[1]) == 0 && ao(q.light[3]) == 0)
        );
    }

    #[test]
    fn ground_under_an_overhang_is_darker() {
        fn roof(x: i32, y: i32, z: i32) -> u16 {
            let (ox, oz) = key(0).origin();
            let under = (ox + 4..ox + 20).contains(&x) && (oz + 4..oz + 20).contains(&z);
            if under && (70..=71).contains(&y) {
                STONE
            } else {
                ground(y, 64)
            }
        }
        let mesh = tile(roof, 0);
        let shaded = faces(&mesh, face::UP)
            .into_iter()
            .find(|q| {
                q.high() == 65.0 && q.cell[1] == 12 && q.cell[0] <= 12 && q.cell[0] + q.cell[2] > 12
            })
            .expect("ground under the roof");
        assert!(sky(shaded.light[0]) < 60, "{:?}", shaded.light);
        assert!(sky(shaded.light[0]) > 0, "{:?}", shaded.light);
        let roof_top = faces(&mesh, face::UP)
            .into_iter()
            .find(|q| q.high() == 72.0)
            .expect("roof top");
        assert_eq!(sky(roof_top.light[0]), 60);
        assert!(!faces(&mesh, face::DOWN).is_empty());
    }

    #[test]
    fn tall_grass_is_two_crossed_cutout_quads() {
        fn meadow(x: i32, y: i32, z: i32) -> u16 {
            let (ox, oz) = key(0).origin();
            if (x, y, z) == (ox + 5, 65, oz + 7) {
                TALL_GRASS
            } else {
                ground(y, 64)
            }
        }
        let mesh = tile(meadow, 0);
        let crosses: Vec<_> = mesh
            .quads
            .iter()
            .filter(|q| q.face() >= face::CROSS_A)
            .collect();
        assert_eq!(crosses.len(), 2);
        for quad in crosses {
            assert_eq!(quad.cell[..3], [5, 7, 1]);
            assert_eq!(quad.flags() & flag::CUTOUT, flag::CUTOUT);
            assert_eq!((quad.low(), quad.high()), (65.0, 66.0));
        }
        let far = tile(meadow, 1);
        assert!(far.quads.iter().all(|q| q.face() < face::CROSS_A));
    }

    #[test]
    fn deep_water_looks_darker_than_shallow_water() {
        fn coast(x: i32, y: i32, _: i32) -> u16 {
            let (ox, _) = key(0).origin();
            let bed = if x < ox + 12 { 60 } else { 40 };
            match y {
                _ if y <= bed => SAND,
                _ if y <= 62 => WATER_STILL,
                _ => AIR,
            }
        }
        let mesh = tile(coast, 0);
        let brightness =
            |q: &LodQuad| u32::from(q.color[0]) + u32::from(q.color[1]) + u32::from(q.color[2]);
        let tops = faces(&mesh, face::UP);
        assert!(tops.iter().all(|q| q.high() == 62.0 + WATER_TOP));
        let shallow = tops.iter().find(|q| q.cell[0] < 12).unwrap();
        let deep = tops.iter().find(|q| q.cell[0] >= 12).unwrap();
        assert!(
            brightness(shallow) > brightness(deep) + 30,
            "{shallow:?} {deep:?}"
        );
        assert!(faces(&mesh, face::EAST).is_empty());
    }

    #[test]
    fn a_tree_keeps_its_trunk_and_layered_crown() {
        fn oak(x: i32, y: i32, z: i32) -> u16 {
            let (ox, oz) = key(0).origin();
            let (dx, dz) = (x - ox - 12, z - oz - 12);
            let ring = dx.abs().max(dz.abs());
            match y {
                65..=69 if (dx, dz) == (0, 0) => LOG,
                68..=69 if ring <= 2 => LEAVES,
                70..=71 if ring <= 1 => LEAVES,
                _ => ground(y, 64),
            }
        }
        let mesh = tile(oak, 0);
        let tops = faces(&mesh, face::UP);
        assert!(tops.iter().any(|q| q.high() == 70.0));
        assert!(tops.iter().any(|q| q.high() == 72.0));
        assert_eq!(mesh.max_y, 72.0);
        let trunk = faces(&mesh, face::NORTH)
            .into_iter()
            .filter(|q| q.cell[..2] == [12, 12] && q.high() <= 68.0)
            .count();
        assert_eq!(trunk, 3);
        let under_crown = faces(&mesh, face::DOWN)
            .into_iter()
            .filter(|q| q.high() == 68.0)
            .count();
        assert!(under_crown > 0);
    }

    #[test]
    fn two_block_cells_keep_whole_block_heights() {
        fn steps(x: i32, y: i32, _: i32) -> u16 {
            ground(y, 64 + x.div_euclid(16).rem_euclid(3))
        }
        let mesh = tile(steps, 1);
        let tops = faces(&mesh, face::UP);
        assert!(!tops.is_empty());
        assert!(tops.iter().all(|q| q.high().fract() == 0.0));
        assert!(tops.iter().all(|q| (65.0..=67.0).contains(&q.high())));
        let walls = faces(&mesh, face::WEST);
        assert!(walls.iter().all(|q| q.high() - q.low() == 1.0));
    }

    #[test]
    fn cut_cells_are_left_out_of_voxel_tiles() {
        let (ox, oz) = origin();
        let mut cut = key(0);
        cut.cuts[0] = Some(Rect {
            min_x: ox,
            min_z: oz,
            max_x: ox + TILE_CELLS / 2,
            max_z: oz + TILE_CELLS,
        });
        let mesh = build_voxel_tile(&World(flat), None, &cut).unwrap();
        let tops = faces(&mesh, face::UP);
        assert_eq!(tops.len(), TILE_CELLS as usize);
        assert!(tops.iter().all(|q| i32::from(q.cell[0]) == TILE_CELLS / 2));
        assert!(mesh.quads.iter().all(|q| q.face() == face::UP));
    }
}
