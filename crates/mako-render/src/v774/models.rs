use std::collections::HashMap;

use mako_assets::{BlockAtlas, Blockstate, Dir, Variant, bake_variants, blockstate_path};
use mako_world_v774::{BlockRegistry, BlockRenderClass, BlockState};

use super::block_entities;
use crate::mesher::{PASS_CUTOUT, PASS_OPAQUE, PASS_TRANSLUCENT};
use crate::vertex::{MODEL_BIAS, MODEL_FRACTION_BITS, MODEL_NO_SHADE, POS_SCALE};

pub const MAX_V774_TILES: usize = 4096;
pub const NO_CULL: u8 = 6;
const NO_MODEL: u32 = u32::MAX;
const UNITS_PER_STEP: f32 = 8.0;
const UV_STEPS: f32 = 4.0;
const MAX_UV: f32 = 16.0;
const BLOCK_UNITS: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TintKind {
    None,
    Grass,
    Foliage,
    Water,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct V774Quad {
    pub corners: [[u16; 3]; 4],
    pub uvs: [[u8; 2]; 4],
    pub tile: u16,
    pub tint_index: i8,
    pub cull: u8,
    pub shade: u8,
    pub normal: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct V774Model {
    start: u32,
    len: u32,
    box_start: u32,
    box_len: u32,
    pub ambient_occlusion: bool,
    pub pass: u8,
    pub occludes: bool,
    pub is_leaves: bool,
    pub is_liquid: bool,
    pub is_translucent: bool,
    pub tint_kind: TintKind,
    pub particle: u16,
}

#[derive(Debug)]
pub struct ModelSetV774 {
    quads: Vec<V774Quad>,
    boxes: Vec<[[f32; 3]; 2]>,
    models: Vec<V774Model>,
    state_to_model: Vec<u32>,
    textures: Vec<String>,
}

impl Default for ModelSetV774 {
    fn default() -> Self {
        Self::empty()
    }
}

impl ModelSetV774 {
    pub fn empty() -> Self {
        Self {
            quads: Vec::new(),
            boxes: Vec::new(),
            models: Vec::new(),
            state_to_model: Vec::new(),
            textures: vec!["stone".to_string()],
        }
    }

    pub fn build(registry: &BlockRegistry, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Self {
        let mut set = Self {
            quads: Vec::new(),
            boxes: Vec::new(),
            models: Vec::new(),
            state_to_model: vec![NO_MODEL; registry.state_count()],
            textures: vec!["stone".to_string()],
        };
        let mut builder = Builder {
            states: HashMap::new(),
            baked: HashMap::new(),
            tile_map: HashMap::from([("stone".to_string(), 0u16)]),
            entity_models: HashMap::new(),
        };

        for state_id in 0..registry.state_count() as u32 {
            if registry.is_air(state_id) {
                continue;
            }
            let Some(info) = registry.state(state_id) else {
                continue;
            };
            let Some(entry) = registry.block(state_id) else {
                continue;
            };
            let model_idx = if entry.render_class == BlockRenderClass::Liquid {
                let level = info
                    .properties
                    .iter()
                    .find(|(k, _)| k.as_ref() == "level")
                    .map_or("0", |(_, v)| v.as_ref());
                builder.liquid(&mut set, &entry.short_name, level)
            } else if let Some(shape) =
                block_entities::shape_of(&entry.short_name, &info.properties)
            {
                builder.entity_model(&mut set, &entry.short_name, &info.properties, shape)
            } else {
                builder.block_model(
                    &mut set,
                    read,
                    &entry.short_name,
                    entry.render_class,
                    &info.properties,
                )
            };
            if let Some(idx) = model_idx {
                set.state_to_model[state_id as usize] = idx;
            }
        }
        set
    }

    pub fn model(&self, state: BlockState) -> Option<&V774Model> {
        let slot = *self.state_to_model.get(state as usize)?;
        self.models.get(slot as usize)
    }

    pub fn quads(&self, model: &V774Model) -> &[V774Quad] {
        &self.quads[model.start as usize..(model.start + model.len) as usize]
    }

    /// The model's element boxes as `[min, max]` in block units, empty for
    /// liquids.
    pub fn boxes(&self, model: &V774Model) -> &[[[f32; 3]; 2]] {
        &self.boxes[model.box_start as usize..(model.box_start + model.box_len) as usize]
    }

    /// The model's faces as four corners in block units.
    pub fn faces(&self, model: &V774Model) -> impl Iterator<Item = [[f32; 3]; 4]> + '_ {
        let scale = (POS_SCALE << MODEL_FRACTION_BITS) as f32;
        self.quads(model).iter().map(move |quad| {
            quad.corners
                .map(|c| c.map(|v| (f32::from(v) - MODEL_BIAS as f32) / scale))
        })
    }

    pub fn textures(&self) -> &[String] {
        &self.textures
    }

    pub fn model_count(&self) -> usize {
        self.models.len()
    }

    pub fn quad_count(&self) -> usize {
        self.quads.len()
    }

    pub fn tile_table(&self, atlas: &BlockAtlas, fancy: bool) -> Vec<[f32; 4]> {
        let rect = |name: &str| atlas.tiles.get(name).map(|r| [r.u0, r.v0, r.u1, r.v1]);
        let fallback = rect("stone")
            .or_else(|| {
                atlas
                    .tiles
                    .values()
                    .next()
                    .map(|r| [r.u0, r.v0, r.u1, r.v1])
            })
            .unwrap_or([0.0, 0.0, 1.0, 1.0]);
        self.textures
            .iter()
            .map(|name| {
                let chosen = if !fancy && (name.starts_with("leaves_") || name.ends_with("_leaves"))
                {
                    rect(&format!("{name}_opaque")).or_else(|| rect(name))
                } else {
                    rect(name)
                };
                chosen.unwrap_or(fallback)
            })
            .collect()
    }
}

#[derive(Hash, PartialEq, Eq)]
struct BakeKey {
    short_name: String,
    render_class: u8,
    variants: Vec<Variant>,
}

struct Builder {
    states: HashMap<String, Option<Blockstate>>,
    baked: HashMap<BakeKey, Option<u32>>,
    tile_map: HashMap<String, u16>,
    entity_models: HashMap<String, u32>,
}

impl Builder {
    /// A chest or bed, built in code because the game draws it as a block
    /// entity.
    fn entity_model(
        &mut self,
        set: &mut ModelSetV774,
        short_name: &str,
        properties: &[(Box<str>, Box<str>)],
        shape: block_entities::Shape,
    ) -> Option<u32> {
        let key = format!("{short_name}{properties:?}");
        if let Some(&found) = self.entity_models.get(&key) {
            return Some(found);
        }
        let tile = self.tile(set, &shape.texture)?;
        let start = set.quads.len() as u32;
        let texture_units = block_entities::TEXTURE_SIZE / MAX_UV;
        for quad in &shape.quads {
            set.quads.push(V774Quad {
                corners: quad.corners.map(|p| p.map(quantise_position)),
                uvs: quad
                    .uvs
                    .map(|uv| uv.map(|v| quantise_uv(v / texture_units))),
                tile,
                tint_index: -1,
                cull: NO_CULL,
                shade: quad.direction,
                normal: quad.direction,
            });
        }
        let box_start = set.boxes.len() as u32;
        set.boxes.extend(
            shape
                .boxes
                .iter()
                .map(|[lo, hi]| [lo.map(|v| v / BLOCK_UNITS), hi.map(|v| v / BLOCK_UNITS)]),
        );
        let index = set.models.len() as u32;
        set.models.push(V774Model {
            start,
            len: set.quads.len() as u32 - start,
            box_start,
            box_len: set.boxes.len() as u32 - box_start,
            ambient_occlusion: false,
            pass: PASS_CUTOUT as u8,
            occludes: false,
            is_leaves: false,
            is_liquid: false,
            is_translucent: false,
            tint_kind: TintKind::None,
            particle: tile,
        });
        self.entity_models.insert(key, index);
        Some(index)
    }

    fn tile(&mut self, set: &mut ModelSetV774, name: &str) -> Option<u16> {
        if let Some(&id) = self.tile_map.get(name) {
            return Some(id);
        }
        if set.textures.len() >= MAX_V774_TILES {
            log::warn!("v774 block model: no tile left for {name}");
            return None;
        }
        let id = set.textures.len() as u16;
        set.textures.push(name.to_string());
        self.tile_map.insert(name.to_string(), id);
        Some(id)
    }

    fn liquid(&mut self, set: &mut ModelSetV774, short_name: &str, level: &str) -> Option<u32> {
        let is_water = matches!(short_name, "water" | "bubble_column");
        let top = if level == "0" { 14.0 } else { 16.0 };
        let tex = if is_water {
            "water_still"
        } else {
            "lava_still"
        };
        let key = BakeKey {
            short_name: format!("__liquid:{short_name}:{top}"),
            render_class: 4,
            variants: Vec::new(),
        };
        if let Some(found) = self.baked.get(&key) {
            return *found;
        }
        let tile = self.tile(set, tex)?;
        let start = set.quads.len() as u32;
        const LIQUID_CORNERS: [[[f32; 3]; 4]; 6] = [
            [
                [0.0, 1.0, 1.0],
                [1.0, 1.0, 1.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            [
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 0.0, 1.0],
                [0.0, 0.0, 1.0],
            ],
            [
                [1.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            [
                [0.0, 1.0, 1.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
                [1.0, 1.0, 1.0],
            ],
            [
                [1.0, 1.0, 1.0],
                [1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
            ],
            [
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 1.0, 1.0],
            ],
        ];
        for (face_idx, dir) in Dir::ALL.iter().enumerate() {
            let corners = LIQUID_CORNERS[face_idx]
                .map(|p| [p[0] * 16.0, p[1] * top, p[2] * 16.0].map(quantise_position));
            let uvs = [[0, 0], [0, 64], [64, 64], [64, 0]];
            let shade = dir.index() as u8;
            set.quads.push(V774Quad {
                corners,
                uvs,
                tile,
                tint_index: if is_water { 0 } else { -1 },
                cull: shade,
                shade,
                normal: shade,
            });
        }
        let index = set.models.len() as u32;
        set.models.push(V774Model {
            start,
            len: set.quads.len() as u32 - start,
            box_start: set.boxes.len() as u32,
            box_len: 0,
            ambient_occlusion: false,
            pass: if is_water {
                PASS_TRANSLUCENT as u8
            } else {
                PASS_OPAQUE as u8
            },
            occludes: false,
            is_leaves: false,
            is_liquid: true,
            is_translucent: is_water,
            tint_kind: if is_water {
                TintKind::Water
            } else {
                TintKind::None
            },
            particle: tile,
        });
        self.baked.insert(key, Some(index));
        Some(index)
    }

    fn block_model(
        &mut self,
        set: &mut ModelSetV774,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
        short_name: &str,
        render_class: BlockRenderClass,
        properties: &[(Box<str>, Box<str>)],
    ) -> Option<u32> {
        let blockstate = self
            .states
            .entry(short_name.to_string())
            .or_insert_with(|| {
                let parsed = read(&blockstate_path(short_name)).and_then(|b| Blockstate::parse(&b));
                if parsed.is_none() {
                    log::warn!("v774 block model: cannot read blockstate {short_name}");
                }
                parsed
            })
            .as_ref()?;
        let prop_refs: Vec<(&str, &str)> = properties
            .iter()
            .map(|(k, v)| (k.as_ref(), v.as_ref()))
            .collect();
        let resolved = blockstate.resolve(&prop_refs);
        if resolved.is_empty() {
            return None;
        }
        let variants_owned: Vec<Variant> = resolved.iter().map(|v| (*v).clone()).collect();
        let key = BakeKey {
            short_name: short_name.to_string(),
            render_class: render_class as u8,
            variants: variants_owned,
        };
        if let Some(found) = self.baked.get(&key) {
            return *found;
        }
        let baked = bake_variants(read, &resolved);
        let built = baked.map(|baked_model| {
            let start = set.quads.len() as u32;
            for quad in &baked_model.quads {
                let Some(tile) = self.tile(set, &quad.texture) else {
                    continue;
                };
                set.quads.push(V774Quad {
                    corners: quad.positions.map(|p| p.map(quantise_position)),
                    uvs: quad.uvs.map(|uv| uv.map(quantise_uv)),
                    tile,
                    tint_index: i8::try_from(quad.tint_index).unwrap_or(-1),
                    cull: quad.cull.map_or(NO_CULL, |d| d.index() as u8),
                    shade: if quad.shade {
                        quad.normal.index() as u8
                    } else {
                        MODEL_NO_SHADE as u8
                    },
                    normal: quad.normal.index() as u8,
                });
            }
            let box_start = set.boxes.len() as u32;
            set.boxes.extend(
                baked_model
                    .boxes
                    .iter()
                    .map(|[lo, hi]| [lo.map(|v| v / BLOCK_UNITS), hi.map(|v| v / BLOCK_UNITS)]),
            );
            let particle = baked_model
                .particle
                .as_deref()
                .and_then(|name| self.tile(set, name))
                .unwrap_or(0);
            // A solid block with an overlay layer on its faces (the grass block
            // side) needs alpha testing, or the overlay's clear pixels draw black
            // over the face under it.
            let overlay = baked_model
                .quads
                .iter()
                .any(|quad| quad.texture.ends_with("_overlay"));
            let pass = match render_class {
                BlockRenderClass::Opaque | BlockRenderClass::Air if overlay => PASS_CUTOUT as u8,
                BlockRenderClass::Opaque | BlockRenderClass::Air => PASS_OPAQUE as u8,
                BlockRenderClass::Cutout => PASS_CUTOUT as u8,
                BlockRenderClass::Translucent | BlockRenderClass::Liquid => PASS_TRANSLUCENT as u8,
            };
            let occludes =
                render_class == BlockRenderClass::Opaque && covers_all_faces(&baked_model.quads);
            let index = set.models.len() as u32;
            set.models.push(V774Model {
                start,
                len: set.quads.len() as u32 - start,
                box_start,
                box_len: set.boxes.len() as u32 - box_start,
                ambient_occlusion: baked_model.ambient_occlusion,
                pass,
                occludes,
                is_leaves: short_name.ends_with("_leaves"),
                is_liquid: false,
                is_translucent: render_class == BlockRenderClass::Translucent,
                tint_kind: classify_tint(short_name),
                particle,
            });
            index
        });
        self.baked.insert(key, built);
        built
    }
}

fn covers_all_faces(quads: &[mako_assets::BakedQuad]) -> bool {
    Dir::ALL.into_iter().all(|dir| {
        let (fixed, expected, t1, t2) = match dir {
            Dir::Up => (1, 16.0f32, 0, 2),
            Dir::Down => (1, 0.0, 0, 2),
            Dir::North => (2, 0.0, 0, 1),
            Dir::South => (2, 16.0, 0, 1),
            Dir::East => (0, 16.0, 1, 2),
            Dir::West => (0, 0.0, 1, 2),
        };
        quads.iter().any(|q| {
            if q.cull != Some(dir) {
                return false;
            }
            let on_plane = q
                .positions
                .iter()
                .all(|p| (p[fixed] - expected).abs() <= 1e-3);
            if !on_plane {
                return false;
            }
            let span = |axis: usize| {
                let mut lo = f32::MAX;
                let mut hi = f32::MIN;
                for p in q.positions {
                    lo = lo.min(p[axis]);
                    hi = hi.max(p[axis]);
                }
                lo <= 1e-3 && hi >= 16.0 - 1e-3
            };
            span(t1) && span(t2)
        })
    })
}

fn classify_tint(short_name: &str) -> TintKind {
    if matches!(short_name, "water" | "water_cauldron") {
        return TintKind::Water;
    }
    if matches!(
        short_name,
        "grass_block"
            | "short_grass"
            | "tall_grass"
            | "fern"
            | "large_fern"
            | "sugar_cane"
            | "potted_fern"
            | "pink_petals"
            | "bush"
            | "wildflowers"
            | "leaf_litter"
    ) {
        return TintKind::Grass;
    }
    if (short_name.ends_with("_leaves")
        && !matches!(
            short_name,
            "cherry_leaves" | "pale_oak_leaves" | "azalea_leaves" | "flowering_azalea_leaves"
        ))
        || matches!(short_name, "vine" | "lily_pad")
    {
        return TintKind::Foliage;
    }
    TintKind::None
}

fn quantise_position(units: f32) -> u16 {
    let steps = (units * UNITS_PER_STEP).round() + MODEL_BIAS as f32;
    steps.clamp(0.0, f32::from(u16::MAX)) as u16
}

fn quantise_uv(value: f32) -> u8 {
    (value.clamp(0.0, MAX_UV) * UV_STEPS).round() as u8
}

#[cfg(test)]
mod tests {
    use mako_assets::{Image, pack_atlas};

    use super::*;

    const SAMPLE_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:oak_stairs": {
            "states": [
                {"id": 2, "default": true, "properties": {"facing": "north", "half": "bottom"}}
            ]
        },
        "minecraft:oak_fence": {
            "states": [
                {"id": 3, "default": true, "properties": {"north": "true", "east": "false"}}
            ]
        },
        "minecraft:oak_leaves": {"states": [{"id": 4, "default": true}]},
        "minecraft:water": {"states": [{"id": 5, "default": true, "properties": {"level": "0"}}]}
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
            "assets/minecraft/blockstates/oak_stairs.json",
            r#"{"variants": {"half=bottom,facing=north": {"model": "minecraft:block/oak_stairs", "y": 90}}}"#,
        );
        put(
            "assets/minecraft/models/block/oak_stairs.json",
            r##"{"textures": {"t": "minecraft:block/oak_planks"}, "elements": [{
                "from": [0, 0, 0], "to": [16, 8, 16],
                "faces": {"up": {"texture": "#t"}}
            }]}"##,
        );
        put(
            "assets/minecraft/blockstates/oak_fence.json",
            r#"{"multipart": [
                {"apply": {"model": "minecraft:block/fence_post"}},
                {"when": {"north": "true"}, "apply": {"model": "minecraft:block/fence_side"}}
            ]}"#,
        );
        put(
            "assets/minecraft/models/block/fence_post.json",
            r##"{"textures": {"t": "minecraft:block/oak_planks"}, "elements": [{
                "from": [6, 0, 6], "to": [10, 16, 10],
                "faces": {"up": {"texture": "#t"}}
            }]}"##,
        );
        put(
            "assets/minecraft/models/block/fence_side.json",
            r##"{"textures": {"t": "minecraft:block/oak_planks"}, "elements": [{
                "from": [7, 6, 0], "to": [9, 15, 6],
                "faces": {"up": {"texture": "#t"}}
            }]}"##,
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
    fn bakes_cube_stairs_multipart_leaves_and_water() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        let assets = sample_assets();
        let set = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());

        assert!(set.model(0).is_none());

        let stone = set.model(1).unwrap();
        assert!(stone.occludes);
        assert_eq!(stone.pass, PASS_OPAQUE as u8);
        assert_eq!(set.quads(stone).len(), 6);

        let stairs = set.model(2).unwrap();
        assert!(!stairs.occludes);
        assert_eq!(stairs.pass, PASS_OPAQUE as u8);
        assert_eq!(set.quads(stairs).len(), 1);

        let fence = set.model(3).unwrap();
        assert!(!fence.occludes);
        assert_eq!(set.quads(fence).len(), 2);

        let leaves = set.model(4).unwrap();
        assert!(!leaves.occludes);
        assert!(leaves.is_leaves);
        assert_eq!(leaves.pass, PASS_CUTOUT as u8);
        assert_eq!(leaves.tint_kind, TintKind::Foliage);

        let water = set.model(5).unwrap();
        assert!(!water.occludes);
        assert!(water.is_liquid);
        assert!(water.is_translucent);
        assert_eq!(water.pass, PASS_TRANSLUCENT as u8);
        assert_eq!(water.tint_kind, TintKind::Water);
        assert_eq!(set.quads(water).len(), 6);
    }

    #[test]
    fn boxes_and_faces_come_from_the_baked_elements() {
        let reg = BlockRegistry::from_blocks_report(
            br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:oak_stairs": {"states": [{"id": 2, "default": true}]},
            "minecraft:dandelion": {"states": [{"id": 3, "default": true}]},
            "minecraft:water": {"states": [{"id": 4, "default": true, "properties": {"level": "0"}}]}
        }"#,
        )
        .unwrap();
        let mut assets = sample_assets();
        let mut put = |k: &str, v: &str| {
            assets.insert(k.to_string(), v.as_bytes().to_vec());
        };
        put(
            "assets/minecraft/blockstates/oak_stairs.json",
            r#"{"variants": {"": {"model": "minecraft:block/two_boxes"}}}"#,
        );
        put(
            "assets/minecraft/models/block/two_boxes.json",
            r##"{"textures": {"t": "minecraft:block/oak_planks"}, "elements": [
                {"from": [0, 0, 0], "to": [16, 8, 16], "faces": {"up": {"texture": "#t"}}},
                {"from": [8, 8, 0], "to": [16, 16, 16], "faces": {"up": {"texture": "#t"}}}
            ]}"##,
        );
        put(
            "assets/minecraft/blockstates/dandelion.json",
            r#"{"variants": {"": {"model": "minecraft:block/cross"}}}"#,
        );
        put(
            "assets/minecraft/models/block/cross.json",
            r##"{"textures": {"t": "minecraft:block/dandelion"}, "elements": [
                {"from": [0.8, 0, 8], "to": [15.2, 16, 8],
                 "rotation": {"origin": [8, 8, 8], "axis": "y", "angle": 45},
                 "faces": {"north": {"texture": "#t"}, "south": {"texture": "#t"}}}
            ]}"##,
        );
        let set = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());

        let stone = set.model(1).unwrap();
        assert_eq!(set.boxes(stone), [[[0.0; 3], [1.0; 3]]]);

        let stairs = set.model(2).unwrap();
        assert_eq!(
            set.boxes(stairs),
            [
                [[0.0, 0.0, 0.0], [1.0, 0.5, 1.0]],
                [[0.5, 0.5, 0.0], [1.0, 1.0, 1.0]]
            ]
        );
        let top = set.faces(stairs).next().unwrap();
        assert!(top.iter().all(|corner| corner[1] == 0.5));

        let flower = set.model(3).unwrap();
        let [[min_x, min_y, _], [max_x, max_y, _]] = set.boxes(flower)[0];
        assert!(min_x > 0.1 && max_x < 0.9 && min_x < 0.3);
        assert_eq!((min_y, max_y), (0.0, 1.0));

        assert!(set.boxes(set.model(4).unwrap()).is_empty());
    }

    #[test]
    fn a_solid_block_with_an_overlay_is_drawn_with_alpha_testing() {
        let reg = BlockRegistry::from_blocks_report(
            br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:grass_block": {"states": [{"id": 1, "default": true}]}
        }"#,
        )
        .unwrap();
        let mut assets = sample_assets();
        assets.insert(
            "assets/minecraft/blockstates/grass_block.json".into(),
            br#"{"variants": {"": {"model": "minecraft:block/grass_block"}}}"#.to_vec(),
        );
        assets.insert(
            "assets/minecraft/models/block/grass_block.json".into(),
            br##"{"textures": {"side": "minecraft:block/grass_block_side", "overlay": "minecraft:block/grass_block_side_overlay"},
                "elements": [
                    {"from": [0, 0, 0], "to": [16, 16, 16], "faces": {"north": {"texture": "#side", "cullface": "north"}}},
                    {"from": [0, 0, 0], "to": [16, 16, 16], "faces": {"north": {"texture": "#overlay", "tintindex": 0, "cullface": "north"}}}
                ]}"##
                .to_vec(),
        );
        let set = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let grass = set.model(1).unwrap();
        assert_eq!(grass.pass, PASS_CUTOUT as u8);
        assert_eq!(set.quads(grass).len(), 2);
    }

    #[test]
    fn chests_and_beds_are_built_in_code_without_any_model_file() {
        let reg = BlockRegistry::from_blocks_report(
            br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:chest": {"states": [
                {"id": 1, "default": true, "properties": {"facing": "north"}},
                {"id": 2, "properties": {"facing": "east"}}]},
            "minecraft:red_bed": {"states": [
                {"id": 3, "default": true, "properties": {"part": "foot"}},
                {"id": 4, "properties": {"part": "head"}}]}
        }"#,
        )
        .unwrap();
        let set = ModelSetV774::build(&reg, &mut |_| None);
        for state in 1..=4 {
            let model = set.model(state).unwrap_or_else(|| panic!("state {state}"));
            assert_eq!(model.pass, PASS_CUTOUT as u8);
            assert!(!model.occludes);
            assert!(!set.boxes(model).is_empty(), "{state} has an outline");
        }
        let chest = set.model(1).unwrap();
        assert_eq!(set.quads(chest).len(), 18);
        assert_eq!(set.quads(set.model(3).unwrap()).len(), 18);
        assert_ne!(
            set.quads(chest)[0].corners,
            set.quads(set.model(2).unwrap())[0].corners,
            "the facing turns the chest"
        );
        let names = set.textures();
        assert!(names.iter().any(|n| n == "entity/chest/normal"));
        assert!(names.iter().any(|n| n == "entity/bed/red"));
        let tile = set.quads(chest)[0].tile;
        assert_eq!(names[usize::from(tile)], "entity/chest/normal");
        let top = set.quads(chest).iter().find(|q| q.normal == 0).unwrap();
        assert!(top.uvs.iter().all(|uv| uv[0] <= 64 && uv[1] <= 64));
    }

    #[test]
    fn tile_table_swaps_leaves_in_fast_mode() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        let assets = sample_assets();
        let set = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());

        let img = |v: u8| Image {
            width: 2,
            height: 2,
            rgba: vec![v; 16],
        };
        let mut leaf = img(50);
        leaf.rgba[3] = 0;
        let atlas = pack_atlas(vec![
            ("stone".to_string(), img(10)),
            ("oak_planks".to_string(), img(20)),
            ("oak_leaves".to_string(), leaf),
        ])
        .unwrap();

        let leaf_tile = set
            .textures()
            .iter()
            .position(|t| t == "oak_leaves")
            .unwrap();
        let fancy = set.tile_table(&atlas, true);
        let fast = set.tile_table(&atlas, false);
        let r_cut = atlas.tiles["oak_leaves"];
        let r_opq = atlas.tiles["oak_leaves_opaque"];
        assert_eq!(fancy[leaf_tile], [r_cut.u0, r_cut.v0, r_cut.u1, r_cut.v1]);
        assert_eq!(fast[leaf_tile], [r_opq.u0, r_opq.v0, r_opq.u1, r_opq.v1]);
    }
}
