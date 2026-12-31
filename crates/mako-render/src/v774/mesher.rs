use mako_world::SectionPos;
use mako_world_v774::light::LightTable;
use mako_world_v774::{BlockRegistry, BlockState, Section, World};

use crate::mesher::{
    FACE_SLOTS, PASS_OPAQUE, PASS_TRANSLUCENT, SectionMesh, TerrainSettings, pack_lists,
    release_long_lists, vertex_bounds,
};
use crate::occlusion::Connectivity;
use crate::vertex::{
    AO_MASK, AO_SHIFT, BLOCK_LIGHT_SHIFT, FACE_CROSS, LIGHT_MASK, MODEL_BIAS, ModelVertexFields,
    POS_SCALE, PackedVertex, Y_SHIFT, Z_SHIFT,
};

use super::models::{EMISSIVE, EMITS, Fluid, Joined, ModelSetV774, QuadShape, TintKind, cell};
use super::surroundings::{
    FACE_OFFSETS, PAD, PAD_LAYER, SECTION_ROWS, SECTION_SIZE, Surroundings, brighter, cell_light,
    columns_around, pad_index,
};
pub use super::tinter::{DEFAULT_BIOME_BLEND, block_tint, tint_rgb};
use super::tinter::{Ground, Tinter};

const MODEL_UNITS: u32 = 128;

const FACE_TANGENTS: [[isize; 2]; 6] = [
    [1, PAD as isize],
    [1, PAD as isize],
    [1, PAD_LAYER as isize],
    [1, PAD_LAYER as isize],
    [PAD_LAYER as isize, PAD as isize],
    [PAD_LAYER as isize, PAD as isize],
];

const FACE_AXES: [[usize; 2]; 6] = [[0, 2], [0, 2], [0, 1], [0, 1], [1, 2], [1, 2]];

const FACE_CORNERS: [[[u32; 3]; 4]; 6] = [
    [[0, 1, 1], [1, 1, 1], [1, 1, 0], [0, 1, 0]],
    [[0, 0, 0], [1, 0, 0], [1, 0, 1], [0, 0, 1]],
    [[1, 1, 0], [1, 0, 0], [0, 0, 0], [0, 1, 0]],
    [[0, 1, 1], [0, 0, 1], [1, 0, 1], [1, 1, 1]],
    [[1, 1, 1], [1, 0, 1], [1, 0, 0], [1, 1, 0]],
    [[0, 1, 0], [0, 0, 0], [0, 0, 1], [0, 1, 1]],
];

/// The side cell, as `[first, second]` tangent slot, that stands in for a hidden diagonal: west
/// of a down face, east of up, up of north, west of south, up of west, down of east.
const DROPPED_DIAGONAL: [[usize; 2]; 6] = [[2, 1], [0, 1], [1, 2], [0, 1], [0, 1], [2, 1]];

/// The corners of a cell side as tangent slots, in the order their lights are kept: the first
/// tangent counts one, the second two.
const SIDE_CORNERS: [[usize; 2]; 4] = [[0, 0], [2, 0], [0, 2], [2, 2]];

/// Where a corner of a face takes its light from the side `face` of its cell, in model units
/// along the two axes of that side.
pub(super) fn side_position(face: usize, corner: [u16; 3]) -> [u8; 2] {
    FACE_AXES[face].map(|axis| {
        u32::from(corner[axis])
            .saturating_sub(MODEL_BIAS)
            .min(MODEL_UNITS) as u8
    })
}

/// The light at a place on a cell side, blended from the side's four corners.
fn blend(lights: &[VertexLight; 4], [u, v]: [u8; 2]) -> VertexLight {
    const FIELD: u32 = 22;
    const WHOLE_BITS: u32 = 2 * MODEL_UNITS.trailing_zeros();
    const HALF: u64 = 1 << (WHOLE_BITS - 1);
    let whole = u64::from(MODEL_UNITS);
    let (u, v) = (u64::from(u), u64::from(v));
    let weights = [
        (whole - u) * (whole - v),
        u * (whole - v),
        (whole - u) * v,
        u * v,
    ];
    // Sky, block and shading are summed side by side in one number, each with a half to round.
    let mut sum = HALF | (HALF << FIELD) | (HALF << (2 * FIELD));
    for (light, weight) in lights.iter().zip(weights) {
        let spread = u64::from(light.sky())
            | (u64::from(light.block()) << FIELD)
            | (u64::from(light.occlusion()) << (2 * FIELD));
        sum += spread * weight;
    }
    let part = |i: u32| (sum >> (i * FIELD + WHOLE_BITS)) as u32 & LIGHT_MASK;
    VertexLight(part(0) | (part(1) << BLOCK_LIGHT_SHIFT) | (part(2) << AO_SHIFT))
}

/// Whether every corner of a quad lies on the side `face` of its cell.
pub(super) fn on_cell_side(corners: &[[u16; 3]; 4], face: usize) -> bool {
    let (axis, side) = match face {
        0 => (1, MODEL_UNITS),
        1 => (1, 0),
        2 => (2, 0),
        3 => (2, MODEL_UNITS),
        4 => (0, MODEL_UNITS),
        _ => (0, 0),
    };
    corners
        .iter()
        .all(|c| u32::from(c[axis]) == MODEL_BIAS + side)
}

/// A cell's sky and block light in the places the third vertex word has for them.
const fn spread(light: u8) -> u32 {
    (light >> 4) as u32 | (((light & 15) as u32) << BLOCK_LIGHT_SHIFT)
}

/// The light of a vertex, laid out like the third vertex word: sky and block light in sixteenths
/// of a level and the occluding share in tenths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VertexLight(u32);

impl VertexLight {
    const fn flat(light: u8) -> Self {
        Self(spread(light) * 16)
    }

    const fn sky(self) -> u32 {
        self.0 & LIGHT_MASK
    }

    const fn block(self) -> u32 {
        (self.0 >> BLOCK_LIGHT_SHIFT) & LIGHT_MASK
    }

    const fn occlusion(self) -> u32 {
        self.0 >> AO_SHIFT
    }

    /// The bits of the third vertex word. The shading has three bits there, so the fourth
    /// occluder's 0.8 travels as 7 (the shader reads it back).
    fn word(self) -> u32 {
        self.sky()
            | (self.block() << BLOCK_LIGHT_SHIFT)
            | (self.occlusion().min(AO_MASK) << AO_SHIFT)
    }
}

/// The light a shining block's own sides have at least: a sea lantern in a dark wall keeps its full
/// 15, though the cell in front of it has 14 (`1.21.11-shots-boss-light`, oracle run 52323078224).
fn own_light(state: BlockState) -> u8 {
    cell_light(0, LightTable::get().profile(state).emission)
}

/// The light words of a face's four vertices, from the lights at the corners of the side it is
/// lit from.
fn corner_words(shape: &QuadShape, lights: &[VertexLight; 4]) -> [u32; 4] {
    if shape.whole {
        let far = |v: u8| usize::from(u32::from(v) >= MODEL_UNITS);
        return shape.at.map(|[u, v]| lights[far(u) + 2 * far(v)].word());
    }
    shape.at.map(|at| blend(lights, at).word())
}

/// The texture and tint bits of the second and third vertex word.
fn skin_words(tile: u32, tint: u8) -> [u32; 2] {
    let vertex = PackedVertex::pack_model(ModelVertexFields {
        x: 0,
        y: 0,
        z: 0,
        u: 0,
        v: 0,
        tile,
        tint: u32::from(tint),
        shade: 0,
        sky: 0,
        block: 0,
        ao: 0,
    });
    [vertex.w1, vertex.w2]
}

/// Moves a vertex by a few model units.
fn moved(vertex: PackedVertex, by: [i32; 3]) -> PackedVertex {
    let fields = vertex.unpack_model();
    PackedVertex::pack_model(ModelVertexFields {
        x: fields.x.saturating_add_signed(by[0]),
        y: fields.y.saturating_add_signed(by[1]),
        z: fields.z.saturating_add_signed(by[2]),
        ..fields
    })
}

impl Surroundings {
    /// Whether the cell hides the faces that look at it.
    fn is_solid(&self, i: usize) -> bool {
        self.cells[i] & cell::OCCLUDES != 0
    }

    /// Whether the cell stops the light of a corner: an opaque full block. Leaves do not, even when
    /// they are drawn solid.
    fn blocks_corner(&self, i: usize) -> bool {
        self.cells[i] & (cell::OCCLUDES | cell::LEAVES) == cell::OCCLUDES
    }

    /// Whether the cell darkens the corners next to it.
    fn shades(&self, i: usize) -> bool {
        self.cells[i] & (cell::OCCLUDES | cell::SHADES) != 0
    }

    fn flat_light(&self, i: usize) -> VertexLight {
        VertexLight::flat(self.light[i])
    }

    /// The lights at the corners of the side `face`, in the order of [`SIDE_CORNERS`], from the
    /// nine cells around `n`.
    fn face_lights(&self, n: usize, face: usize, smooth: u8) -> [VertexLight; 4] {
        if smooth == 0 {
            return [self.flat_light(n); 4];
        }
        let [t1, t2] = FACE_TANGENTS[face];
        let around = |a: usize, b: usize| {
            n.wrapping_add_signed((a as isize - 1) * t1 + (b as isize - 1) * t2)
        };
        let mut light = [[0u8; 3]; 3];
        let mut shades = [[false; 3]; 3];
        for a in 0..3 {
            for b in 0..3 {
                let i = around(a, b);
                (light[a][b], shades[a][b]) = (self.light[i], self.shades(i));
            }
        }
        let center = light[1][1];
        if light.iter().flatten().all(|&l| l == center) && !shades.iter().flatten().any(|&s| s) {
            return [VertexLight::flat(center); 4];
        }
        let or_center = |light: u8| spread(if light == 0 { center } else { light });
        let beyond = |i: usize| self.blocks_corner(i.wrapping_add_signed(FACE_OFFSETS[face]));
        let [fixed_a, fixed_b] = DROPPED_DIAGONAL[face];
        SIDE_CORNERS.map(|[a, b]| {
            // A diagonal hidden behind both sides is not sampled.
            let (da, db) = if beyond(around(a, 1)) && beyond(around(1, b)) {
                (fixed_a, fixed_b)
            } else {
                (a, b)
            };
            let sum = spread(center)
                + or_center(light[a][1])
                + or_center(light[1][b])
                + or_center(light[da][db]);
            let occluders = [shades[1][1], shades[a][1], shades[1][b], shades[da][db]]
                .into_iter()
                .map(u32::from)
                .sum::<u32>();
            let occlusion = if smooth >= 2 { 2 * occluders } else { 0 };
            VertexLight((sum * 4) | (occlusion << AO_SHIFT))
        })
    }
}

/// The light on a block that is drawn on its own (a falling block). It blends the light of the
/// cells around it like the chunk mesh, but no block around it shades its corners: sand on a
/// floor and under a ceiling had none (`1.21.11-shots-tnt-falling/f00_states` and
/// `f03_light_cell_and_hidden`, oracle run 51201288844).
#[derive(Default)]
pub struct LoneBlockLight {
    /// Only the light is ever filled in: the block sees none of its neighbours.
    around: Box<Surroundings>,
}

/// What [`LoneBlockLight`] found: the light on each side of a block, twice: from the block's own
/// cell, and from the cell in front of it.
#[derive(Debug, Clone, Copy)]
pub struct SideLights([[VertexLight; 4]; 12]);

/// The light at one corner of a lone block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerLight {
    /// Light levels, 0 to 15.
    pub sky: f32,
    pub block: f32,
}

impl LoneBlockLight {
    /// Where in the section of the grid the block's cell is, and how far around it cells are read.
    const MIDDLE: usize = 8;
    const REACH: usize = 1;

    /// Reads the cells around `at` for a block of `state`. `smooth` is the terrain's setting.
    pub fn look(
        &mut self,
        world: &World,
        _registry: &BlockRegistry,
        models: &ModelSetV774,
        state: BlockState,
        at: [i32; 3],
        smooth: u8,
    ) -> SideLights {
        let near = Self::MIDDLE - Self::REACH..=Self::MIDDLE + Self::REACH;
        for y in near.clone() {
            for z in near.clone() {
                for x in near.clone() {
                    let away = [x, y, z].map(|v| v as i32 - Self::MIDDLE as i32);
                    let [wx, wy, wz] = std::array::from_fn(|i| at[i].wrapping_add(away[i]));
                    self.around.light[pad_index(x, y, z)] = cell_light(
                        world.sky_light(wx, wy, wz).unwrap_or(15),
                        world.block_light(wx, wy, wz).unwrap_or(0),
                    );
                }
            }
        }
        let own = pad_index(Self::MIDDLE, Self::MIDDLE, Self::MIDDLE);
        let shaded = models.model(state).is_some_and(|m| m.ambient_occlusion);
        let emits = models.emits(state);
        let smooth = if shaded && !emits { smooth } else { 0 };
        let glow = if emits { own_light(state) } else { 0 };
        if models.emissive(state) {
            return SideLights([[VertexLight::flat(u8::MAX); 4]; 12]);
        }
        SideLights(std::array::from_fn(|slot| {
            let (face, flush) = (slot / 2, slot % 2 == 1);
            let cell = if flush {
                own.wrapping_add_signed(FACE_OFFSETS[face])
            } else {
                own
            };
            if emits {
                return [VertexLight::flat(brighter(self.around.light[cell], glow)); 4];
            }
            self.around.face_lights(cell, face, smooth)
        }))
    }
}

impl SideLights {
    /// The light at `corner` (0 to 1 over the cell) of a quad that faces `face` (up, down, north,
    /// south, east, west). `flush`: the quad lies on the side of the cell.
    pub fn at(&self, corner: [f32; 3], face: usize, flush: bool) -> CornerLight {
        let face = face.min(5);
        let units = corner
            .map(|v| (v.clamp(0.0, 1.0) * MODEL_UNITS as f32).round() as u16 + MODEL_BIAS as u16);
        let light = blend(
            &self.0[face * 2 + usize::from(flush)],
            side_position(face, units),
        );
        CornerLight {
            sky: light.sky() as f32 / 16.0,
            block: light.block() as f32 / 16.0,
        }
    }
}

pub struct MesherV774 {
    around: Box<Surroundings>,
    lists: [[Vec<PackedVertex>; FACE_SLOTS]; 3],
    flood_stack: Vec<u16>,
    settings: TerrainSettings,
    tinter: Tinter,
}

impl Default for MesherV774 {
    fn default() -> Self {
        Self::new()
    }
}

impl MesherV774 {
    pub fn new() -> Self {
        Self::with_settings(TerrainSettings::default())
    }

    pub fn with_settings(settings: TerrainSettings) -> Self {
        Self {
            around: Box::default(),
            lists: std::array::from_fn(|_| std::array::from_fn(|_| Vec::new())),
            flood_stack: Vec::with_capacity(256),
            settings,
            tinter: Tinter::new(),
        }
    }

    pub fn set_settings(&mut self, settings: TerrainSettings) {
        self.settings = settings;
    }

    /// The Biome Blend option: the square of columns around a block whose colours are averaged
    /// reaches this many columns to each side (0 to 7).
    pub fn set_biome_blend(&mut self, radius: u8) {
        self.tinter.set_blend(radius);
    }

    pub fn mesh_section(
        &mut self,
        world: &World,
        registry: &BlockRegistry,
        models: &ModelSetV774,
        pos: SectionPos,
    ) -> SectionMesh {
        let Some((section_idx, center_sec)) =
            usize::try_from(pos.y - world.dimension.min_section_y())
                .ok()
                .filter(|&index| index < world.dimension.sections())
                .zip(world.column(pos.x, pos.z))
                .and_then(|(index, column)| Some((index, column.sections.get(index)?)))
        else {
            return SectionMesh::default();
        };
        if let Section::Uniform(state) = center_sec
            && models.look(*state).cell & cell::DRAWN == 0
        {
            return SectionMesh::default();
        }

        let fancy = self.settings.fancy;
        let smooth = self.settings.smooth_lighting;
        let columns = columns_around(world, pos);
        self.around
            .load_blocks(&columns, section_idx, models, fancy);
        let scan = self.around.scan();
        let connectivity = connectivity(&scan.open, &mut self.flood_stack);
        // Rock under rock: nothing of the light or the biomes is needed.
        if scan.visible == [0; SECTION_ROWS] {
            return SectionMesh {
                connectivity,
                ..SectionMesh::default()
            };
        }
        self.around.load_light(world, &columns, section_idx);
        for list in self.lists.iter_mut().flatten() {
            list.clear();
        }
        self.tinter.begin(pos);
        let ground = Ground {
            world,
            columns: &columns,
            section: section_idx,
            tints: super::biome_tint::installed(),
        };
        let around = &*self.around;

        // Corner lights of the block being meshed: per face, of its own cell and of the cell in
        // front. `known` marks the entries filled for that block.
        let mut lit = [[VertexLight::flat(0); 4]; 12];

        for (slot, &row) in scan.visible.iter().enumerate() {
            let (y, z) = (slot / SECTION_SIZE, slot % SECTION_SIZE);
            let mut left = row;
            while left != 0 {
                let x = left.trailing_zeros() as usize;
                left &= left - 1;

                let i = pad_index(x, y, z);
                let state = u32::from(around.states[i]);
                let look = models.look(state);
                // A waterlogged block the mesh draws nothing for (a conduit) still has its water.
                let modelled = models.model(state);
                let Some(primary) = modelled.or_else(|| models.water_model(state)) else {
                    continue;
                };
                let at = [
                    pos.x * 16 + x as i32,
                    pos.y * 16 + y as i32,
                    pos.z * 16 + z as i32,
                ];
                // A chest whose lid swings as an entity is meshed without it.
                let primary = if world.is_lidless(at) {
                    models.lidless_model(state).unwrap_or(primary)
                } else {
                    primary
                };
                let origin = [x as u32, y as u32, z as u32];
                let base = origin.map(|o| o * MODEL_UNITS);
                // What the block's cell adds to the first word of its vertices.
                let place = (origin[0] | origin[1] << Y_SHIFT | origin[2] << Z_SHIFT) * POS_SCALE;
                let shift = models.shift(primary, at);
                let emits = look.more & EMITS != 0;
                let emissive = look.more & EMISSIVE != 0;
                let own = if emits { own_light(state) } else { 0 };
                let mut known = 0u16;

                // A waterlogged block or a water plant is drawn with the water that fills its cell.
                let placed = models.placed_models(state, at);
                let single = placed.is_none().then_some(primary);
                let water = modelled.and(models.water_model(state));
                let block = single.into_iter().chain(placed.into_iter().flatten());
                for model in block.chain(water) {
                    let pass = if !fancy && model.is_leaves {
                        PASS_OPAQUE
                    } else {
                        usize::from(model.pass)
                    };
                    let mut block_tint: Option<u8> = None;

                    if model.is_liquid {
                        if let Some(fluid) = look.fluid() {
                            let tint = if model.tint_kind == TintKind::None {
                                0
                            } else {
                                self.tinter.tint(model.tint_kind, &ground, [x, y, z])
                            };
                            emit_fluid(around, models, &mut self.lists[pass], i, fluid, base, tint);
                        }
                        continue;
                    }

                    for (quad, shape) in models.shaped_quads(model) {
                        if let Some(&offset) = FACE_OFFSETS.get(usize::from(shape.cull)) {
                            let next = i.wrapping_add_signed(offset);
                            if around.is_solid(next)
                                || (model.is_translucent && around.states[next] == around.states[i])
                            {
                                continue;
                            }
                            let joined = match model.joined {
                                Joined::None => false,
                                Joined::Stacked => shape.cull < 2,
                                Joined::All => true,
                            };
                            if around.cells[next] & cell::DRAWN != 0 {
                                let beside = around.states[next].into();
                                if joined && same_kind(registry, state, beside)
                                    || models.hides_side(beside, model, shape.cull)
                                {
                                    continue;
                                }
                            }
                        }

                        // A quad on the side of its cell is lit from the cell in front, every
                        // other one from its own.
                        let side = usize::from(shape.side);
                        let (face, flush) = (side / 2, side % 2 == 1);
                        let front = if flush {
                            i.wrapping_add_signed(FACE_OFFSETS[face])
                        } else {
                            i
                        };
                        // Light sources are lit flat.
                        let light = if model.ambient_occlusion && smooth > 0 && !emits {
                            // The core of a slime block is lit like its sides: a full block does
                            // not shade itself.
                            let (side, front) = if model.shades {
                                (face * 2 + 1, i.wrapping_add_signed(FACE_OFFSETS[face]))
                            } else {
                                (side, front)
                            };
                            if known & (1 << side) == 0 {
                                lit[side] = around.face_lights(front, face, smooth);
                                known |= 1 << side;
                            }
                            corner_words(shape, &lit[side])
                        } else {
                            let from = if emissive { i } else { front };
                            let light = brighter(around.light[from], own);
                            [VertexLight::flat(light).word(); 4]
                        };
                        let tint = if quad.tinted() {
                            *block_tint.get_or_insert_with(|| {
                                self.tinter.tint(model.tint_kind, &ground, [x, y, z])
                            })
                        } else {
                            0
                        };
                        let [w1, w2] = skin_words(quad.tile(), tint);
                        let mut vertices: [PackedVertex; 4] = std::array::from_fn(|v| {
                            let words = shape.words[v];
                            PackedVertex {
                                w0: words[0] + place,
                                w1: words[1] | w1,
                                w2: words[2] | w2 | light[v],
                            }
                        });
                        if shift != [0; 3] {
                            vertices = vertices.map(|vertex| moved(vertex, shift));
                        }
                        self.lists[pass][shape.list()].extend_from_slice(&vertices);
                    }
                }
            }
        }

        self.finish(connectivity)
    }

    fn finish(&mut self, connectivity: Connectivity) -> SectionMesh {
        let see_through = &mut self.lists[PASS_TRANSLUCENT];
        let sorted = super::see_through::overlap(see_through);
        if sorted && let Some((last, others)) = see_through.split_last_mut() {
            // One list: faces of all directions follow each other by distance.
            for list in others {
                last.append(list);
            }
        }
        let packed = pack_lists(&self.lists);
        release_long_lists(&mut self.lists);
        let Some((vertices, counts, face_counts)) = packed else {
            return SectionMesh {
                connectivity,
                ..SectionMesh::default()
            };
        };
        SectionMesh {
            bounds: vertex_bounds(&vertices),
            vertices,
            counts,
            face_counts,
            connectivity,
            tints: self.tinter.palette(),
            sorted,
            blocks: Vec::new(),
            digest: 0,
        }
    }
}

/// Whether two states are of one block; all kinds of bars count as one.
fn same_kind(registry: &BlockRegistry, a: BlockState, b: BlockState) -> bool {
    a == b
        || registry
            .block(a)
            .zip(registry.block(b))
            .is_some_and(|(a, b)| {
                a.short_name == b.short_name
                    || a.short_name.ends_with("_bars") && b.short_name.ends_with("_bars")
            })
}

/// Which sides of a section see each other, from its open cells.
fn connectivity(open: &[u16; SECTION_ROWS], flood_stack: &mut Vec<u16>) -> Connectivity {
    if *open == [0; SECTION_ROWS] {
        Connectivity::CLOSED
    } else if *open == [u16::MAX; SECTION_ROWS] {
        Connectivity::OPEN
    } else {
        Connectivity::from_open_rows(open, flood_stack)
    }
}

/// Weight of a cell in a fluid corner's height: nearly full cells pull the corner up hard.
fn add_corner_height(height: f32, sum: &mut f32, weight: &mut f32) {
    if height >= 0.8 {
        *sum += height * 10.0;
        *weight += 10.0;
    } else if height >= 0.0 {
        *sum += height;
        *weight += 1.0;
    }
}

const FLUID_FULL: f32 = 1.0;
const FLUID_SOURCE: f32 = 8.0 / 9.0;

/// Fluid surfaces: corner heights from the cell and its neighbours, the flowing texture turned
/// with the flow on sloped tops and on the sides, the still texture on flat tops and the bottom.
fn emit_fluid(
    around: &Surroundings,
    models: &ModelSetV774,
    lists: &mut [Vec<PackedVertex>; FACE_SLOTS],
    i: usize,
    fluid: Fluid,
    base: [u32; 3],
    tint: u8,
) {
    let at = |dx: isize, dy: isize, dz: isize| {
        i.wrapping_add_signed(dx + dz * PAD as isize + dy * PAD_LAYER as isize)
    };
    let kind = if fluid.lava { cell::LAVA } else { cell::WATER };
    let is_same = |n: usize| around.cells[n] & kind != 0;
    let same = |n: usize| {
        if is_same(n) {
            models.fluid(u32::from(around.states[n]))
        } else {
            None
        }
    };
    let solid = |n: usize| around.is_solid(n);
    let wall = |n: usize| models.holds_fluid_up(u32::from(around.states[n]));
    // -1 for a wall, which takes no part in the average.
    let height = |dx: isize, dz: isize| -> f32 {
        let n = at(dx, 0, dz);
        match same(n) {
            Some(_) if is_same(at(dx, 1, dz)) => FLUID_FULL,
            Some(f) => f.own_height(),
            None if wall(n) => -1.0,
            None => 0.0,
        }
    };
    let above_same = is_same(at(0, 1, 0));
    let own = if above_same {
        FLUID_FULL
    } else {
        fluid.own_height()
    };
    let corner = |sx: isize, sz: isize| -> f32 {
        if above_same {
            return FLUID_FULL;
        }
        let side_x = height(sx, 0);
        let side_z = height(0, sz);
        if side_x >= FLUID_FULL || side_z >= FLUID_FULL {
            return FLUID_FULL;
        }
        let (mut sum, mut weight) = (0.0, 0.0);
        if side_x > 0.0 || side_z > 0.0 {
            let diagonal = height(sx, sz);
            if diagonal >= FLUID_FULL {
                return FLUID_FULL;
            }
            add_corner_height(diagonal, &mut sum, &mut weight);
        }
        add_corner_height(own, &mut sum, &mut weight);
        add_corner_height(side_x, &mut sum, &mut weight);
        add_corner_height(side_z, &mut sum, &mut weight);
        if weight == 0.0 { own } else { sum / weight }
    };
    let tops = [
        [corner(-1, -1), corner(-1, 1)],
        [corner(1, -1), corner(1, 1)],
    ];

    let mut flow = [0.0f32; 2];
    for (dx, dz) in [(-1isize, 0isize), (1, 0), (0, -1), (0, 1)] {
        let n = at(dx, 0, dz);
        let diff = match same(n) {
            Some(f) => fluid.own_height() - f.own_height(),
            None if !wall(n) => match same(at(dx, -1, dz)) {
                Some(f) => fluid.own_height() - (f.own_height() - FLUID_SOURCE),
                None => continue,
            },
            None => continue,
        };
        flow[0] += dx as f32 * diff;
        flow[1] += dz as f32 * diff;
    }

    let [still, flowing] = models.fluid_tiles(fluid.lava);
    let light = VertexLight::flat(brighter(around.light[i], around.light[at(0, 1, 0)]));
    let unit = |h: f32| (h * MODEL_UNITS as f32).round() as u32;
    let push = |list: &mut Vec<PackedVertex>,
                [x, y, z]: [u32; 3],
                [u, v]: [f32; 2],
                tile: u16,
                shade: u32,
                light: VertexLight| {
        list.push(PackedVertex::pack_model(ModelVertexFields {
            x: base[0] + MODEL_BIAS + x,
            y: base[1] + MODEL_BIAS + y,
            z: base[2] + MODEL_BIAS + z,
            u: u32::from(crate::block_models::quantise_uv(u)),
            v: u32::from(crate::block_models::quantise_uv(v)),
            tile: u32::from(tile),
            tint: u32::from(tint),
            shade,
            sky: light.sky(),
            block: light.block(),
            ao: 0,
        }));
    };

    let top_visible =
        !above_same && !(solid(at(0, 1, 0)) && tops.iter().flatten().all(|&h| h >= FLUID_FULL));
    if top_visible {
        let moving = flow[0] != 0.0 || flow[1] != 0.0;
        let (tile, (sin, cos)) = if moving {
            (
                flowing,
                (flow[1].atan2(flow[0]) - std::f32::consts::FRAC_PI_2).sin_cos(),
            )
        } else {
            (still, (0.0, 1.0))
        };
        let scale = if moving { 4.0 } else { 8.0 };
        let corners = FACE_CORNERS[0];
        let mut quad = [([0u32; 3], [0.0f32; 2]); 4];
        for (slot, c) in quad.iter_mut().zip(corners) {
            let ox = if c[0] == 0 { -1.0 } else { 1.0 };
            let oz = if c[2] == 0 { -1.0 } else { 1.0 };
            let h = tops[c[0] as usize][c[2] as usize];
            *slot = (
                [c[0] * MODEL_UNITS, unit(h), c[2] * MODEL_UNITS],
                [
                    8.0 + scale * (ox * cos + oz * sin),
                    8.0 + scale * (oz * cos - ox * sin),
                ],
            );
        }
        let list = &mut lists[FACE_CROSS as usize];
        for (pos, uv) in quad {
            push(list, pos, uv, tile, 0, light);
        }
        // Seen from inside the fluid too.
        for (pos, uv) in quad.into_iter().rev() {
            push(list, pos, uv, tile, 0, light);
        }
    }

    let below = at(0, -1, 0);
    if !is_same(below) && !solid(below) {
        let below_light = around.flat_light(below);
        let list = &mut lists[1];
        for c in FACE_CORNERS[1] {
            push(
                list,
                [c[0] * MODEL_UNITS, 0, c[2] * MODEL_UNITS],
                [c[0] as f32 * 16.0, c[2] as f32 * 16.0],
                still,
                1,
                below_light,
            );
        }
    }

    for face in 2..6 {
        let n = i.wrapping_add_signed(FACE_OFFSETS[face]);
        let beside = u32::from(around.states[n]);
        let covered = models
            .model(beside)
            .is_some_and(|m| m.covered & (1 << (face ^ 1)) != 0);
        if is_same(n) || solid(n) || covered {
            continue;
        }
        let along = if face < 4 { 0 } else { 2 };
        let quad = FACE_CORNERS[face].map(|c| {
            let h = if c[1] == 1 {
                tops[c[0] as usize][c[2] as usize]
            } else {
                0.0
            };
            (
                [c[0] * MODEL_UNITS, unit(h), c[2] * MODEL_UNITS],
                [
                    c[along] as f32 * 8.0,
                    if c[1] == 1 { (1.0 - h) * 8.0 } else { 8.0 },
                ],
            )
        });
        let still = !fluid.lava && models.stills_water(beside);
        let tile = if still {
            models.water_overlay()
        } else {
            flowing
        };
        for (pos, uv) in quad {
            push(&mut lists[face], pos, uv, tile, face as u32, light);
        }
        if !fluid.lava && !still {
            // One step in front of the block's own face, which lies in the same plane.
            let across = if face < 4 { 2 } else { 0 };
            let inside = &mut lists[face ^ 1];
            for (mut pos, uv) in quad.into_iter().rev() {
                pos[across] = pos[across].clamp(1, MODEL_UNITS - 1);
                push(inside, pos, uv, tile, face as u32, light);
            }
        }
    }
}

pub fn mesh_column(
    mesher: &mut MesherV774,
    world: &World,
    registry: &BlockRegistry,
    models: &ModelSetV774,
    chunk_x: i32,
    chunk_z: i32,
) -> Vec<(SectionPos, SectionMesh)> {
    let min_sec = world.dimension.min_section_y();
    (0..world.dimension.sections())
        .filter_map(|idx| {
            let pos = SectionPos {
                x: chunk_x,
                y: min_sec + idx as i32,
                z: chunk_z,
            };
            let mesh = mesher.mesh_section(world, registry, models, pos);
            (!mesh.vertices.is_empty()).then_some((pos, mesh))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mako_protocol::Packet;
    use mako_protocol::codec::{write_i16, write_i32, write_i64, write_u8, write_var_int};
    use mako_protocol::v774::chunk::{ChunkData, LIGHT_ARRAY_BYTES};
    use mako_world_v774::{BiomeSection, Column, Dimension, LightSection};

    use crate::mesher::PASS_CUTOUT;
    use crate::visibility::layout_position;

    use super::*;

    const SAMPLE_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:oak_leaves": {"states": [{"id": 2, "default": true}]},
        "minecraft:water": {"states": [{"id": 3, "default": true, "properties": {"level": "0"}}]}
    }"#;

    const CUBE_ALL: &str = r##"{
        "textures": {"particle": "#all"},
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

    fn sample_assets() -> HashMap<String, Vec<u8>> {
        let mut files = HashMap::new();
        let mut put = |k: &str, v: &str| {
            files.insert(k.to_string(), v.as_bytes().to_vec());
        };
        put("assets/minecraft/models/block/cube_all.json", CUBE_ALL);
        put(
            "assets/minecraft/blockstates/stone.json",
            r#"{"variants": {"": {"model": "minecraft:block/stone"}}}"#,
        );
        put(
            "assets/minecraft/models/block/stone.json",
            r#"{"parent": "minecraft:block/cube_all", "textures": {"all": "minecraft:block/stone"}}"#,
        );
        put(
            "assets/minecraft/blockstates/oak_leaves.json",
            r#"{"variants": {"": {"model": "minecraft:block/oak_leaves"}}}"#,
        );
        put(
            "assets/minecraft/models/block/oak_leaves.json",
            r##"{"parent": "minecraft:block/cube_all", "textures": {"all": "minecraft:block/oak_leaves"}}"##,
        );
        files
    }

    #[test]
    fn a_block_placed_where_the_server_sent_no_light_is_lit_by_the_sky() {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]}
        }"#;
        let reg = BlockRegistry::from_blocks_report(report).unwrap();
        let assets = sample_assets();
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        let packet = include_bytes!("../../../mako-world-v774/tests/data/chunk_sky_overworld.bin");
        world
            .load_chunk(&ChunkData::decode(packet).unwrap())
            .unwrap();
        assert!(world.set_block(4002, 200, 2, 1));
        let mesh = MesherV774::with_settings(TerrainSettings::default()).mesh_section(
            &world,
            &reg,
            &models,
            SectionPos {
                x: 250,
                y: 12,
                z: 0,
            },
        );
        let open_sky = VertexLight::flat(cell_light(15, 0)).sky();
        assert!(!mesh.vertices.is_empty());
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v.unpack_model().sky == open_sky)
        );
    }

    fn empty_chunk(x: i32, z: i32, sky_fill: u8, block_fill: u8) -> ChunkData {
        let mut bytes = vec![0x2c];
        write_i32(&mut bytes, x);
        write_i32(&mut bytes, z);
        write_var_int(&mut bytes, 0);
        let mut data = Vec::new();
        for _ in 0..Dimension::OVERWORLD.sections() {
            write_i16(&mut data, 0);
            write_u8(&mut data, 0);
            write_var_int(&mut data, 0);
            write_u8(&mut data, 0);
            write_var_int(&mut data, 0);
        }
        write_var_int(&mut bytes, data.len() as i32);
        bytes.extend_from_slice(&data);
        write_var_int(&mut bytes, 0);

        let mask = 1i64 << 1;
        write_var_int(&mut bytes, 1);
        write_i64(&mut bytes, mask);
        write_var_int(&mut bytes, 1);
        write_i64(&mut bytes, mask);
        write_var_int(&mut bytes, 0);
        write_var_int(&mut bytes, 0);

        write_var_int(&mut bytes, 1);
        write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
        bytes.extend(std::iter::repeat_n(
            (sky_fill << 4) | sky_fill,
            LIGHT_ARRAY_BYTES,
        ));

        write_var_int(&mut bytes, 1);
        write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
        bytes.extend(std::iter::repeat_n(
            (block_fill << 4) | block_fill,
            LIGHT_ARRAY_BYTES,
        ));

        ChunkData::decode(&bytes).unwrap()
    }

    #[test]
    fn light_blended_in_whole_numbers_is_what_floats_give() {
        let lights = [0x2_F010, 0x8_00F0, 0x0_3C78, 0x4_F0F0].map(VertexLight);
        for u in 0..=128u8 {
            for v in 0..=128u8 {
                let (x, y) = (f32::from(u) / 128.0, f32::from(v) / 128.0);
                let weights = [(1.0 - x) * (1.0 - y), x * (1.0 - y), (1.0 - x) * y, x * y];
                let expected = |part: fn(VertexLight) -> u32| {
                    let sum: f32 = lights
                        .iter()
                        .zip(weights)
                        .map(|(light, weight)| weight * part(*light) as f32)
                        .sum();
                    sum.round() as u32
                };
                let got = blend(&lights, [u, v]);
                assert_eq!(
                    [got.sky(), got.block(), got.occlusion()],
                    [
                        expected(VertexLight::sky),
                        expected(VertexLight::block),
                        expected(VertexLight::occlusion),
                    ],
                    "{u} {v}"
                );
            }
        }
    }

    #[test]
    fn a_vertex_carries_the_shading_of_four_occluders_as_seven() {
        assert_eq!(VertexLight(0x8_1020).word(), 0x7_1020);
        assert_eq!(VertexLight(0x6_1020).word(), 0x6_1020);
    }

    #[test]
    fn meshes_v774_blocks_culls_across_chunks_and_separates_passes() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        let assets = sample_assets();
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&empty_chunk(0, 0, 12, 5)).unwrap();
        world.load_chunk(&empty_chunk(1, 0, 15, 0)).unwrap();

        assert!(world.set_block(14, -64, 4, 1));
        assert!(world.set_block(15, -64, 4, 1));
        assert!(world.set_block(16, -64, 4, 1));
        assert!(world.set_block(2, -62, 2, 2));
        assert!(world.set_block(5, -62, 5, 3));

        let mut mesher = MesherV774::with_settings(TerrainSettings {
            smooth_lighting: 0,
            fancy: true,
            ..TerrainSettings::default()
        });
        let bottom = SectionPos { x: 0, y: -4, z: 0 };
        let mesh = mesher.mesh_section(&world, &reg, &models, bottom);
        assert_eq!(mesh.blocks.capacity(), 0);

        assert_eq!(mesh.counts[PASS_OPAQUE], 9 * 4);
        assert_eq!(mesh.counts[PASS_CUTOUT], 6 * 4);
        // A lone water source: the top and four sides from both sides, and the bottom.
        assert_eq!(mesh.counts[PASS_TRANSLUCENT], 11 * 4);
        assert!(mesh.vertices.iter().all(|v| v.is_model()));
        assert!(mesh.connectivity.connects(0, 1));

        let counts = mesh.face_counts[PASS_OPAQUE];
        let slot = (0..FACE_SLOTS)
            .find(|&slot| counts[layout_position(PASS_OPAQUE, slot)] > 0)
            .unwrap();
        let start: u32 = counts[..layout_position(PASS_OPAQUE, slot)].iter().sum();
        let first = mesh.opaque()[start as usize].unpack_model();
        assert_eq!(first.sky, 12 * 16);
        assert_eq!(first.block, 5 * 16);

        let columns = mesh_column(&mut mesher, &world, &reg, &models, 0, 0);
        assert_eq!(columns.len(), 1);
        assert_eq!(columns[0].0, bottom);
    }

    /// How many faces a pair of blocks of these states shows, beside or on top of each other.
    fn pair_faces(first: u32, second: u32, on_top: bool) -> u32 {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:glass": {"states": [{"id": 1, "default": true}]},
            "minecraft:copper_grate": {"states": [
                {"id": 2, "default": true, "properties": {"waterlogged": "false"}},
                {"id": 3, "properties": {"waterlogged": "true"}}
            ]},
            "minecraft:mangrove_roots": {"states": [{"id": 4, "default": true}]},
            "minecraft:oak_leaves": {"states": [{"id": 5, "default": true}]},
            "minecraft:water": {"states": [{"id": 6, "default": true, "properties": {"level": "0"}}]},
            "minecraft:glass_pane": {"states": [{"id": 7, "default": true}]},
            "minecraft:red_stained_glass_pane": {"states": [{"id": 8, "default": true}]},
            "minecraft:iron_bars": {"states": [{"id": 9, "default": true}]},
            "minecraft:copper_bars": {"states": [{"id": 10, "default": true}]}
        }"#;
        let reg = BlockRegistry::from_blocks_report(report).unwrap();
        let mut assets = sample_assets();
        for name in [
            "glass",
            "copper_grate",
            "mangrove_roots",
            "glass_pane",
            "red_stained_glass_pane",
            "iron_bars",
            "copper_bars",
        ] {
            assets.insert(
                format!("assets/minecraft/blockstates/{name}.json"),
                br#"{"variants": {"": {"model": "minecraft:block/oak_leaves"}}}"#.to_vec(),
            );
        }
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&empty_chunk(0, 0, 15, 0)).unwrap();
        assert!(world.set_block(5, -62, 5, first));
        let [x, y] = if on_top { [5, -61] } else { [6, -62] };
        assert!(world.set_block(x, y, 5, second));
        let mut mesher = MesherV774::with_settings(TerrainSettings::default());
        let mesh = mesher.mesh_section(&world, &reg, &models, SectionPos { x: 0, y: -4, z: 0 });
        // Glass is blended. The water in state 3 is no face of the pair.
        let blended = if second == 3 {
            0
        } else {
            mesh.counts[PASS_TRANSLUCENT]
        };
        (mesh.counts[PASS_CUTOUT] + blended) / 4
    }

    #[test]
    fn some_see_through_blocks_leave_out_the_faces_between_them() {
        for on_top in [false, true] {
            assert_eq!(pair_faces(1, 1, on_top), 10);
            assert_eq!(pair_faces(2, 3, on_top), 10);
            assert_eq!(pair_faces(5, 5, on_top), 12);
            assert_eq!(pair_faces(1, 5, on_top), 12);
        }
        assert_eq!(pair_faces(4, 4, true), 10);
        assert_eq!(pair_faces(4, 4, false), 12);
    }

    /// `1.21.11-shots-inner-sides/g_panes`, oracle run 52833057218. The test's blocks are cubes.
    #[test]
    fn panes_and_bars_leave_out_the_ends_between_them() {
        for same in [7, 8, 9, 10] {
            assert_eq!(pair_faces(same, same, false), 10, "{same}");
        }
        // Iron bars and copper bars.
        assert_eq!(pair_faces(9, 10, false), 10);
        // Another colour, and bars beside a pane.
        for (first, second) in [(7, 8), (8, 7), (9, 7), (7, 9)] {
            assert_eq!(pair_faces(first, second, false), 12, "{first} {second}");
        }
    }

    const FLUID_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:water": {"states": [
            {"id": 2, "default": true, "properties": {"level": "0"}},
            {"id": 3, "properties": {"level": "3"}},
            {"id": 4, "properties": {"level": "8"}}
        ]}
    }"#;

    fn fluid_vertices(blocks: &[([i32; 3], u32)]) -> (ModelSetV774, Vec<ModelVertexFields>) {
        fluid_vertices_in(FLUID_REPORT, blocks)
    }

    fn fluid_vertices_in(
        report: &[u8],
        blocks: &[([i32; 3], u32)],
    ) -> (ModelSetV774, Vec<ModelVertexFields>) {
        let reg = BlockRegistry::from_blocks_report(report).unwrap();
        let assets = sample_assets();
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&empty_chunk(0, 0, 15, 0)).unwrap();
        for &([x, y, z], state) in blocks {
            assert!(world.set_block(x, y, z, state));
        }
        let mut mesher = MesherV774::with_settings(TerrainSettings {
            smooth_lighting: 0,
            fancy: true,
            ..TerrainSettings::default()
        });
        let mesh = mesher.mesh_section(&world, &reg, &models, SectionPos { x: 0, y: -4, z: 0 });
        let start = (mesh.counts[PASS_OPAQUE] + mesh.counts[PASS_CUTOUT]) as usize;
        let end = start + mesh.counts[PASS_TRANSLUCENT] as usize;
        let vertices = mesh.vertices[start..end]
            .iter()
            .map(|v| v.unpack_model())
            .collect();
        (models, vertices)
    }

    fn edge(cell: u32) -> u32 {
        cell * MODEL_UNITS + MODEL_BIAS
    }

    #[test]
    fn flowing_water_slopes_down_from_the_source_with_the_flow_tile() {
        let (models, vertices) = fluid_vertices(&[
            ([5, -63, 5], 1),
            ([6, -63, 5], 1),
            ([5, -62, 5], 2),
            ([6, -62, 5], 3),
        ]);
        let [_, flowing] = models.fluid_tiles(false);
        let tops: Vec<_> = vertices.iter().filter(|v| v.shade == 0).collect();
        assert!(tops.iter().all(|v| v.tile == u32::from(flowing)));
        let height = |x: u32| {
            tops.iter()
                .filter(|v| v.x == x)
                .map(|v| v.y - edge(2))
                .max()
                .unwrap()
        };
        let (source_side, flowing_side) = (height(edge(5)), height(edge(7)));
        assert!(flowing_side < source_side, "{flowing_side} {source_side}");
        assert!(source_side <= MODEL_UNITS * 8 / 9 + 1);
        let sides: Vec<_> = vertices.iter().filter(|v| v.shade >= 2).collect();
        assert!(!sides.is_empty());
        assert!(sides.iter().all(|v| v.tile == u32::from(flowing)));
    }

    #[test]
    fn water_stays_high_beside_the_blocks_that_hold_it_up() {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:water": {"states": [{"id": 1, "default": true, "properties": {"level": "0"}}]},
            "minecraft:stone": {"states": [{"id": 2, "default": true}]},
            "minecraft:glass": {"states": [{"id": 3, "default": true}]},
            "minecraft:oak_leaves": {"states": [{"id": 4, "default": true}]},
            "minecraft:oak_sign": {"states": [{"id": 5, "default": true}]},
            "minecraft:torch": {"states": [{"id": 6, "default": true}]},
            "minecraft:white_candle": {"states": [{"id": 7, "default": true}]},
            "minecraft:amethyst_cluster": {"states": [{"id": 8, "default": true}]}
        }"#;
        let around = |beside: u32| {
            let mut blocks = vec![([5, -62, 5], 1)];
            for (x, z) in (4..7).flat_map(|x| (4..7).map(move |z| (x, z))) {
                if (x, z) != (5, 5) {
                    blocks.push(([x, -62, z], beside));
                }
            }
            fluid_vertices_in(report, &blocks)
        };
        let source = MODEL_UNITS * 8 / 9;
        for (beside, kept_up) in [
            (0, false),
            (2, true),
            (3, true),
            (4, true),
            (5, true),
            (6, false),
            (7, false),
            (8, true),
        ] {
            let (_, vertices) = around(beside);
            let top = vertices.iter().filter(|v| v.shade == 0);
            let lowest = top.map(|v| v.y - edge(2)).min().unwrap();
            assert_eq!(lowest + 1 >= source, kept_up, "{beside}: {lowest}");
        }
        // Glass and leaves: the still overlay, seen from outside only. A sign: both ways.
        for (beside, faces, overlay) in [(2, 0, false), (3, 4, true), (4, 4, true), (5, 8, false)] {
            let (models, vertices) = around(beside);
            let sides: Vec<_> = vertices.iter().filter(|v| v.shade >= 2).collect();
            assert_eq!(sides.len(), faces * 4, "{beside}");
            let tile = if overlay {
                models.water_overlay()
            } else {
                models.fluid_tiles(false)[1]
            };
            assert!(sides.iter().all(|v| v.tile == u32::from(tile)), "{beside}");
        }
    }

    /// `1.21.11-shots-water-edge-settled`: the surface goes on across a waterlogged block.
    #[test]
    fn water_flows_on_into_a_waterlogged_block() {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:water": {"states": [
                {"id": 1, "default": true, "properties": {"level": "0"}},
                {"id": 2, "properties": {"level": "3"}}
            ]},
            "minecraft:oak_fence": {"states": [
                {"id": 3, "default": true, "properties": {"waterlogged": "true"}}
            ]}
        }"#;
        let surface = |logged: u32| {
            let (_, vertices) =
                fluid_vertices_in(report, &[([5, -62, 5], 2), ([6, -62, 5], logged)]);
            let mut tops: Vec<_> = vertices
                .iter()
                .filter(|v| v.shade == 0)
                .map(|v| [v.x, v.y, v.z, v.tile])
                .collect();
            tops.sort();
            let between = vertices
                .iter()
                .filter(|v| v.shade >= 4 && v.x == edge(6))
                .count();
            (tops, between)
        };
        assert_eq!(surface(3), surface(1));
        assert_eq!(surface(3).1, 0);
    }

    #[test]
    fn falling_water_under_more_water_fills_its_cell() {
        let (_, vertices) = fluid_vertices(&[([5, -62, 5], 4), ([5, -61, 5], 2)]);
        let column: Vec<_> = vertices
            .iter()
            .filter(|v| v.shade >= 2 && v.y <= edge(3) && v.y >= edge(2))
            .collect();
        assert!(column.iter().any(|v| v.y == edge(3)));
        assert!(
            !vertices
                .iter()
                .any(|v| v.shade == 0 && v.y > edge(2) && v.y < edge(3))
        );
    }

    #[test]
    fn smooth_lighting_and_fast_leaves_work_on_v774_sections() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        let assets = sample_assets();
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&empty_chunk(0, 0, 10, 2)).unwrap();

        assert!(world.set_block(4, -63, 4, 2));
        assert!(world.set_block(5, -63, 4, 2));

        let mut mesher = MesherV774::with_settings(TerrainSettings {
            smooth_lighting: 2,
            fancy: false,
            ..TerrainSettings::default()
        });
        let mesh = mesher.mesh_section(&world, &reg, &models, SectionPos { x: 0, y: -4, z: 0 });
        assert_eq!(mesh.counts[PASS_OPAQUE], 10 * 4);
        assert_eq!(mesh.counts[PASS_CUTOUT], 0);
    }

    /// Occlusion, in tenths, at the four corners of the top of the floor block at local
    /// (5, 1, 5), keyed by which end of x and z each corner is on.
    fn floor_corners(floor: u32, walls: &[[i32; 3]]) -> HashMap<(bool, bool), u32> {
        floor_corners_at(5, floor, walls)
    }

    /// Like [`floor_corners`] with the floor block and its walls moved along x, to `column`.
    fn floor_corners_at(column: i32, floor: u32, walls: &[[i32; 3]]) -> HashMap<(bool, bool), u32> {
        let walls: Vec<_> = walls.iter().map(|&at| (at, 1)).collect();
        floor_corners_among(true, column, floor, &walls)
    }

    /// Like [`floor_corners_at`] with walls of any block state, and see-through leaves on or off.
    fn floor_corners_among(
        fancy: bool,
        column: i32,
        floor: u32,
        walls: &[([i32; 3], u32)],
    ) -> HashMap<(bool, bool), u32> {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:glowstone": {"states": [{"id": 2, "default": true}]},
            "minecraft:oak_leaves": {"states": [{"id": 3, "default": true}]}
        }"#;
        let reg = BlockRegistry::from_blocks_report(report).unwrap();
        let mut assets = sample_assets();
        assets.insert(
            "assets/minecraft/blockstates/glowstone.json".to_string(),
            br#"{"variants": {"": {"model": "minecraft:block/stone"}}}"#.to_vec(),
        );
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        for x in 0..2 {
            world.load_chunk(&empty_chunk(x, 0, 15, 0)).unwrap();
        }
        assert!(world.set_block(column, -63, 5, floor));
        for &([x, y, z], state) in walls {
            assert!(world.set_block(x + column - 5, y, z, state));
        }
        let mut mesher = MesherV774::with_settings(TerrainSettings {
            smooth_lighting: 2,
            fancy,
            ..TerrainSettings::default()
        });
        let mesh = mesher.mesh_section(&world, &reg, &models, SectionPos { x: 0, y: -4, z: 0 });
        let west = edge(column as u32);
        mesh.vertices
            .iter()
            .map(|v| v.unpack_model())
            .filter(|v| v.shade == 0 && v.y == edge(2))
            .filter(|v| [west, west + MODEL_UNITS].contains(&v.x))
            .filter(|v| [edge(5), edge(6)].contains(&v.z))
            .map(|v| ((v.x != west, v.z == edge(6)), v.ao))
            .collect()
    }

    #[test]
    fn floor_corners_darken_beside_walls_in_fifths() {
        let corners = floor_corners(1, &[[4, -62, 5]]);
        assert_eq!(corners[&(false, false)], 2);
        assert_eq!(corners[&(false, true)], 2);
        assert_eq!(corners[&(true, false)], 0);
        assert_eq!(
            floor_corners(1, &[[4, -62, 5], [4, -62, 4]])[&(false, false)],
            4
        );
    }

    #[test]
    fn the_sides_of_a_shining_block_have_its_own_light() {
        for level in [15, 13, 9] {
            let shining = (0..30_000)
                .find(|&state| LightTable::get().profile(state).emission == level)
                .unwrap();
            let report = format!(
                r#"{{"minecraft:air": {{"states": [{{"id": 0, "default": true}}]}},
                "minecraft:glowstone": {{"states": [{{"id": {shining}, "default": true}}]}}}}"#
            );
            let reg = BlockRegistry::from_blocks_report(report.as_bytes()).unwrap();
            let mut assets = sample_assets();
            assets.insert(
                "assets/minecraft/blockstates/glowstone.json".to_string(),
                br#"{"variants": {"": {"model": "minecraft:block/stone"}}}"#.to_vec(),
            );
            let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
            let mut world = World::new(Dimension::OVERWORLD);
            world.load_chunk(&empty_chunk(0, 0, 15, 0)).unwrap();
            assert!(world.set_block(5, -63, 5, shining));
            let mut mesher = MesherV774::with_settings(TerrainSettings::default());
            let section = SectionPos { x: 0, y: -4, z: 0 };
            let mesh = mesher.mesh_section(&world, &reg, &models, section);
            assert_eq!(mesh.vertices.len(), 24);
            for vertex in &mesh.vertices {
                assert_eq!(vertex.unpack_model().block, u32::from(level) * 16);
            }
            let mut lone = LoneBlockLight::default();
            let sides = lone.look(&world, &reg, &models, shining, [5, -63, 5], 2);
            assert_eq!(sides.at([0.5; 3], 2, true).block, f32::from(level));
        }
    }

    #[test]
    fn a_diagonal_is_dropped_only_behind_walls_that_go_on_upwards() {
        // Two low walls: the open diagonal is still sampled.
        let low = [[4, -62, 5], [5, -62, 4]];
        assert_eq!(floor_corners(1, &low)[&(false, false)], 4);
        // Walls two high hide it, and the east cell of the face stands in: open here.
        let tall = [[4, -62, 5], [5, -62, 4], [4, -61, 5], [5, -61, 4]];
        assert_eq!(floor_corners(1, &tall)[&(false, false)], 4);
        // With the east wall as one of the two, the stand-in is that wall.
        let east = [[6, -62, 5], [5, -62, 4], [6, -61, 5], [5, -61, 4]];
        assert_eq!(floor_corners(1, &east)[&(true, false)], 6);
    }

    /// A corner of a wall in the canopy of `1.21.11-shots-canopy` (`in_c`, oracle run 52821173911):
    /// leaves on both sides and behind the corner, and beyond the sides leaves or a snow block. The
    /// real client darkens it for all three, with see-through leaves on and off.
    #[test]
    fn leaves_beyond_the_sides_do_not_hide_a_diagonal() {
        const STONE: u32 = 1;
        const LEAVES: u32 = 3;
        let around = [[4, -62, 5], [5, -62, 4], [4, -62, 4]].map(|at| (at, LEAVES));
        for fancy in [true, false] {
            let corner = |beyond: [u32; 2]| {
                let mut walls = around.to_vec();
                walls.extend([([4, -61, 5], beyond[0]), ([5, -61, 4], beyond[1])]);
                floor_corners_among(fancy, 5, 1, &walls)[&(false, false)]
            };
            assert_eq!(corner([LEAVES, LEAVES]), 6);
            assert_eq!(corner([STONE, LEAVES]), 6);
            assert_eq!(corner([LEAVES, STONE]), 6);
            assert_eq!(corner([STONE, STONE]), 4);
        }
    }

    #[test]
    fn corners_at_the_edge_of_a_section_are_shaded_like_any_other() {
        let walls = [[6, -62, 5], [5, -62, 4], [6, -61, 5], [5, -61, 4]];
        let middle = floor_corners(1, &walls);
        assert_eq!(middle.len(), 4);
        assert_eq!(floor_corners_at(15, 1, &walls), middle);
    }

    #[test]
    fn rock_under_rock_has_no_mesh_until_a_hole_opens_beside_it() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        let assets = sample_assets();
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        let dimension = world.dimension;
        for (x, z) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
            world.insert_column(
                x,
                z,
                Column {
                    sections: vec![Section::Uniform(1); dimension.sections()],
                    biomes: vec![BiomeSection::Uniform(0); dimension.sections()],
                    sky_light: vec![LightSection::Uniform(0); dimension.light_sections()],
                    block_light: vec![LightSection::Uniform(0); dimension.light_sections()],
                    block_entities: Default::default(),
                },
            );
        }
        let mut mesher = MesherV774::new();
        let pos = SectionPos { x: 0, y: 0, z: 0 };
        let buried = mesher.mesh_section(&world, &reg, &models, pos);
        assert!(buried.is_empty());
        assert_eq!(buried.connectivity, Connectivity::CLOSED);

        assert!(world.set_block(16, 5, 5, 0));
        let beside = mesher.mesh_section(&world, &reg, &models, pos);
        assert_eq!(beside.counts, [4, 0, 0]);
        assert_eq!(beside.connectivity, Connectivity::CLOSED);
    }

    #[test]
    fn a_lone_block_blends_the_light_but_has_no_corner_shading() {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]}
        }"#;
        let reg = BlockRegistry::from_blocks_report(report).unwrap();
        let assets = sample_assets();
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&empty_chunk(0, 0, 12, 0)).unwrap();
        for at in [[4, -62, 5], [4, -62, 4]] {
            assert!(world.set_block(at[0], at[1], at[2], 1));
        }
        let mut light = LoneBlockLight::default();
        let walled = light.look(&world, &reg, &models, 1, [5, -63, 5], 2);
        for x in [0.0, 0.5, 1.0] {
            let lit = walled.at([x, 1.0, 1.0], 0, true);
            assert_eq!((lit.sky, lit.block), (12.0, 0.0), "{x}");
        }
        // The section above the lit one is brighter: the light rises toward it.
        let edge = light.look(&world, &reg, &models, 1, [5, -49, 5], 2);
        let [low, middle, high] = [0.0, 0.5, 1.0].map(|y| edge.at([1.0, y, 0.5], 4, true).sky);
        assert!(low < middle && middle < high, "{low} {middle} {high}");
        let flat = light.look(&world, &reg, &models, 1, [5, -49, 5], 0);
        assert_eq!(flat.at([1.0, 1.0, 0.5], 4, true).sky, 12.0);
    }

    #[test]
    fn a_block_that_gives_light_has_no_corner_shading() {
        let corners = floor_corners(2, &[[4, -62, 5], [4, -62, 4]]);
        assert!(corners.values().all(|&ao| ao == 0), "{corners:?}");
    }

    /// Timing only: `cargo test -p mako-render --release mesh_speed -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing"]
    fn mesh_speed() {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:dirt": {"states": [{"id": 2, "default": true}]},
            "minecraft:grass_block": {"states": [{"id": 3, "default": true}]},
            "minecraft:short_grass": {"states": [{"id": 4, "default": true}]},
            "minecraft:poppy": {"states": [{"id": 5, "default": true}]},
            "minecraft:stone_slab": {"states": [{"id": 6, "default": true}]},
            "minecraft:snow": {"states": [{"id": 7, "default": true}]},
            "minecraft:stone_stairs": {"states": [{"id": 8, "default": true}]}
        }"#;
        let reg = BlockRegistry::from_blocks_report(report).unwrap();
        let mut files = sample_assets();
        let part = |low: [u8; 3], high: [u8; 3]| {
            let side = |name: &str, at_edge: bool| {
                let cull = if at_edge {
                    format!(r#", "cullface": "{name}""#)
                } else {
                    String::new()
                };
                format!(r##""{name}": {{"texture": "#all"{cull}}}"##)
            };
            let sides = [
                side("down", low[1] == 0),
                side("up", high[1] == 16),
                side("north", low[2] == 0),
                side("south", high[2] == 16),
                side("west", low[0] == 0),
                side("east", high[0] == 16),
            ];
            format!(
                r#"{{"from": {low:?}, "to": {high:?}, "faces": {{{}}}}}"#,
                sides.join(", ")
            )
        };
        for (name, parts) in [
            ("stone_slab", vec![part([0; 3], [16, 8, 16])]),
            ("snow", vec![part([0; 3], [16, 4, 16])]),
            (
                "stone_stairs",
                vec![part([0; 3], [16, 8, 16]), part([8, 8, 0], [16; 3])],
            ),
        ] {
            files.insert(
                format!("assets/minecraft/blockstates/{name}.json"),
                format!(r#"{{"variants": {{"": {{"model": "minecraft:block/{name}"}}}}}}"#)
                    .into_bytes(),
            );
            files.insert(
                format!("assets/minecraft/models/block/{name}.json"),
                format!(
                    r#"{{"textures": {{"all": "minecraft:block/stone"}}, "elements": [{}]}}"#,
                    parts.join(", ")
                )
                .into_bytes(),
            );
        }
        for name in ["stone", "dirt", "grass_block"] {
            let model = format!(r#"{{"model": "minecraft:block/{name}""#);
            files.insert(
                format!("assets/minecraft/blockstates/{name}.json"),
                format!(
                    r#"{{"variants": {{"": [{model}}}, {model}, "y": 90}}, {model}, "y": 180}}, {model}, "y": 270}}]}}}}"#
                )
                .into_bytes(),
            );
            files.insert(
                format!("assets/minecraft/models/block/{name}.json"),
                format!(
                    r#"{{"parent": "minecraft:block/cube_all", "textures": {{"all": "minecraft:block/{name}"}}}}"#
                )
                .into_bytes(),
            );
        }
        let cross = r##"{"ambientocclusion": false, "textures": {"particle": "#cross"}, "elements": [
            {"from": [1, 0, 8], "to": [15, 16, 8], "faces": {"north": {"texture": "#cross"}, "south": {"texture": "#cross"}}},
            {"from": [8, 0, 1], "to": [8, 16, 15], "faces": {"west": {"texture": "#cross"}, "east": {"texture": "#cross"}}}]}"##;
        files.insert(
            "assets/minecraft/models/block/cross.json".into(),
            cross.into(),
        );
        for name in ["short_grass", "poppy"] {
            files.insert(
                format!("assets/minecraft/blockstates/{name}.json"),
                format!(r#"{{"variants": {{"": {{"model": "minecraft:block/{name}"}}}}}}"#)
                    .into_bytes(),
            );
            files.insert(
                format!("assets/minecraft/models/block/{name}.json"),
                format!(
                    r#"{{"parent": "minecraft:block/cross", "textures": {{"cross": "minecraft:block/{name}"}}}}"#
                )
                .into_bytes(),
            );
        }
        let models = ModelSetV774::build(&reg, &mut |p| files.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        for cx in -1..=1 {
            for cz in -1..=1 {
                world.load_chunk(&empty_chunk(cx, cz, 15, 0)).unwrap();
            }
        }
        // Solid stone under a grass plain with flowers: sections -4 and -3.
        for x in -16..32 {
            for z in -16..32 {
                for y in -64..-48 {
                    assert!(world.set_block(x, y, z, 1));
                }
                for y in -48..-44 {
                    assert!(world.set_block(x, y, z, 2));
                }
                assert!(world.set_block(x, -44, z, 3));
                let plant = match (x * 7 + z * 13).rem_euclid(9) {
                    0 | 1 => 4,
                    2 => 5,
                    _ => 0,
                };
                assert!(world.set_block(x, -43, z, plant));
                // Eight floors of slabs, snow and stairs in section -2.
                for floor in 0..8 {
                    let block = [6, 7, 8, 6]
                        [(x.div_euclid(4) + z.div_euclid(4) + floor).rem_euclid(4) as usize];
                    assert!(world.set_block(x, -32 + floor * 2, z, 1));
                    assert!(world.set_block(x, -31 + floor * 2, z, block));
                }
            }
        }
        let mut mesher = MesherV774::with_settings(TerrainSettings::default());
        for (label, section) in [
            ("stone", -4),
            ("grass plain", -3),
            ("slabs, stairs, snow", -2),
        ] {
            let pos = SectionPos {
                x: 0,
                y: section,
                z: 0,
            };
            let rounds: Vec<f64> = (0..7)
                .map(|_| {
                    let start = std::time::Instant::now();
                    for _ in 0..3000 {
                        std::hint::black_box(mesher.mesh_section(&world, &reg, &models, pos));
                    }
                    start.elapsed().as_secs_f64() * 1e6 / 3000.0
                })
                .collect();
            let mut sorted = rounds.clone();
            sorted.sort_by(f64::total_cmp);
            println!(
                "mesh {label}: median {:.2} us, rounds {rounds:.2?}",
                sorted[3]
            );
        }
    }
}
