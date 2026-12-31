use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};

use mako_assets::{Blockstate, ModelJsonCache, VersionJar, bake_cached, blockstate_path};
use mako_world::BlockState;
use mako_world::blocks::render_tables;
use mako_world::model_state::{self, Dynamic};

use crate::mesher::quad_flush;
use crate::vertex::{MODEL_BIAS, MODEL_NO_SHADE};
use crate::world_renderer::MAX_TILES;

pub const NO_CULL: u8 = 6;
const NO_MODEL: u32 = u32::MAX;
const STATE_COUNT: usize = 4096;
const UNITS_PER_STEP: f32 = 8.0;
const UV_STEPS: f32 = 4.0;
const MAX_UV: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelQuad {
    pub corners: [[u16; 3]; 4],
    pub uvs: [[u8; 2]; 4],
    pub tile: u16,
    pub tint: u8,
    pub cull: u8,
    pub shade: u8,
    pub normal: u8,
    /// All four corners lie on the block boundary that `normal` looks at.
    pub flush: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    start: u32,
    len: u32,
    pub ambient_occlusion: bool,
    pub translucent: bool,
    pub particle: u16,
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    kind: Dynamic,
    base: u32,
}

#[derive(Debug)]
pub struct ModelSet {
    quads: Vec<ModelQuad>,
    models: Vec<Model>,
    slots: Vec<u32>,
    entries: Vec<Option<Entry>>,
    textures: Vec<String>,
    first_extra_tile: usize,
}

impl ModelSet {
    pub fn empty() -> Self {
        Self {
            quads: Vec::new(),
            models: Vec::new(),
            slots: Vec::new(),
            entries: vec![None; STATE_COUNT],
            textures: Vec::new(),
            first_extra_tile: render_tables().texture_names().len(),
        }
    }

    pub fn build(read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Self {
        let mut set = Self::empty();
        let mut builder = Builder {
            states: HashMap::new(),
            baked: HashMap::new(),
            tiles: HashMap::new(),
            json_cache: ModelJsonCache::default(),
        };
        for id in 0..(STATE_COUNT / 16) as u16 {
            let Some(kind) = model_state::dynamic(id) else {
                continue;
            };
            for meta in 0..16u8 {
                let state = BlockState::new(id, meta);
                let base = set.slots.len() as u32;
                let mut any = false;
                for code in 0..model_state::code_count(kind) {
                    let model = model_state::model_state(state, code as u8)
                        .and_then(|(file, key)| builder.model(&mut set, read, state, file, key));
                    any |= model.is_some();
                    set.slots.push(model.unwrap_or(NO_MODEL));
                }
                if any {
                    set.entries[usize::from(state.0)] = Some(Entry { kind, base });
                } else {
                    set.slots.truncate(base as usize);
                }
            }
        }
        set.quads.shrink_to_fit();
        set.models.shrink_to_fit();
        set.slots.shrink_to_fit();
        set
    }

    pub fn kind(&self, state: BlockState) -> Option<Dynamic> {
        self.entries.get(usize::from(state.0))?.map(|e| e.kind)
    }

    pub fn model(&self, state: BlockState, code: u8) -> Option<&Model> {
        let entry = self.entries.get(usize::from(state.0))?.as_ref()?;
        let slot = *self.slots.get(entry.base as usize + usize::from(code))?;
        self.models.get(slot as usize)
    }

    pub fn resolve(
        &self,
        state: BlockState,
        pos: [i32; 3],
        at: impl Fn(i32, i32, i32) -> BlockState,
        pot: impl FnOnce() -> u8,
    ) -> Option<&Model> {
        let kind = self.kind(state)?;
        let code = match kind {
            Dynamic::Static => 0,
            Dynamic::Fire => {
                model_state::code(kind, state, at)
                    | model_state::fire_variant(pos[0], pos[1], pos[2])
            }
            Dynamic::Pot => pot(),
            _ => model_state::code(kind, state, at),
        };
        self.model(state, code)
    }

    pub fn particle_tile(&self, state: BlockState) -> Option<u16> {
        let entry = self.entries.get(usize::from(state.0))?.as_ref()?;
        (0..model_state::code_count(entry.kind))
            .filter_map(|code| self.model(state, code as u8))
            .map(|model| model.particle)
            .find(|tile| *tile != 0)
    }

    pub fn quads(&self, model: &Model) -> &[ModelQuad] {
        &self.quads[model.start as usize..(model.start + model.len) as usize]
    }

    pub fn held_model(
        &self,
        model: &Model,
        icon: &dyn Fn(&str) -> Option<[f32; 3]>,
    ) -> mako_assets::HeldModel {
        const NORMALS: [[f32; 3]; 6] = [
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
        ];
        let names = render_tables().texture_names();
        let mut quads = Vec::new();
        for quad in self.quads(model) {
            let index = usize::from(quad.tile);
            let name = names.get(index).or_else(|| {
                index
                    .checked_sub(self.first_extra_tile)
                    .and_then(|i| self.textures.get(i))
            });
            let Some(icon) = name.and_then(|name| {
                icon(&format!("blocks/{name}"))
                    .or_else(|| icon(name))
                    .or_else(|| {
                        let own = name.strip_prefix("block/")?;
                        icon(&format!("blocks/{own}"))
                    })
            }) else {
                continue;
            };
            let at = |c: [u16; 3]| {
                c.map(|v| (f32::from(v) - MODEL_BIAS as f32) / (UNITS_PER_STEP * 16.0))
            };
            quads.push(mako_assets::HeldQuad {
                corners: quad.corners.map(at),
                uv: quad.uvs.map(|[u, v]| {
                    let scale = icon[2] / (UV_STEPS * 16.0);
                    [
                        icon[0] + f32::from(u) * scale,
                        icon[1] + f32::from(v) * scale,
                    ]
                }),
                normal: NORMALS[usize::from(quad.normal).min(5)],
                tint: mako_assets::TINT_NONE,
            });
        }
        mako_assets::HeldModel {
            quads,
            block: true,
            frame_turned: false,
            third_person: mako_assets::ItemDisplay::default(),
            first_person: mako_assets::ItemDisplay::default(),
            head: mako_assets::ItemDisplay::default(),
        }
    }

    pub fn first_extra_tile(&self) -> usize {
        self.first_extra_tile
    }

    pub fn extra_textures(&self) -> &[String] {
        &self.textures
    }

    pub fn model_count(&self) -> usize {
        self.models.len()
    }

    pub fn quad_count(&self) -> usize {
        self.quads.len()
    }
}

struct Builder {
    states: HashMap<String, Option<Blockstate>>,
    baked: HashMap<(String, String), Option<u32>>,
    tiles: HashMap<String, Option<u16>>,
    json_cache: ModelJsonCache,
}

impl Builder {
    fn model(
        &mut self,
        set: &mut ModelSet,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
        state: BlockState,
        file: String,
        key: String,
    ) -> Option<u32> {
        let cache_key = (file, key);
        if let Some(found) = self.baked.get(&cache_key) {
            return *found;
        }
        let made = self.bake(set, read, state, &cache_key.0, &cache_key.1);
        self.baked.insert(cache_key, made);
        made
    }

    fn bake(
        &mut self,
        set: &mut ModelSet,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
        state: BlockState,
        file: &str,
        key: &str,
    ) -> Option<u32> {
        let blockstate = self
            .states
            .entry(file.to_string())
            .or_insert_with(|| {
                let parsed = read(&blockstate_path(file)).and_then(|b| Blockstate::parse(&b));
                if parsed.is_none() {
                    log::warn!("block model: cannot read blockstate {file}");
                }
                parsed
            })
            .as_ref()?;
        let Some(variant) = blockstate.variant(key) else {
            log::warn!("block model: {file} has no variant {key}");
            return None;
        };
        let Some(baked) = bake_cached(read, variant, &mut self.json_cache) else {
            log::warn!("block model: cannot bake {file} {key}");
            return None;
        };
        let id = state.id();
        let start = set.quads.len() as u32;
        for quad in &baked.quads {
            let Some(tile) = self.tile(set, &quad.texture) else {
                continue;
            };
            let corners = quad.positions.map(|p| p.map(quantise_position));
            set.quads.push(ModelQuad {
                corners,
                uvs: quad.uvs.map(|uv| uv.map(quantise_uv)),
                tile,
                tint: if quad.tint_index >= 0 {
                    model_state::model_tint(id)
                } else {
                    0
                },
                cull: quad.cull.map_or(NO_CULL, |d| d.index() as u8),
                shade: if quad.shade {
                    quad.normal.index() as u8
                } else {
                    MODEL_NO_SHADE as u8
                },
                normal: quad.normal.index() as u8,
                flush: quad_flush(&corners, quad.normal.index()),
            });
        }
        let particle = baked
            .particle
            .as_deref()
            .and_then(|name| self.tile(set, name))
            .unwrap_or(0);
        let index = set.models.len() as u32;
        set.models.push(Model {
            start,
            len: set.quads.len() as u32 - start,
            ambient_occlusion: baked.ambient_occlusion,
            translucent: model_state::is_translucent_model(id),
            particle,
        });
        Some(index)
    }

    fn tile(&mut self, set: &mut ModelSet, name: &str) -> Option<u16> {
        if let Some(found) = self.tiles.get(name) {
            return *found;
        }
        let tables = render_tables();
        let id = tables.texture_id(name).or_else(|| {
            let index = set.first_extra_tile + set.textures.len();
            if index >= MAX_TILES {
                log::warn!("block model: no tile left for {name}");
                return None;
            }
            set.textures.push(name.to_string());
            u16::try_from(index).ok()
        });
        self.tiles.insert(name.to_string(), id);
        id
    }
}

fn quantise_position(units: f32) -> u16 {
    let steps = (units * UNITS_PER_STEP).round() + MODEL_BIAS as f32;
    steps.clamp(0.0, f32::from(u16::MAX)) as u16
}

pub(crate) fn quantise_uv(value: f32) -> u8 {
    (value.clamp(0.0, MAX_UV) * UV_STEPS).round() as u8
}

static MODELS: OnceLock<ModelSet> = OnceLock::new();

/// Whether another thread bakes the models at the moment.
static BAKING: AtomicBool = AtomicBool::new(false);
static BAKED: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// The models. While another thread bakes them, this waits for it.
pub fn installed() -> Option<&'static ModelSet> {
    if BAKING.load(Ordering::Acquire) {
        let (lock, baked) = &BAKED;
        let guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        drop(baked.wait_while(guard, |()| BAKING.load(Ordering::Acquire)));
    }
    MODELS.get()
}

/// The models if they are there already.
pub(crate) fn installed_by_now() -> Option<&'static ModelSet> {
    MODELS.get()
}

/// False while another thread bakes the models. Tile tables made until then lack the textures
/// that only models use.
pub fn ready() -> bool {
    !BAKING.load(Ordering::Acquire)
}

/// The task to bake the models, taken once per process. Until it is done or dropped, `installed`
/// waits.
pub struct Baking(());

impl Baking {
    /// `None` when the models are there or somebody has the task already.
    pub fn take() -> Option<Self> {
        let free = MODELS.get().is_none() && !BAKING.swap(true, Ordering::AcqRel);
        free.then_some(Self(()))
    }

    pub fn bake(self, jar: &mut VersionJar) {
        install_from_jar(jar);
    }
}

impl Drop for Baking {
    fn drop(&mut self) {
        let guard = BAKED.0.lock().unwrap_or_else(PoisonError::into_inner);
        BAKING.store(false, Ordering::Release);
        drop(guard);
        BAKED.1.notify_all();
    }
}

pub fn install(set: ModelSet) -> bool {
    MODELS.set(set).is_ok()
}

pub fn install_from_jar(jar: &mut VersionJar) {
    if MODELS.get().is_some() {
        return;
    }
    let started = std::time::Instant::now();
    let set = ModelSet::build(&mut |path| {
        if path.starts_with("assets/minecraft/blockstates/") {
            jar.blockstate(path)
        } else {
            jar.read(path).ok()
        }
    });
    log::info!(
        "baked {} block models ({} quads, {} extra textures) in {:?}",
        set.model_count(),
        set.quad_count(),
        set.extra_textures().len(),
        started.elapsed()
    );
    install(set);
}

#[cfg(test)]
mod tests {
    use super::*;

    const TORCH_STATE: &str = r#"{"variants": {
        "facing=up": {"model": "torch_up"},
        "facing=east": {"model": "torch_up", "y": 90}
    }}"#;
    const TORCH_MODEL: &str = r##"{"textures": {"t": "blocks/torch_on", "particle": "#t"}, "elements": [{
        "from": [7, 0, 7], "to": [9, 10, 9], "shade": false,
        "faces": {"east": {"uv": [0, 0, 16, 16], "texture": "#t", "cullface": "east", "tintindex": 0},
                  "up": {"uv": [7, 6, 9, 8], "texture": "#t"}}
    }]}"##;
    const SLAB_STATE: &str = r#"{"variants": {
        "half=bottom": {"model": "slab"}, "half=top": {"model": "slab", "x": 180}
    }}"#;
    const SLAB_MODEL: &str = r##"{"textures": {"t": "blocks/stone_slab_top", "particle": "blocks/stone_slab_side"}, "elements": [{
        "from": [0, 0, 0], "to": [16, 8, 16],
        "faces": {"down": {"texture": "#t", "cullface": "down"}, "up": {"texture": "#t"}}
    }]}"##;

    fn files() -> HashMap<String, Vec<u8>> {
        let mut map = HashMap::new();
        let mut put = |path: &str, json: &str| {
            map.insert(path.to_string(), json.as_bytes().to_vec());
        };
        put("assets/minecraft/blockstates/torch.json", TORCH_STATE);
        put("assets/minecraft/models/block/torch_up.json", TORCH_MODEL);
        put("assets/minecraft/blockstates/stone_slab.json", SLAB_STATE);
        put("assets/minecraft/models/block/slab.json", SLAB_MODEL);
        map
    }

    fn build() -> ModelSet {
        let files = files();
        ModelSet::build(&mut |path| files.get(path).cloned())
    }

    #[test]
    fn states_without_files_have_no_model() {
        let set = build();
        assert!(set.kind(BlockState::new(1, 0)).is_none());
        assert!(set.model(BlockState::new(50, 3), 0).is_none());
        assert!(set.kind(BlockState::new(53, 0)).is_none());
    }

    #[test]
    fn torch_quads_carry_tile_cull_shade_and_tint() {
        let set = build();
        let model = set.model(BlockState::new(50, 5), 0).unwrap();
        assert!(model.ambient_occlusion);
        assert!(!model.translucent);
        let quads = set.quads(model);
        assert_eq!(quads.len(), 2);
        let tables = render_tables();
        let tile = tables.texture_id("torch_on");
        let expected = tile.unwrap_or(tables.texture_names().len() as u16);
        assert!(quads.iter().all(|q| q.tile == expected));
        let east = quads.iter().find(|q| q.normal == 4).unwrap();
        assert_eq!(east.cull, 4);
        assert_eq!(east.shade, MODEL_NO_SHADE as u8);
        assert_eq!(east.tint, 0);
        let up = quads.iter().find(|q| q.normal == 0).unwrap();
        assert_eq!(up.uvs[0], [28, 24]);
        assert_eq!(up.uvs[2], [36, 32]);
        assert_eq!(up.cull, NO_CULL);
        assert!(up.corners.iter().all(|c| c[1] == MODEL_BIAS as u16 + 80));
        assert!(!up.flush);
    }

    #[test]
    fn held_models_place_quads_in_the_unit_block_inside_the_icon() {
        let set = build();
        let model = set.model(BlockState::new(50, 5), 0).unwrap();
        let held = set.held_model(model, &|name| {
            (name == "blocks/torch_on").then_some([32.0, 64.0, 16.0])
        });
        assert_eq!(held.quads.len(), 2);
        let up = held
            .quads
            .iter()
            .find(|q| q.normal == [0.0, 1.0, 0.0])
            .unwrap();
        assert!(up.corners.iter().all(|c| (c[1] - 10.0 / 16.0).abs() < 1e-4));
        assert!(
            up.uv
                .iter()
                .all(|uv| (39.0..=41.0).contains(&uv[0]) && (70.0..=72.0).contains(&uv[1]))
        );
        let none = set.held_model(model, &|_| None);
        assert!(none.quads.is_empty());
    }

    #[test]
    fn models_report_their_particle_texture() {
        let set = build();
        let tables = render_tables();
        let tile = |name: &str| {
            tables
                .texture_id(name)
                .or_else(|| {
                    set.extra_textures()
                        .iter()
                        .position(|n| n == name)
                        .map(|i| (set.first_extra_tile() + i) as u16)
                })
                .unwrap()
        };
        assert_eq!(
            set.particle_tile(BlockState::new(50, 5)),
            Some(tile("torch_on"))
        );
        assert_eq!(
            set.particle_tile(BlockState::new(44, 0)),
            Some(tile("stone_slab_side"))
        );
        assert_eq!(set.particle_tile(BlockState::new(1, 0)), None);
    }

    #[test]
    fn rotated_variant_shares_nothing_but_the_texture_table() {
        let set = build();
        let up = set.model(BlockState::new(50, 5), 0).unwrap();
        let east = set.model(BlockState::new(50, 1), 0).unwrap();
        assert_ne!(set.quads(up), set.quads(east));
        let tiles: Vec<_> = set
            .extra_textures()
            .iter()
            .filter(|t| *t == "torch_on")
            .collect();
        assert!(tiles.len() <= 1);
    }

    #[test]
    fn slab_halves_and_metadata_duplicates_resolve() {
        let set = build();
        let bottom = set.model(BlockState::new(44, 0), 0).unwrap();
        let bottom_wood = set.model(BlockState::new(44, 0), 0).unwrap();
        assert_eq!(bottom, bottom_wood);
        let top = set.model(BlockState::new(44, 8), 0).unwrap();
        let top_down = set.quads(top).iter().find(|q| q.cull == 0).unwrap();
        assert!(
            top_down
                .corners
                .iter()
                .all(|c| c[1] == MODEL_BIAS as u16 + 128)
        );
        assert!(set.model(BlockState::new(44, 1), 0).is_none());
        assert_eq!(set.kind(BlockState::new(44, 0)), Some(Dynamic::Static));
    }

    #[test]
    #[ignore]
    fn real_jar_bakes_every_mapped_state_with_known_textures() {
        let mut jar = mako_assets::MinecraftDir::locate()
            .unwrap()
            .version("1.8.9")
            .unwrap();
        let set = ModelSet::build(&mut |path| jar.read(path).ok());
        let mut missing = Vec::new();
        for id in 0..256u16 {
            let Some(kind) = model_state::dynamic(id) else {
                continue;
            };
            for meta in 0..16u8 {
                let state = BlockState::new(id, meta);
                for code in 0..model_state::code_count(kind) {
                    if model_state::model_state(state, code as u8).is_some()
                        && set.model(state, code as u8).is_none()
                    {
                        missing.push((id, meta, code));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "{missing:?}");
        let atlas = jar.block_atlas().unwrap();
        for name in set.extra_textures() {
            assert!(atlas.tiles.contains_key(name), "{name}");
        }
        assert!(set.first_extra_tile() + set.extra_textures().len() < MAX_TILES);
    }

    #[test]
    fn positions_are_quantised_with_the_bias() {
        assert_eq!(quantise_position(0.0), MODEL_BIAS as u16);
        assert_eq!(quantise_position(16.0), MODEL_BIAS as u16 + 128);
        assert_eq!(quantise_position(-1.0), MODEL_BIAS as u16 - 8);
        assert_eq!(quantise_position(0.0625), MODEL_BIAS as u16 + 1);
        assert_eq!(quantise_uv(16.0), 64);
        assert_eq!(quantise_uv(7.25), 29);
    }
}
