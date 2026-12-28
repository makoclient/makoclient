//! A plain mesher for the tests: one cell and one face at a time, straight from the world, the
//! way the mesher worked before it looked at whole rows. Both must give the same mesh.

use super::tinter::rgb_distance;
use super::*;
use crate::biome_colors::Kind;
use mako_world::light::{MAX_LIGHT, light_tables};
use mako_world::{Column, ColumnPos};

const AIR: BlockState = BlockState::AIR;
const STONE: BlockState = BlockState::new(1, 0);

struct Reference<'a> {
    world: &'a World,
    corner: [i32; 3],
    states: Box<[BlockState; PAD_VOLUME]>,
    light: Vec<u8>,
    settings: TerrainSettings,
    colors: &'static BiomeColors,
    palette: Vec<u32>,
    lists: Lists,
}

fn is_leaves(state: BlockState) -> bool {
    matches!(state.id(), 18 | 161)
}

fn max_light(a: u8, b: u8) -> u8 {
    ((a >> 4).max(b >> 4) << 4) | (a & 15).max(b & 15)
}

fn flat(level: u8) -> VertexLight {
    VertexLight {
        sky: u32::from(level >> 4) * 16,
        block: u32::from(level & 15) * 16,
        ao: 0,
    }
}

impl<'a> Reference<'a> {
    fn new(
        world: &'a World,
        pos: SectionPos,
        settings: TerrainSettings,
        colors: &'static BiomeColors,
    ) -> Self {
        let corner = [pos.x, pos.y, pos.z].map(|c| c * SECTION_SIZE as i32);
        let mut states = Box::new([AIR; PAD_VOLUME]);
        let mut light = Vec::with_capacity(PAD_VOLUME);
        for (i, state) in states.iter_mut().enumerate() {
            let x = corner[0] + (i % PAD) as i32 - 1;
            let y = corner[1] + (i / PAD_LAYER) as i32 - 1;
            let z = corner[2] + (i / PAD % PAD) as i32 - 1;
            *state = world.block(x, y, z);
            let section = world.section(SectionPos {
                x: x >> 4,
                y: y >> 4,
                z: z >> 4,
            });
            light.push(match section {
                Some(_) => world.sky_light_at(x, y, z) << 4 | world.block_light_at(x, y, z),
                None => {
                    let shaded = world.absent_section_sky(x, y, z);
                    shaded.unwrap_or(world.default_sky_light()) << 4
                }
            });
        }
        Self {
            world,
            corner,
            states,
            light,
            settings,
            colors,
            palette: vec![WHITE_TINT],
            lists: Default::default(),
        }
    }

    fn info(&self, i: usize) -> &'static StateRender {
        render_tables().state(self.states[i])
    }

    fn hides(&self, i: usize) -> bool {
        self.info(i).occludes || (!self.settings.fancy && is_leaves(self.states[i]))
    }

    fn cell(&self, i: usize) -> (u8, bool) {
        let occludes = self.info(i).occludes;
        let shades = occludes || is_leaves(self.states[i]);
        let own = self.light[i];
        if occludes || light_tables().opacity(self.states[i]) < MAX_LIGHT {
            return (own, shades);
        }
        let light = FACE_OFFSETS.iter().fold(own, |best, offset| {
            self.light
                .get(i.wrapping_add_signed(*offset))
                .map_or(best, |light| max_light(best, *light))
        });
        (light, shades)
    }

    fn face_lights(&self, n: usize, face: usize, smooth: u8) -> [VertexLight; 4] {
        if smooth == 0 {
            return [flat(self.cell(n).0); 4];
        }
        let [t1, t2] = FACE_TANGENTS[face];
        let at = |a: usize, b: usize| {
            self.cell(n.wrapping_add_signed((a as isize - 1) * t1 + (b as isize - 1) * t2))
        };
        let (centre, centre_shades) = at(1, 1);
        FACE_CORNER_SLOTS[face].map(|[a, b]| {
            let (side, other) = (at(a, 1), at(1, b));
            let far = if side.1 && other.1 { side } else { at(a, b) };
            let mut sky = u32::from(centre >> 4);
            let mut block = u32::from(centre & 15);
            for (light, _) in [side, other, far] {
                let light = if light == 0 { centre } else { light };
                sky += u32::from(light >> 4);
                block += u32::from(light & 15);
            }
            let ao = [centre_shades, side.1, other.1, far.1].map(u32::from);
            VertexLight {
                sky: sky * 4,
                block: block * 4,
                ao: if smooth >= 2 { ao.iter().sum() } else { 0 },
            }
        })
    }

    fn intern(&mut self, color: u32) -> u32 {
        if let Some(slot) = self.palette.iter().position(|c| *c == color) {
            return slot as u32;
        }
        if self.palette.len() < PALETTE_SIZE {
            self.palette.push(color);
            return self.palette.len() as u32 - 1;
        }
        (1..PALETTE_SIZE)
            .min_by_key(|slot| rgb_distance(self.palette[*slot], color))
            .map_or(0, |slot| slot as u32)
    }

    fn tint(&mut self, kind: u8, at: [i32; 3]) -> u32 {
        let blended = match kind {
            tint::NONE => return 0,
            tint::GRASS => Kind::Grass,
            tint::FOLIAGE => Kind::Foliage,
            tint::WATER => Kind::Water,
            fixed => return self.intern(pack_rgb(tint::color(fixed))),
        };
        let color = self.colors.blended(blended, at, |x, z| {
            self.world
                .column(ColumnPos {
                    x: x >> 4,
                    z: z >> 4,
                })
                .and_then(|column| column.biomes.as_ref())
                .map_or(mako_world::biome::PLAINS, |biomes| {
                    biomes[((z & 15) * 16 + (x & 15)) as usize]
                })
        });
        self.intern(pack_rgb(color))
    }

    fn heights(&self, i: usize) -> [[u32; 2]; 2] {
        let group = self.info(i).group;
        let same = |cell: usize| self.info(cell).group == group;
        [-1, 1].map(|x: isize| {
            [-PAD_ROW, PAD_ROW].map(|z| {
                let cells = [0, x, z, x + z].map(|offset| i.wrapping_add_signed(offset));
                if cells.iter().any(|&c| same(c) && same(c + PAD_LAYER)) {
                    return FULL;
                }
                let (mut depth, mut weight) = (0.0f32, 0.0f32);
                for cell in cells {
                    let meta = self.states[cell].meta();
                    let (part, w) = match (same(cell), meta) {
                        (true, 0 | 8..=15) => (1.0 / 9.0, 10.0),
                        (true, _) => (f32::from(meta + 1) / 9.0, 1.0),
                        (false, _) if self.info(cell).occludes => continue,
                        (false, _) => (1.0, 1.0),
                    };
                    depth += part * w;
                    weight += w;
                }
                ((1.0 - depth / weight) * 16.0).round() as u32
            })
        })
    }

    fn paint(&mut self, i: usize, models: Option<&'static ModelSet>) {
        let state = self.states[i];
        let info = self.info(i);
        let origin = [i % PAD - 1, i / PAD_LAYER - 1, i / PAD % PAD - 1].map(|c| c as u32);
        let at: [i32; 3] = std::array::from_fn(|axis| self.corner[axis] + origin[axis] as i32);
        let smooth = self.settings.smooth_lighting;
        let fast_leaves = !self.settings.fancy && is_leaves(state);
        let pass = match info.kind {
            RenderKind::Air => return,
            RenderKind::Unsupported => {
                if let Some(set) = models {
                    self.paint_model(i, origin, at, set);
                }
                return;
            }
            RenderKind::Cross => {
                let (tile, kind) = cross_look(render_tables(), &self.states, i, info);
                let tint = self.tint(kind, at);
                let offset = if has_plant_offset(state.id()) {
                    plant_offset(at[0], at[2])
                } else {
                    [0, 0]
                };
                let light = flat(self.cell(i).0);
                let list = &mut self.lists[PASS_CUTOUT][FACE_CROSS as usize];
                emit_cross((tile, tint), origin, offset, light, list);
                return;
            }
            RenderKind::Solid => PASS_OPAQUE,
            RenderKind::Cutout if fast_leaves => PASS_OPAQUE,
            RenderKind::Cutout => PASS_CUTOUT,
            RenderKind::Translucent => PASS_TRANSLUCENT,
        };
        let turns = self.settings.alternate_blocks && matches!(state.id(), 2 | 3 | 12);
        let (tops, flow) = if info.liquid {
            let states = &self.states;
            let flow = flow::flow_vector(|dx, dy, dz| {
                states[i.wrapping_add_signed(cell_offset(dx, dy, dz))]
            });
            (self.heights(i), flow)
        } else {
            ([[FULL; 2]; 2], (0, 0))
        };
        let lowered = tops.iter().flatten().any(|height| *height < FULL);
        for face in 0..FACES {
            let n = i.wrapping_add_signed(FACE_OFFSETS[face]);
            if (self.hides(n) && !(face == 0 && lowered))
                || (info.group != 0 && info.group == self.info(n).group)
            {
                continue;
            }
            let between_leaves =
                self.settings.fancy && is_leaves(state) && is_leaves(self.states[n]);
            if between_leaves && !POSITIVE_FACES[face] {
                continue;
            }
            let lights = self.face_lights(n, face, smooth);
            let tint = self.tint(info.tint[face], at);
            if face == 0 && flow != (0, 0) {
                let list = &mut self.lists[pass][FACE_CROSS as usize];
                let look = (tint, flow::flow_angle(flow));
                emit_flowing_top(list, info, origin, &tops, &lights, look);
                continue;
            }
            let slot = if between_leaves {
                FACE_CROSS as usize
            } else {
                face_slot(face, &tops)
            };
            for (corner, c) in FACE_CORNERS[face].iter().enumerate() {
                self.lists[pass][slot].push(PackedVertex::pack(VertexFields {
                    x: (origin[0] + c[0]) * FULL,
                    y: origin[1] * FULL + c[1] * tops[c[0] as usize][c[2] as usize],
                    z: (origin[2] + c[2]) * FULL,
                    corner: corner as u32,
                    face: face as u32,
                    tile: u32::from(info.tex[face]),
                    overlay: u32::from(info.overlay[face]),
                    tint,
                    rotation: if turns && face == 0 {
                        variant_rotation(at[0], at[1], at[2])
                    } else {
                        0
                    },
                    sky: lights[corner].sky,
                    block: lights[corner].block,
                    ao: lights[corner].ao,
                }));
            }
        }
    }

    fn paint_model(&mut self, i: usize, origin: [u32; 3], at: [i32; 3], set: &ModelSet) {
        let state = self.states[i];
        let states = &self.states;
        let neighbour = |dx, dy, dz| states[i.wrapping_add_signed(cell_offset(dx, dy, dz))];
        let pot = || match self.world.tiles.get(at).map(|tile| &tile.data) {
            Some(mako_world::TileData::FlowerPot { contents }) => *contents,
            _ => 0,
        };
        let Some(model) = set.resolve(state, at, neighbour, pot) else {
            return;
        };
        let pass = if model.translucent {
            PASS_TRANSLUCENT
        } else {
            PASS_CUTOUT
        };
        let glows = light_tables().emission(state) > 0;
        let smooth = self.settings.smooth_lighting;
        for quad in set.quads(model) {
            let cull = usize::from(quad.cull);
            if cull < FACES && self.hides(i.wrapping_add_signed(FACE_OFFSETS[cull])) {
                continue;
            }
            let face = usize::from(quad.normal).min(5);
            let edge = if POSITIVE_FACES[face] {
                MODEL_BIAS + MODEL_UNITS
            } else {
                MODEL_BIAS
            };
            let axis = FACE_NORMAL_AXIS[face];
            let flush = quad.corners.iter().all(|c| u32::from(c[axis]) == edge);
            let cell = if flush {
                i.wrapping_add_signed(FACE_OFFSETS[face])
            } else {
                i
            };
            let mixed = (model.ambient_occlusion && smooth > 0 && !glows)
                .then(|| self.face_lights(cell, face, smooth));
            let tint = match model_state::dynamic_tint(state) {
                Some(color) if quad.tint == tint::DYNAMIC => self.intern(pack_rgb(color)),
                _ => self.tint(quad.tint, at),
            };
            for (corner, uv) in quad.corners.iter().zip(&quad.uvs) {
                let light = match &mixed {
                    Some(lights) => interpolate_light(lights, face, corner),
                    None => flat(self.cell(cell).0),
                };
                let [x, y, z]: [u32; 3] =
                    std::array::from_fn(|a| origin[a] * MODEL_UNITS + u32::from(corner[a]));
                self.lists[pass][FACE_CROSS as usize].push(PackedVertex::pack_model(
                    ModelVertexFields {
                        x,
                        y,
                        z,
                        u: u32::from(uv[0]),
                        v: u32::from(uv[1]),
                        tile: u32::from(quad.tile),
                        tint,
                        shade: u32::from(quad.shade),
                        sky: light.sky,
                        block: light.block,
                        ao: light.ao,
                    },
                ));
            }
        }
    }

    fn mesh(mut self, models: Option<&'static ModelSet>) -> SectionMesh {
        let mut open = [0u16; 256];
        for y in 0..SECTION_SIZE {
            for z in 0..SECTION_SIZE {
                for x in 0..SECTION_SIZE {
                    let i = snapshot::pad_index(x, y, z);
                    if !self.hides(i) {
                        open[y * SECTION_SIZE + z] |= 1 << x;
                    }
                    self.paint(i, models);
                }
            }
        }
        let connectivity = Connectivity::from_open_rows(&open, &mut Vec::new());
        let Some((vertices, counts, face_counts)) = pack_lists(&self.lists) else {
            return SectionMesh {
                connectivity,
                ..SectionMesh::default()
            };
        };
        let mut tints = [WHITE_TINT; PALETTE_SIZE];
        tints[..self.palette.len()].copy_from_slice(&self.palette);
        SectionMesh {
            bounds: vertex_bounds(&vertices),
            vertices,
            counts,
            face_counts,
            blocks: Vec::new(),
            connectivity,
            tints,
            sorted: false,
            digest: 0,
        }
    }
}

const PAD_ROW: isize = PAD as isize;

pub(super) fn mesh(
    world: &World,
    pos: SectionPos,
    settings: TerrainSettings,
    colors: &'static BiomeColors,
    models: Option<&'static ModelSet>,
) -> SectionMesh {
    if world.section(pos).is_none_or(|section| section.is_empty()) {
        return SectionMesh::default();
    }
    Reference::new(world, pos, settings, colors).mesh(models)
}

fn hash(at: [i32; 3], seed: u32) -> u32 {
    at.iter().fold(seed, |h, c| {
        let h = (h ^ *c as u32).wrapping_mul(0x9E37_79B1);
        h ^ (h >> 15)
    })
}

/// Blocks of every kind the mesher tells apart, in clumps with stone, air and single blocks
/// between them, on three heights and with some sections and one column missing.
pub(super) fn mixed_world(seed: u32) -> World {
    let blocks = [
        (1, 0),
        (2, 0),
        (3, 0),
        (12, 0),
        (9, 0),
        (9, 0),
        (8, 1),
        (8, 5),
        (8, 7),
        (9, 8),
        (11, 0),
        (10, 3),
        (20, 0),
        (95, 1),
        (95, 2),
        (79, 0),
        (165, 0),
        (18, 0),
        (18, 1),
        (161, 0),
        (52, 0),
        (31, 1),
        (38, 0),
        (175, 2),
        (175, 8),
        (44, 0),
        (50, 5),
        (53, 0),
        (55, 9),
        (85, 0),
        (60, 0),
        (89, 0),
        (166, 0),
        (300, 0),
    ]
    .map(|(id, meta)| BlockState::new(id, meta));
    let pick = |h: u32| blocks[(h >> 8) as usize % blocks.len()];
    let mut world = World::new();
    for (x, z) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
        if (x, z) == (1, -1) {
            continue;
        }
        let mut column = Column::empty();
        let biome = |at: usize| {
            const BIOMES: [u8; 6] = [1, 6, 2, 29, 37, 5];
            let at = at as i32;
            BIOMES[hash([x * 4 + at % 16 / 4, 0, z * 4 + at / 64], seed) as usize % 6]
        };
        column.biomes = (z != 1).then(|| Box::new(std::array::from_fn(biome)));
        world.insert_column(ColumnPos { x, z }, column);
    }
    for x in -16i32..32 {
        for z in -16i32..32 {
            for y in (0i32..16).chain(60..84) {
                let clump = hash([x.div_euclid(6), y.div_euclid(4), z.div_euclid(5)], seed);
                let single = hash([x, y, z], !seed);
                let state = match clump % 8 {
                    0 | 1 => AIR,
                    2 | 3 => pick(clump),
                    4 if single.is_multiple_of(2) => pick(single),
                    5 if single.is_multiple_of(6) => pick(single),
                    6 if single.is_multiple_of(9) => AIR,
                    _ => STONE,
                };
                if state != AIR {
                    world.set_block(x, y, z, state);
                }
            }
        }
    }
    world.compute_light();
    world
}
