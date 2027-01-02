use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use bytemuck::{Pod, Zeroable};

use mako_assets::{BlockAtlas, Image, UvRect};
use mako_world::BlockState;
use mako_world::blocks::{Face, render_tables, tint};

use crate::biome_colors::{self, Kind};
use crate::lod_layout::{Rect, TILE_CELLS, TileKey};
use crate::lod_voxel::{self, VoxelChunk};

const HEIGHT_BIAS: f32 = 64.0;
const HEIGHT_SCALE: f32 = 16.0;
pub(crate) const WATER_TOP: f32 = 0.875;
const WATER_DEEP: f32 = 12.0;
const SKIRT_MAX: f32 = 96.0;
const WATER_SHALLOW: [f32; 3] = [58.0, 104.0, 218.0];
const WATER_DEEP_COLOR: [f32; 3] = [22.0, 44.0, 120.0];
const TEXTURED_CELL: i32 = 2;
const BANDS: usize = 6;
const GRID: i32 = TILE_CELLS + 2;
const SNOW_LAYER: u16 = 78;
const OAK_LOG: (u16, u8) = (17, 0);
const PALETTE_STATES: usize = 256 << 4;
const HOLE_SHADE: f32 = 0.3;

pub const NO_MATERIAL: u16 = u16::MAX;
/// The GPU quad has 12 bits for the material; the last value means none.
pub(crate) const MATERIAL_LIMIT: u16 = 0xfff;
pub const FULL_LIGHT: u8 = 60 << 2;

pub mod flag {
    pub const WATER: u8 = 1;
    pub const CUTOUT: u8 = 2;
    pub const ROTATION_SHIFT: u8 = 2;
}

pub mod face {
    pub const UP: u8 = 0;
    pub const DOWN: u8 = 1;
    pub const NORTH: u8 = 2;
    pub const SOUTH: u8 = 3;
    pub const WEST: u8 = 4;
    pub const EAST: u8 = 5;
    pub const CROSS_A: u8 = 6;
    pub const CROSS_B: u8 = 7;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceSample {
    pub height: i32,
    pub block: u16,
    pub data: u8,
    pub biome: u8,
    pub water_level: Option<i32>,
    pub canopy: Option<Canopy>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Canopy {
    pub top: i32,
    pub bottom: i32,
    pub block: u16,
    pub data: u8,
    pub trunk: Option<(u16, u8)>,
    pub snowy: bool,
}

pub trait SurfaceSource: Send + Sync {
    fn sample(&self, x: i32, z: i32) -> SurfaceSample;

    fn sample_area(&self, x: i32, z: i32, _footprint: i32) -> SurfaceSample {
        self.sample(x, z)
    }

    fn has_voxels(&self) -> bool {
        false
    }

    fn voxels(&self, _cx: i32, _cz: i32) -> Option<Arc<VoxelChunk>> {
        None
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Pod, Zeroable)]
pub struct LodQuad {
    pub cell: [u8; 4],
    pub y: [u16; 2],
    pub color: [u8; 4],
    pub material: [u16; 2],
    pub light: [u8; 4],
}

impl LodQuad {
    pub fn face(&self) -> u8 {
        self.cell[3]
    }

    pub fn low(&self) -> f32 {
        unpack_height(self.y[0])
    }

    pub fn high(&self) -> f32 {
        unpack_height(self.y[1])
    }

    pub fn flags(&self) -> u8 {
        self.color[3]
    }
}

#[derive(Debug)]
pub struct TileMesh {
    pub quads: Vec<LodQuad>,
    pub min_y: f32,
    pub max_y: f32,
}

pub fn skirt_drop(ring: u8) -> f32 {
    (f32::from(1u16 << ring.min(15)) * 2.0 + 4.0).min(SKIRT_MAX)
}

fn cell_rect(origin: (i32, i32), cell: i32, i: i32, j: i32) -> Rect {
    let min_x = origin.0 + i * cell;
    let min_z = origin.1 + j * cell;
    Rect {
        min_x,
        min_z,
        max_x: min_x + cell,
        max_z: min_z + cell,
    }
}

pub(crate) fn cell_included(
    cuts: &[Option<Rect>],
    origin: (i32, i32),
    cell: i32,
    i: i32,
    j: i32,
) -> bool {
    let rect = cell_rect(origin, cell, i, j);
    !cuts.iter().flatten().any(|cut| cut.contains_rect(&rect))
}

pub fn included_cells(key: &TileKey) -> u32 {
    let cell = key.cell();
    let tile = key.rect();
    let cut_cells = key
        .cuts
        .iter()
        .flatten()
        .map(|cut| {
            let span = |low: i32, high: i32, cut_low: i32, cut_high: i32| {
                let first = (cut_low.max(low) - low + cell - 1).div_euclid(cell);
                let last = (cut_high.min(high) - low).div_euclid(cell);
                (last - first).max(0)
            };
            span(tile.min_x, tile.max_x, cut.min_x, cut.max_x)
                * span(tile.min_z, tile.max_z, cut.min_z, cut.max_z)
        })
        .max()
        .unwrap_or(0);
    (TILE_CELLS * TILE_CELLS - cut_cells).max(0) as u32
}

fn subsamples(cell: i32) -> i32 {
    match cell {
        1 => 1,
        2 | 4 => 2,
        8 => 3,
        _ => 4,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FaceLook {
    pub(crate) material: u16,
    pub(crate) tint: u8,
    base: [u8; 3],
    base_cover: u8,
    base_tinted: bool,
    overlay: Option<([u8; 3], u8)>,
}

pub(crate) mod slot {
    pub const UP: usize = 0;
    pub const SIDE: usize = 1;
    pub const DOWN: usize = 2;
}

/// Made at renderer start, but the colours are only worked out when far terrain first needs them.
#[derive(Debug, Clone)]
pub struct LodPalette {
    source: BlockAtlas,
    looks: OnceLock<Looks>,
}

#[derive(Debug, Clone)]
struct Looks {
    blocks: Vec<Option<[FaceLook; 3]>>,
    textures: Vec<u16>,
    materials: Vec<[[f32; 4]; 3]>,
}

type MaterialKey = (String, String, bool);

fn material_for(
    atlas: &BlockAtlas,
    materials: &mut Vec<[[f32; 4]; 3]>,
    ids: &mut HashMap<MaterialKey, u16>,
    base_name: &str,
    overlay_name: Option<&str>,
    base_tinted: bool,
) -> u16 {
    let base_rect = atlas.tiles.get(base_name).copied();
    let overlay_rect = overlay_name.and_then(|name| atlas.tiles.get(name).copied());
    let key = (
        base_name.to_owned(),
        overlay_name.unwrap_or("").to_owned(),
        base_tinted,
    );
    match base_rect {
        Some(rect) if materials.len() < usize::from(MATERIAL_LIMIT) => {
            *ids.entry(key).or_insert_with(|| {
                materials.push([
                    rect_array(rect),
                    overlay_rect.map_or([0.0; 4], rect_array),
                    [
                        f32::from(u8::from(base_tinted)),
                        f32::from(u8::from(overlay_rect.is_some())),
                        0.0,
                        0.0,
                    ],
                ]);
                (materials.len() - 1) as u16
            })
        }
        _ => NO_MATERIAL,
    }
}

impl Looks {
    fn new(atlas: &BlockAtlas) -> Self {
        let tables = render_tables();
        let mut stats: HashMap<&str, Option<([u8; 3], f32)>> = HashMap::new();
        let mut materials: Vec<[[f32; 4]; 3]> = Vec::new();
        let mut material_ids: HashMap<MaterialKey, u16> = HashMap::new();
        let blocks = (0..PALETTE_STATES)
            .map(|index| {
                let state = BlockState(index as u16);
                if state.is_air() {
                    return None;
                }
                let render = tables.state(state);
                let mut look = |face: Face| -> Option<FaceLook> {
                    let f = face.index();
                    let base_name = tables.texture_name(render.tex[f]);
                    let overlay_name =
                        (render.overlay[f] != 0).then(|| tables.texture_name(render.overlay[f]));
                    let (base, base_cover) = (*stats
                        .entry(base_name)
                        .or_insert_with(|| texture_stats(atlas, base_name)))?;
                    let overlay = overlay_name.and_then(|name| {
                        (*stats
                            .entry(name)
                            .or_insert_with(|| texture_stats(atlas, name)))
                        .map(|(rgb, cover)| (rgb, (cover * 255.0) as u8))
                    });
                    let tint = render.tint[f];
                    let base_tinted = overlay_name.is_none() && tint != tint::NONE;
                    let material = material_for(
                        atlas,
                        &mut materials,
                        &mut material_ids,
                        base_name,
                        overlay_name,
                        base_tinted,
                    );
                    Some(FaceLook {
                        material,
                        tint,
                        base,
                        base_cover: (base_cover * 255.0) as u8,
                        base_tinted,
                        overlay,
                    })
                };
                Some([look(Face::Up)?, look(Face::North)?, look(Face::Down)?])
            })
            .collect();
        let textures = tables
            .texture_names()
            .iter()
            .map(|name| material_for(atlas, &mut materials, &mut material_ids, name, None, true))
            .collect();
        Self {
            blocks,
            textures,
            materials,
        }
    }
}

/// The far terrain holds the atlas in one piece, and needs no finer one than this.
const LOD_ATLAS_SIDE: u32 = 4096;

impl LodPalette {
    pub fn from_atlas(atlas: &BlockAtlas) -> Self {
        Self {
            source: crate::block_texture::flattened(atlas, LOD_ATLAS_SIDE),
            looks: OnceLock::new(),
        }
    }

    fn looks(&self) -> &Looks {
        self.looks.get_or_init(|| Looks::new(&self.source))
    }

    fn look(&self, block: u16, data: u8, side: bool) -> Option<FaceLook> {
        self.face_look(
            BlockState::new(block, data),
            if side { slot::SIDE } else { slot::UP },
        )
    }

    pub(crate) fn face_look(&self, state: BlockState, slot: usize) -> Option<FaceLook> {
        self.looks()
            .blocks
            .get(usize::from(state.0))
            .copied()
            .flatten()
            .and_then(|looks| looks.get(slot).copied())
    }

    pub(crate) fn texture_material(&self, texture: u16) -> u16 {
        self.looks()
            .textures
            .get(usize::from(texture))
            .copied()
            .unwrap_or(NO_MATERIAL)
    }

    pub fn materials(&self) -> &[[[f32; 4]; 3]] {
        &self.looks().materials
    }

    pub fn atlas(&self) -> Option<&Image> {
        Some(&self.source.image)
    }
}

fn rect_array(rect: UvRect) -> [f32; 4] {
    [rect.u0, rect.v0, rect.u1, rect.v1]
}

fn texture_stats(atlas: &BlockAtlas, name: &str) -> Option<([u8; 3], f32)> {
    let rect = atlas.tiles.get(name)?;
    let image = &atlas.image;
    let (width, height) = (image.width as f32, image.height as f32);
    let x0 = (rect.u0 * width).round().max(0.0) as u32;
    let y0 = (rect.v0 * height).round().max(0.0) as u32;
    let x1 = ((rect.u1 * width).round().max(0.0) as u32).min(image.width);
    let y1 = ((rect.v1 * height).round().max(0.0) as u32).min(image.height);
    let mut sum = [0u64; 3];
    let mut count = 0u64;
    let mut holes = 0u64;
    for y in y0..y1 {
        for x in x0..x1 {
            let at = ((y * image.width + x) * 4) as usize;
            let Some(pixel) = image.rgba.get(at..at + 4) else {
                continue;
            };
            if pixel[3] < 128 {
                holes += 1;
                continue;
            }
            for (total, value) in sum.iter_mut().zip(pixel) {
                *total += u64::from(*value);
            }
            count += 1;
        }
    }
    let cover = count as f32 / (count + holes).max(1) as f32;
    (count > 0).then(|| (sum.map(|total| (total / count) as u8), cover))
}

pub(crate) fn tint_color(kind: u8, biome: u8) -> [u8; 3] {
    let biome_kind = match kind {
        tint::NONE => return [255; 3],
        tint::GRASS => Kind::Grass,
        tint::FOLIAGE => Kind::Foliage,
        tint::WATER => Kind::Water,
        _ => return tint::color(kind),
    };
    biome_colors::installed().map_or(tint::color(kind), |c| c.color(biome_kind, biome))
}

fn multiply(a: [u8; 3], b: [u8; 3]) -> [f32; 3] {
    [0, 1, 2].map(|k| f32::from(a[k]) * f32::from(b[k]) / 255.0)
}

fn flat_look(look: &FaceLook, biome: u8) -> [f32; 3] {
    flat_look_tinted(look, tint_color(look.tint, biome))
}

pub(crate) fn flat_look_tinted(look: &FaceLook, tinted: [u8; 3]) -> [f32; 3] {
    let opaque = f32::from(look.base_cover) / 255.0;
    let shade = opaque + (1.0 - opaque) * HOLE_SHADE;
    let base = if look.base_tinted {
        multiply(look.base, tinted)
    } else {
        look.base.map(f32::from)
    }
    .map(|c| c * shade);
    match look.overlay {
        Some((overlay, cover)) => {
            let cover = f32::from(cover) / 255.0;
            let overlay = multiply(overlay, tinted);
            [0, 1, 2].map(|k| base[k] * (1.0 - cover) + overlay[k] * cover)
        }
        None => base,
    }
}

pub fn fallback_color(block: u16, data: u8, biome: u8) -> [u8; 3] {
    let colors = biome_colors::installed();
    match block {
        1 => [125, 125, 125],
        2 => colors.map_or([121, 192, 90], |c| c.color(Kind::Grass, biome)),
        3 if data == 2 => [91, 63, 24],
        3 => [134, 96, 67],
        4 | 48 => [122, 122, 122],
        5 => [157, 128, 79],
        7 => [85, 85, 85],
        10 | 11 => [207, 92, 15],
        12 if data == 1 => [169, 88, 33],
        12 => [219, 207, 163],
        13 => [131, 127, 126],
        14..=16 | 21 | 56 | 73 | 74 => [125, 125, 125],
        17 | 162 => [102, 81, 50],
        18 | 161 => colors.map_or([71, 133, 40], |c| c.color(Kind::Foliage, biome)),
        24 | 179 => [216, 203, 155],
        78 | 80 => [250, 250, 252],
        79 | 174 => [145, 183, 253],
        82 => [160, 166, 179],
        87 => [111, 54, 53],
        110 => [111, 99, 105],
        172 => [152, 94, 67],
        159 => [209, 177, 161],
        _ => [128, 128, 128],
    }
}

pub(crate) fn water_color(biome: u8, depth: f32) -> [f32; 3] {
    let tint = biome_colors::installed().map_or([255; 3], |c| c.color(Kind::Water, biome));
    let shallow = [
        WATER_SHALLOW[0] * f32::from(tint[0]) / 255.0,
        WATER_SHALLOW[1] * f32::from(tint[1]) / 255.0,
        WATER_SHALLOW[2] * f32::from(tint[2]) / 255.0,
    ];
    let t = (depth / WATER_DEEP).clamp(0.0, 1.0);
    [
        shallow[0] + (WATER_DEEP_COLOR[0] - shallow[0]) * t,
        shallow[1] + (WATER_DEEP_COLOR[1] - shallow[1]) * t,
        shallow[2] + (WATER_DEEP_COLOR[2] - shallow[2]) * t,
    ]
}

fn filler(block: u16, data: u8) -> (u16, u8) {
    match block {
        2 | 3 | 78 | 80 | 110 => (3, 0),
        _ => (block, data),
    }
}

fn deep(block: u16, data: u8) -> (u16, u8) {
    match block {
        12 if data == 1 => (179, 0),
        12 | 24 => (24, 0),
        159 | 172 | 179 | 79 | 174 => (block, data),
        _ => (1, 0),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Paint {
    pub(crate) color: [u8; 3],
    pub(crate) material: u16,
}

impl Paint {
    pub(crate) fn flat(color: [f32; 3]) -> Self {
        Self {
            color: color.map(|c| c.round().clamp(0.0, 255.0) as u8),
            material: NO_MATERIAL,
        }
    }
}

struct Painter<'a> {
    palette: Option<&'a LodPalette>,
    textured: bool,
}

impl Painter<'_> {
    fn flat(&self, block: u16, data: u8, side: bool, biome: u8) -> [f32; 3] {
        match self.palette.and_then(|p| p.look(block, data, side)) {
            Some(look) => flat_look(&look, biome),
            None => fallback_color(block, data, biome).map(f32::from),
        }
    }

    fn paint(&self, (block, data): (u16, u8), side: bool, biome: u8) -> Paint {
        let look = self.palette.and_then(|p| p.look(block, data, side));
        match look {
            Some(look) if self.textured && look.material != NO_MATERIAL => Paint {
                color: tint_color(look.tint, biome),
                material: look.material,
            },
            _ => Paint::flat(self.flat(block, data, side, biome)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Solid {
    low: f32,
    high: f32,
    top: Paint,
    bottom: Paint,
    bands: [(f32, Paint); BANDS],
    band_count: usize,
}

impl Solid {
    fn new(low: f32, high: f32, top: Paint, bottom: Paint) -> Self {
        Self {
            low,
            high,
            top,
            bottom,
            bands: [(f32::NEG_INFINITY, top); BANDS],
            band_count: 0,
        }
    }

    fn band(&mut self, lower: f32, paint: Paint) {
        if self.band_count < BANDS {
            self.bands[self.band_count] = (lower, paint);
            self.band_count += 1;
        } else if let Some(last) = self.bands.last_mut() {
            last.0 = lower;
        }
    }

    fn bands(&self) -> &[(f32, Paint)] {
        &self.bands[..self.band_count]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Column {
    ground: Solid,
    crown: Option<Solid>,
}

fn average(colors: impl Iterator<Item = [f32; 3]>) -> [f32; 3] {
    let mut sum = [0.0f32; 3];
    let mut count = 0.0f32;
    for color in colors {
        for (total, value) in sum.iter_mut().zip(color) {
            *total += value;
        }
        count += 1.0;
    }
    sum.map(|value| value / count.max(1.0))
}

fn closest<'a, T>(
    items: impl Iterator<Item = &'a T>,
    target: f32,
    value: impl Fn(&T) -> f32,
) -> Option<&'a T> {
    items.min_by(|a, b| {
        (value(a) - target)
            .abs()
            .total_cmp(&(value(b) - target).abs())
    })
}

fn ground_bands(solid: &mut Solid, sample: &SurfaceSample, cell: i32, painter: &Painter<'_>) {
    let surface = (sample.block, sample.data);
    let side = painter.paint(surface, true, sample.biome);
    let deep = painter.paint(deep(sample.block, sample.data), true, sample.biome);
    let top = solid.high;
    if cell <= TEXTURED_CELL {
        solid.band(top - 1.0, side);
        solid.band(
            top - 4.0,
            painter.paint(filler(sample.block, sample.data), true, sample.biome),
        );
    } else {
        solid.band(top - 4.0, side);
    }
    solid.band(f32::NEG_INFINITY, deep);
}

#[derive(Default)]
struct ColumnScratch {
    group: Vec<usize>,
    crowns: Vec<(usize, Canopy)>,
}

#[cfg(test)]
fn build_column(samples: &[SurfaceSample], cell: i32, painter: &Painter<'_>) -> Option<Column> {
    build_column_with(samples, cell, painter, &mut ColumnScratch::default())
}

fn build_column_with(
    samples: &[SurfaceSample],
    cell: i32,
    painter: &Painter<'_>,
    scratch: &mut ColumnScratch,
) -> Option<Column> {
    let n = samples.len();
    let wet = samples.iter().filter(|s| s.water_level.is_some()).count();
    let water = wet * 2 > n;
    scratch.group.clear();
    scratch.group.extend(
        samples
            .iter()
            .enumerate()
            .filter(|(_, s)| s.water_level.is_some() == water)
            .map(|(i, _)| i),
    );
    let group = &scratch.group;
    let count = group.len().max(1) as f32;
    let mut ground = if water {
        let level = group
            .iter()
            .filter_map(|&i| samples[i].water_level)
            .map(|level| level as f32)
            .sum::<f32>()
            / count;
        let paint = Paint::flat(average(group.iter().map(|&i| {
            let s = &samples[i];
            let level = s.water_level.unwrap_or(s.height);
            water_color(s.biome, (level - s.height) as f32)
        })));
        let mut solid = Solid::new(f32::NEG_INFINITY, level.round() + WATER_TOP, paint, paint);
        solid.band(f32::NEG_INFINITY, paint);
        solid
    } else {
        let mean = group.iter().map(|&i| samples[i].height as f32).sum::<f32>() / count;
        let rep_idx = *closest(group.iter(), mean, |&i| samples[i].height as f32)?;
        let rep = &samples[rep_idx];
        let top = if painter.textured {
            painter.paint((rep.block, rep.data), false, rep.biome)
        } else {
            Paint::flat(average(group.iter().map(|&i| {
                let s = &samples[i];
                painter.flat(s.block, s.data, false, s.biome)
            })))
        };
        let mut solid = Solid::new(f32::NEG_INFINITY, mean.round() + 1.0, top, top);
        ground_bands(&mut solid, rep, cell, painter);
        solid
    };
    scratch.crowns.clear();
    scratch
        .crowns
        .extend(samples.iter().enumerate().filter_map(|(i, s)| {
            s.canopy
                .filter(|c| c.top > s.water_level.unwrap_or(s.height))
                .map(|c| (i, c))
        }));
    let crowns = &scratch.crowns;
    if crowns.is_empty() || crowns.len() * 2 < n {
        return Some(Column {
            ground,
            crown: None,
        });
    }
    let k = crowns.len() as f32;
    let mean_top = crowns.iter().map(|(_, c)| c.top as f32).sum::<f32>() / k;
    let mean_bottom = crowns.iter().map(|(_, c)| c.bottom as f32).sum::<f32>() / k;
    let &(sample_idx, canopy) = closest(crowns.iter(), mean_top, |(_, c)| c.top as f32)?;
    let sample = &samples[sample_idx];
    let high = (mean_top.round() + 1.0).max(ground.high + 1.0);
    let low = mean_bottom.round().min(high - 1.0);
    let leaves = (canopy.block, canopy.data);
    let side = painter.paint(leaves, true, sample.biome);
    let top_block = |c: &Canopy| {
        if c.snowy {
            (SNOW_LAYER, 0)
        } else {
            (c.block, c.data)
        }
    };
    let top = if painter.textured {
        painter.paint(top_block(&canopy), false, sample.biome)
    } else {
        Paint::flat(average(crowns.iter().map(|&(i, ref c)| {
            let (block, data) = top_block(c);
            painter.flat(block, data, false, samples[i].biome)
        })))
    };
    let trunk = if cell == 1 {
        canopy.trunk
    } else {
        Some(canopy.trunk.unwrap_or(OAK_LOG))
    };
    if trunk.is_none() && low > ground.high {
        let mut crown = Solid::new(low, high, top, side);
        crown.band(f32::NEG_INFINITY, side);
        return Some(Column {
            ground,
            crown: Some(crown),
        });
    }
    let mut merged = Solid::new(f32::NEG_INFINITY, high, top, top);
    merged.band(low.max(ground.high), side);
    if let Some(log) = trunk
        && low > ground.high
    {
        merged.band(ground.high, painter.paint(log, true, sample.biome));
    }
    for &(lower, paint) in ground.bands() {
        merged.band(lower, paint);
    }
    ground = merged;
    Some(Column {
        ground,
        crown: None,
    })
}

pub(crate) fn pack_height(y: f32) -> u16 {
    ((y + HEIGHT_BIAS) * HEIGHT_SCALE)
        .round()
        .clamp(0.0, f32::from(u16::MAX)) as u16
}

pub fn unpack_height(packed: u16) -> f32 {
    f32::from(packed) / HEIGHT_SCALE - HEIGHT_BIAS
}

#[derive(Debug, Clone, Copy)]
struct Spans {
    spans: [(f32, f32); 4],
    count: usize,
}

impl Spans {
    fn new(low: f32, high: f32) -> Self {
        let mut spans = Self {
            spans: [(0.0, 0.0); 4],
            count: 0,
        };
        if high > low {
            spans.spans[0] = (low, high);
            spans.count = 1;
        }
        spans
    }

    fn cut(&mut self, low: f32, high: f32) {
        let mut out = [(0.0, 0.0); 4];
        let mut count = 0;
        for &(start, end) in &self.spans[..self.count] {
            if high <= start || low >= end {
                out[count] = (start, end);
                count += 1;
                continue;
            }
            if low > start && count < out.len() {
                out[count] = (start, low);
                count += 1;
            }
            if high < end && count < out.len() {
                out[count] = (high, end);
                count += 1;
            }
        }
        self.spans = out;
        self.count = count;
    }

    fn iter(&self) -> impl Iterator<Item = (f32, f32)> + '_ {
        self.spans[..self.count].iter().copied()
    }
}

struct Emitter {
    quads: Vec<LodQuad>,
    min_y: f32,
    max_y: f32,
}

impl Emitter {
    fn push(&mut self, face: u8, a: i32, b: i32, low: f32, high: f32, paint: Paint) {
        let (low_packed, high_packed) = (pack_height(low), pack_height(high));
        if face != face::UP && face != face::DOWN && high_packed <= low_packed {
            return;
        }
        self.min_y = self.min_y.min(low);
        self.max_y = self.max_y.max(high);
        self.quads.push(LodQuad {
            cell: [a as u8, b as u8, 1, face],
            y: [low_packed, high_packed],
            color: [paint.color[0], paint.color[1], paint.color[2], 0],
            material: [paint.material, 0],
            light: [FULL_LIGHT; 4],
        });
    }

    fn side(&mut self, face: u8, a: i32, b: i32, solid: &Solid, spans: &Spans) {
        for (start, end) in spans.iter() {
            let mut upper = solid.high;
            for &(lower, paint) in solid.bands() {
                let (from, to) = (start.max(lower), end.min(upper));
                if to > from {
                    self.push(face, a, b, from, to, paint);
                }
                upper = lower;
                if upper <= start {
                    break;
                }
            }
        }
    }
}

fn uniform_along_run(light: [u8; 4]) -> bool {
    light[0] == light[1] && light[2] == light[3]
}

pub(crate) fn merge_runs(quads: &mut Vec<LodQuad>) {
    quads.sort_unstable_by_key(|q| {
        (
            q.cell[3], q.cell[1], q.y, q.material, q.color, q.light, q.cell[0],
        )
    });
    if quads.is_empty() {
        return;
    }
    let mut write = 0usize;
    for read in 1..quads.len() {
        let quad = quads[read];
        let last = &mut quads[write];
        if quad.cell[3] < face::CROSS_A
            && last.cell[3] == quad.cell[3]
            && last.cell[1] == quad.cell[1]
            && last.y == quad.y
            && last.material == quad.material
            && last.color == quad.color
            && last.light == quad.light
            && uniform_along_run(quad.light)
            && u16::from(last.cell[0]) + u16::from(last.cell[2]) == u16::from(quad.cell[0])
        {
            last.cell[2] += quad.cell[2];
        } else {
            write += 1;
            quads[write] = quad;
        }
    }
    quads.truncate(write + 1);
}

fn grid_index(i: i32, j: i32) -> usize {
    ((j + 1) * GRID + (i + 1)) as usize
}

pub fn build_tile(
    source: &dyn SurfaceSource,
    palette: Option<&LodPalette>,
    key: &TileKey,
) -> TileMesh {
    let cell = key.cell();
    if key.voxel
        && source.has_voxels()
        && let Some(mesh) = lod_voxel::build_voxel_tile(source, palette, key)
    {
        return mesh;
    }
    let origin = key.origin();
    let n = subsamples(cell);
    let footprint = (cell / n).max(1);
    let painter = Painter {
        palette,
        textured: cell <= TEXTURED_CELL && palette.is_some_and(|p| p.atlas().is_some()),
    };
    let inside = |i: i32, j: i32| (0..TILE_CELLS).contains(&i) && (0..TILE_CELLS).contains(&j);
    let mut included = vec![false; (GRID * GRID) as usize];
    for j in 0..TILE_CELLS {
        for i in 0..TILE_CELLS {
            included[grid_index(i, j)] = cell_included(&key.cuts, origin, cell, i, j);
        }
    }
    let is_included = |i: i32, j: i32| inside(i, j) && included[grid_index(i, j)];
    let mut columns: Vec<Option<Column>> = vec![None; (GRID * GRID) as usize];
    let mut samples = Vec::with_capacity((n * n) as usize);
    let mut col_scratch = ColumnScratch {
        group: Vec::with_capacity((n * n) as usize),
        crowns: Vec::with_capacity((n * n) as usize),
    };
    for j in -1..=TILE_CELLS {
        for i in -1..=TILE_CELLS {
            let needed = is_included(i, j)
                || is_included(i - 1, j)
                || is_included(i + 1, j)
                || is_included(i, j - 1)
                || is_included(i, j + 1);
            if !needed {
                continue;
            }
            samples.clear();
            let (x, z) = (origin.0 + i * cell, origin.1 + j * cell);
            for sz in 0..n {
                for sx in 0..n {
                    let offset = |k: i32| (2 * k + 1) * cell / (2 * n);
                    samples.push(source.sample_area(x + offset(sx), z + offset(sz), footprint));
                }
            }
            columns[grid_index(i, j)] =
                build_column_with(&samples, cell, &painter, &mut col_scratch);
        }
    }
    let skirt = skirt_drop(key.ring);
    let mut emitter = Emitter {
        quads: Vec::with_capacity((TILE_CELLS * TILE_CELLS * 3) as usize),
        min_y: f32::MAX,
        max_y: f32::MIN,
    };
    for j in 0..TILE_CELLS {
        for i in 0..TILE_CELLS {
            if !is_included(i, j) {
                continue;
            }
            let Some(column) = columns[grid_index(i, j)] else {
                continue;
            };
            for solid in std::iter::once(column.ground).chain(column.crown) {
                emitter.push(face::UP, i, j, solid.high, solid.high, solid.top);
                if solid.low.is_finite() {
                    emitter.push(face::DOWN, i, j, solid.low, solid.low, solid.bottom);
                }
                for (side, di, dj, a, b) in [
                    (face::NORTH, 0, -1, i, j),
                    (face::SOUTH, 0, 1, i, j + 1),
                    (face::WEST, -1, 0, j, i),
                    (face::EAST, 1, 0, j, i + 1),
                ] {
                    let (ni, nj) = (i + di, j + dj);
                    let neighbour = columns[grid_index(ni, nj)];
                    let low = if solid.low.is_finite() {
                        solid.low
                    } else {
                        neighbour
                            .map_or(solid.high, |n| n.ground.high)
                            .min(solid.high)
                            - skirt
                    };
                    let mut spans = Spans::new(low, solid.high);
                    if let Some(neighbour) = neighbour {
                        if is_included(ni, nj) {
                            spans.cut(f32::NEG_INFINITY, neighbour.ground.high);
                            if let Some(crown) = neighbour.crown {
                                spans.cut(crown.low, crown.high);
                            }
                        } else {
                            spans.cut(f32::NEG_INFINITY, neighbour.ground.high - skirt);
                        }
                    }
                    emitter.side(side, a, b, &solid, &spans);
                }
            }
        }
    }
    let mut quads = emitter.quads;
    merge_runs(&mut quads);
    let (min_y, max_y) = if quads.is_empty() {
        (0.0, 0.0)
    } else {
        (emitter.min_y, emitter.max_y)
    };
    TileMesh {
        quads,
        min_y,
        max_y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Flat(i32);

    impl SurfaceSource for Flat {
        fn sample(&self, _: i32, _: i32) -> SurfaceSample {
            SurfaceSample {
                height: self.0,
                block: 2,
                data: 0,
                biome: 1,
                water_level: None,
                canopy: None,
            }
        }
    }

    struct Steps;

    impl SurfaceSource for Steps {
        fn sample(&self, x: i32, _: i32) -> SurfaceSample {
            SurfaceSample {
                height: 60 + x.div_euclid(4),
                block: 1,
                data: 0,
                biome: 1,
                water_level: None,
                canopy: None,
            }
        }
    }

    fn key(ring: u8, cut: Option<Rect>) -> TileKey {
        TileKey {
            ring,
            x: 3,
            z: -2,
            cuts: [cut, None],
            voxel: false,
        }
    }

    fn tops(mesh: &TileMesh) -> Vec<&LodQuad> {
        mesh.quads.iter().filter(|q| q.face() == face::UP).collect()
    }

    #[test]
    fn heights_survive_the_packing() {
        for y in [-10.0, 0.0, 62.875, 255.9, 350.0, 1900.0] {
            assert!((unpack_height(pack_height(y)) - y).abs() <= 1.0 / HEIGHT_SCALE);
        }
    }

    #[test]
    fn a_flat_tile_is_one_flat_top_per_row_and_hidden_skirts() {
        let mesh = build_tile(&Flat(70), None, &key(0, None));
        let tops = tops(&mesh);
        assert_eq!(tops.len(), TILE_CELLS as usize);
        assert!(tops.iter().all(|q| q.cell[2] as i32 == TILE_CELLS));
        assert!(tops.iter().all(|q| (q.high() - 71.0).abs() < 1e-3));
        for quad in mesh.quads.iter().filter(|q| q.face() != face::UP) {
            assert!(quad.high() <= 71.0 + 1e-3 && quad.low() < 71.0, "{quad:?}");
            let border = match quad.face() {
                face::NORTH | face::WEST => quad.cell[1] == 0,
                _ => i32::from(quad.cell[1]) == TILE_CELLS,
            };
            assert!(border, "inner wall on flat ground: {quad:?}");
        }
        assert!((mesh.max_y - 71.0).abs() < 1e-3);
        assert!(mesh.min_y <= 71.0 - skirt_drop(0) + 1e-3);
    }

    #[test]
    fn terrain_is_built_from_flat_tops_and_vertical_walls() {
        let mesh = build_tile(&Steps, None, &key(0, None));
        let (ox, _) = key(0, None).origin();
        for quad in tops(&mesh) {
            let x = ox + i32::from(quad.cell[0]);
            assert_eq!(quad.high(), (60 + x.div_euclid(4) + 1) as f32, "{quad:?}");
            assert_eq!(quad.low(), quad.high());
        }
        let inner_walls: Vec<_> = mesh
            .quads
            .iter()
            .filter(|q| q.face() == face::WEST && q.cell[1] > 0)
            .collect();
        assert_eq!(inner_walls.len(), (TILE_CELLS / 4 - 1) as usize);
        for wall in inner_walls {
            assert!((wall.high() - wall.low() - 1.0).abs() < 1e-3, "{wall:?}");
            assert_eq!(i32::from(wall.cell[2]), TILE_CELLS);
        }
        assert!(
            mesh.quads
                .iter()
                .all(|q| q.face() != face::EAST || i32::from(q.cell[1]) == TILE_CELLS)
        );
    }

    #[test]
    fn a_cliff_shows_the_surface_then_filler_then_stone() {
        struct Cliff;
        impl SurfaceSource for Cliff {
            fn sample(&self, x: i32, _: i32) -> SurfaceSample {
                SurfaceSample {
                    height: if x.rem_euclid(24) < 12 { 90 } else { 70 },
                    block: 2,
                    data: 0,
                    biome: 1,
                    water_level: None,
                    canopy: None,
                }
            }
        }
        let mesh = build_tile(&Cliff, None, &key(0, None));
        let wall: Vec<_> = mesh
            .quads
            .iter()
            .filter(|q| q.face() == face::EAST && q.cell[1] == 12)
            .collect();
        let colors: Vec<[u8; 3]> = {
            let mut sorted = wall.clone();
            sorted.sort_by(|a, b| b.high().total_cmp(&a.high()));
            sorted
                .iter()
                .map(|q| [q.color[0], q.color[1], q.color[2]])
                .collect()
        };
        assert_eq!(colors.len(), 3, "{wall:?}");
        assert_eq!(colors[1], fallback_color(3, 0, 1));
        assert_eq!(colors[2], fallback_color(1, 0, 1));
        assert!(wall.iter().all(|q| q.cell[2] as i32 == TILE_CELLS));
    }

    #[test]
    fn cut_cells_are_left_out() {
        let tile = key(0, None);
        let origin = tile.origin();
        let cut = Rect {
            min_x: origin.0,
            min_z: origin.1,
            max_x: origin.0 + TILE_CELLS / 2,
            max_z: origin.1 + TILE_CELLS,
        };
        let mesh = build_tile(&Flat(64), None, &key(0, Some(cut)));
        let tops = tops(&mesh);
        assert_eq!(tops.len(), TILE_CELLS as usize);
        assert!(
            tops.iter().all(|q| i32::from(q.cell[0]) == TILE_CELLS / 2
                && i32::from(q.cell[2]) == TILE_CELLS / 2)
        );
        assert_eq!(
            included_cells(&key(0, Some(cut))),
            (TILE_CELLS * TILE_CELLS / 2) as u32
        );
        assert_eq!(
            included_cells(&key(0, None)),
            (TILE_CELLS * TILE_CELLS) as u32
        );
    }

    #[test]
    fn coarse_cells_round_the_average_height_to_whole_blocks() {
        struct Spiky;
        impl SurfaceSource for Spiky {
            fn sample(&self, x: i32, z: i32) -> SurfaceSample {
                SurfaceSample {
                    height: if (x + z).rem_euclid(2) == 0 { 40 } else { 81 },
                    block: 1,
                    data: 0,
                    biome: 1,
                    water_level: None,
                    canopy: None,
                }
            }
        }
        let mesh = build_tile(&Spiky, None, &key(4, None));
        for quad in tops(&mesh) {
            let height = quad.high();
            assert_eq!(height.fract(), 0.0);
            assert!((41.0..=82.0).contains(&height), "{height}");
        }
    }

    #[test]
    fn water_is_flat_and_blue_and_darker_when_deep() {
        let shallow = SurfaceSample {
            height: 60,
            block: 12,
            data: 0,
            biome: 1,
            water_level: Some(62),
            canopy: None,
        };
        let deep = SurfaceSample {
            height: 40,
            ..shallow
        };
        let painter = Painter {
            palette: None,
            textured: false,
        };
        let a = build_column(&[shallow], 1, &painter).unwrap().ground;
        let b = build_column(&[deep], 1, &painter).unwrap().ground;
        assert_eq!(a.high, b.high);
        assert_eq!(a.high, 62.0 + WATER_TOP);
        assert!(a.top.color[2] > a.top.color[0] && b.top.color[2] > b.top.color[0]);
        assert!(b.top.color[2] < a.top.color[2]);
    }

    fn tree(trunk: bool) -> SurfaceSample {
        SurfaceSample {
            height: 64,
            block: 2,
            data: 0,
            biome: 1,
            water_level: None,
            canopy: Some(Canopy {
                top: 70,
                bottom: 67,
                block: 18,
                data: 0,
                trunk: trunk.then_some((17, 0)),
                snowy: false,
            }),
        }
    }

    #[test]
    fn near_crowns_float_as_leaf_boxes_and_trunks_stand_on_the_ground() {
        let painter = Painter {
            palette: None,
            textured: false,
        };
        let crown = build_column(&[tree(false)], 1, &painter).unwrap();
        let leaves = crown.crown.expect("a floating crown");
        assert_eq!((leaves.low, leaves.high), (67.0, 71.0));
        assert_eq!(crown.ground.high, 65.0);
        assert_eq!(leaves.top.color, fallback_color(18, 0, 1));
        let trunk = build_column(&[tree(true)], 1, &painter).unwrap();
        assert!(trunk.crown.is_none());
        assert_eq!(trunk.ground.high, 71.0);
        let bands = trunk.ground.bands();
        assert_eq!(bands[0].0, 67.0);
        assert_eq!(
            bands[1],
            (65.0, Paint::flat(fallback_color(17, 0, 1).map(f32::from)))
        );
        let far = build_column(&[tree(false); 4], 4, &painter).unwrap();
        assert!(far.crown.is_none());
        assert_eq!(far.ground.high, 71.0);
    }

    #[test]
    fn a_floating_crown_has_a_bottom_and_walls_over_the_gap() {
        struct Grove;
        impl SurfaceSource for Grove {
            fn sample(&self, x: i32, z: i32) -> SurfaceSample {
                if (x.rem_euclid(8), z.rem_euclid(8)) == (3, 3) {
                    tree(false)
                } else {
                    SurfaceSample {
                        canopy: None,
                        ..tree(false)
                    }
                }
            }
        }
        let mesh = build_tile(&Grove, None, &key(0, None));
        let bottoms = mesh.quads.iter().filter(|q| q.face() == face::DOWN).count();
        assert_eq!(bottoms, 9);
        let crown_walls = mesh
            .quads
            .iter()
            .filter(|q| q.face() == face::NORTH && q.low() == 67.0 && q.high() == 71.0)
            .count();
        assert!(crown_walls >= 9, "{crown_walls}");
    }

    #[test]
    fn neighbouring_tiles_agree_on_their_shared_heights() {
        let a = build_tile(&Steps, None, &key(0, None));
        let mut right = key(0, None);
        right.x += 1;
        let b = build_tile(&Steps, None, &right);
        let last = tops(&a)
            .into_iter()
            .filter(|q| i32::from(q.cell[0] + q.cell[2]) == TILE_CELLS)
            .map(|q| q.high())
            .next()
            .unwrap();
        let first = tops(&b)
            .into_iter()
            .filter(|q| q.cell[0] == 0)
            .map(|q| q.high())
            .next()
            .unwrap();
        assert!(first - last <= 1.0 && first >= last);
    }
}
