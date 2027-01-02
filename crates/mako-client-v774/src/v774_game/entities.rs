//! v774 entity presentation: turns the tracked entity store into mesh vertices
//! for the shared entity pass, with vanilla-style motion smoothing, texture
//! cell management and skin loading the way the 1.8.9 path loads skins.

pub(super) mod alongside;
pub(super) mod armour;
mod cages;
pub mod cosmetics;
#[cfg(test)]
mod crowd_bench;
mod custom_armour;
pub(super) mod dropped;
mod end_crystal;
mod enderman;
pub(crate) mod falling;
pub mod fine_cells;
mod fishing;
pub(super) mod hanging;
mod hats;
pub mod head_icons;
mod holders;
pub(crate) mod item_cells;
pub(crate) mod kinds;
mod laid;
mod leash;
mod locker;
mod loose;
mod mob_textures;
mod outline;
pub(super) mod passive;
mod pickups;
mod pistons;
pub(crate) mod projectiles;
mod shadow_size;
pub(super) mod shot_objects;
mod skin_parts;
#[cfg(any(test, feature = "dev"))]
mod test_hat;
pub(super) mod trims;
mod using;
pub(super) mod vehicles;
pub mod villager_hats;
pub mod visibility;
pub(crate) mod worn_head;

use crate::v774_displays::{Billboards, Reach, wide_view};
use crate::v774_draw_range::DrawRange;
use crate::v774_hand::{coloured, hand_model, is_spear};
use crate::v774_item_use::STABS;
use mako_assets::{InUse, Place};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use glam::{DVec3, IVec3, Mat3, Mat4, Vec3};
use mako_assets::{HeldSprite, Image, MAX_TEXTURE_BYTES, player_cape, player_skin};
use mako_auth::{Auth, Endpoints, texture_hash};
use mako_protocol::play::players::parse_textures;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::SpawnEntity;
use mako_protocol::v774::login::ProfileProperty;
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::slot::DataComponent;
use mako_protocol::v774::slot::ProfileKind;
use mako_protocol::v774::slot::Slot;
use mako_render::v774::riptide;
use mako_render::v774::skin_layers;
use mako_render::v774::stuck::{STING_TEX_SIZE, Stuck, stuck_matrices, stuck_quads};
use mako_render::v774::use_arms::{ArmUse, grip, settled};
use mako_render::v774::{
    ARMOUR_TEX_SIZE, ArmourPiece, CROUCH_DROP, DEFAULT_STAND_POSES, EntityMeshV774, FLAME_TEX_SIZE,
    GlowKind, GuardianPose, MAX_PARTS, MOB_MODELS, MobModel, MobPose, PROJECTILE_TEX_SIZE,
    PartAnim, PiglinArms, SHEET_SLOTS, SOLID_ALPHA, VILLAGER_TEX_SIZE, flame_quads, glide,
    is_dragon, is_vehicle, mob_model, villager_layer_quads, wave_cape,
};
use mako_render::{Camera, Frustum};
use mako_world::SkinModel;
use mako_world_v774::display;
use mako_world_v774::hanging::{Hanging as Placed, painting};
use mako_world_v774::sizes::entity_size;
use mako_world_v774::{EntityStore, MotionEvent, MotionRules, Motions, World, motion_rules};
use rustc_hash::FxHashMap;

use crate::skins::cache_dir;

pub use armour::armour_textures;
pub use dropped::Bake;
use dropped::{DroppedItems, ItemLook, MAIN_HAND, OFF_HAND, Onlooker, stack_of};
use hanging::Hanging;
use kinds::{ById, Kind, Role};

pub use end_crystal::{beam_slot, beam_texture, crystal_texture};
pub use fishing::{Angler, CAST_ROD, rod_on_left};
pub use leash::{LEASH_CELL_SIZE, OwnHand, knot_texture, leash_cell};
use mako_physics_v774::{Collector, CollisionWorld, baby_metadata, grown_factor};
use projectiles::{PROJECTILE_TEXTURES, Projectiles, thrown_item};
pub use shot_objects::{boosted_by, shot_object_cells};
pub use using::active_hand;
use visibility::{Body, Viewer};

use super::sheet::{Area, COLUMNS};

pub const SKIN_RING_SLOTS: usize = 32;
/// Cells in each of the dragon's two rows that it leaves to skins.
const SKINS_BESIDE_THE_DRAGON: usize = COLUMNS as usize - 2;
const SKIN_CELLS: usize = SKIN_RING_SLOTS + 2 * SKINS_BESIDE_THE_DRAGON;
pub const PROJECTILE_CELLS: usize = PROJECTILE_TEXTURES.len();
/// A cell looked up in this many of the last drawn frames is still on screen.
const SKIN_KEEP_FRAMES: u64 = 3;
const MAX_KNOWN_FACES: usize = 1024;
const CULL_HALF: f32 = 1.5;
const CULL_BELOW: f32 = 1.0;
const CULL_ABOVE: f32 = 3.0;
const DISTANCE_MARGIN: f32 = 16.0;
/// The far plane for players: their own range and chunks decide, however high or low they are.
const PLAYER_FAR: f32 = 4096.0;
const MAX_LOADED_SKINS: usize = 256;
const MAX_PARSED_SKINS: usize = 1024;

/// Half the size of the box that culls a projectile: a trident's pole reaches
/// 1.7 blocks behind its position.
const PROJECTILE_CULL: f32 = 2.0;
/// Half the size of the box that culls a painting, frame or orb: a 4 x 4
/// painting reaches 2 blocks from its centre.
const HANGING_CULL: f32 = 2.5;
/// The ground shadow of a primed TNT and of a falling block.
const FALLING_SHADOW: f32 = 0.5;
const END_CRYSTAL: &str = "minecraft:end_crystal";
const DRAGON: &str = "minecraft:ender_dragon";
/// Margin of the box that culls a crystal, its plate and the top of its beam.
const CRYSTAL_CULL: f32 = 3.0;

pub const ALEX_TEXTURE: &str = "assets/minecraft/textures/entity/player/slim/alex.png";

/// The model table behind one address: naming the `MOB_MODELS` constant copies it to the stack.
const MODELS: &[MobModel] = &MOB_MODELS;
const MODEL_COUNT: usize = MODELS.len();

/// The texture cells after the models' own, numbered once at compile time: every entity asks for
/// several of them each frame.
struct LayerSlots {
    overlay: [Option<u16>; MODEL_COUNT],
    eyes: [Option<u16>; MODEL_COUNT],
    /// The cell of the first glowing layer.
    glow: [u16; MODEL_COUNT],
}

static LAYER_SLOTS: LayerSlots = number_layers();

const fn number_layers() -> LayerSlots {
    let mut slots = LayerSlots {
        overlay: [None; MODEL_COUNT],
        eyes: [None; MODEL_COUNT],
        glow: [0; MODEL_COUNT],
    };
    let mut overlay = model_count();
    let mut eyes = overlay + overlay_count();
    let mut glow = eyes + eyes_count();
    let mut index = 0;
    while index < MODEL_COUNT {
        let model = &MODELS[index];
        if model.overlay_texture.is_some() {
            slots.overlay[index] = Some(overlay);
            overlay += 1;
        }
        if model.eyes_texture.is_some() {
            slots.eyes[index] = Some(eyes);
            eyes += 1;
        }
        slots.glow[index] = glow;
        glow += model.glow.len() as u16;
        index += 1;
    }
    slots
}

const fn same_text(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut index = 0;
    while index < a.len() {
        if a[index] != b[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// The index of the model called `name`, 0 when there is none.
const fn model_named(name: &str) -> usize {
    let mut index = 0;
    while index < MODEL_COUNT {
        if same_text(MODELS[index].name, name) {
            return index;
        }
        index += 1;
    }
    0
}

const PLAYER_MODEL: usize = model_named("minecraft:player");
const SLIM_MODEL: usize = model_named("minecraft:player_slim");
/// The cell and size of the elytra's own texture.
const ELYTRA_CELL: (u16, [u32; 2]) = (model_named("minecraft:elytra") as u16, CAPE_TEX_SIZE);

const fn overlay_count() -> u16 {
    let mut count = 0;
    let mut index = 0;
    while index < MODEL_COUNT {
        if MODELS[index].overlay_texture.is_some() {
            count += 1;
        }
        index += 1;
    }
    count
}

/// The biome type, profession and level of a villager or zombie villager, plains and no
/// profession when the server sent none.
fn villager_data(entity: &mako_world_v774::Entity) -> (i32, i32, i32) {
    entity
        .metadata
        .values()
        .find_map(|value| match value {
            EntityDataValue::VillagerData {
                kind,
                profession,
                level,
            } => Some((*kind, *profession, *level)),
            _ => None,
        })
        .unwrap_or((VILLAGER_PLAINS_INDEX as i32, 0, 1))
}

/// The warden's spot layers swap between light and dark with this angle per tick (a 63 tick
/// cycle, read off the real client's frames in `warden_pulse`) and layer 0 peaks at this age.
const SPOT_RATE: f32 = 0.1;
const SPOT_PEAK_AGE: f32 = 44.5;
const SPOT_FLOOR: f32 = 0.01;
const SPOT_SWING: f32 = 0.05;
const SPOT_IDLE: f32 = 0.02;
/// The heart flashes at this age and every `HEART_PERIOD` ticks after, fading out linearly over
/// `HEART_FADE` ticks (measured on the real client).
const HEART_BEAT_AGE: f32 = 4.15;

const HEART_PERIOD: f32 = 40.0;
const HEART_FADE: f32 = 10.0;

/// The opacity of a pulsing glow layer `age` ticks into the entity's life.
/// Shot harness (scenario key `harness_tick_clock`): entity animation advances by the harness
/// ticks given in `SHOT_TICK_SECONDS`, not by the wall clock.
pub static SHOT_TICK_CLOCK: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// Seconds of harness ticks since the last entity pass, as `f32` bits.
pub static SHOT_TICK_SECONDS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The part of a tick a shot shows projectiles and shot objects at, as `f32` bits.
pub static SHOT_PARTIAL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The part of the tick that has passed, from the seconds left over in `accumulator`.
fn partial_tick(accumulator: f64) -> f32 {
    if SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed) {
        f32::from_bits(SHOT_PARTIAL.load(std::sync::atomic::Ordering::Relaxed))
    } else {
        (accumulator / mako_world_v774::TICK_SECONDS).clamp(0.0, 1.0) as f32
    }
}

/// The part of the tick the real client drew a step's mobs at, where the scene names one.
fn shown_partial() -> Option<f32> {
    let partial = f32::from_bits(SHOT_PARTIAL.load(std::sync::atomic::Ordering::Relaxed));
    let shot = SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed);
    (shot && partial > 0.0).then_some(partial)
}

/// Shot harness only: how far the harness world lies below a real world that is not flat, 0 for the
/// flat ones. The sky counts its horizon from the real height.
pub static SHOT_SKY_LIFT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Shot harness switch (scenario key `harness_spot_force`): 0 or 1 draws only that pulsating
/// spots layer at full strength, 255 leaves the timed pulse alone.
pub static SPOT_FORCE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(255);

fn glow_alpha(kind: GlowKind, age: f32) -> f32 {
    match kind {
        GlowKind::Steady => 1.0,
        GlowKind::Spots(which) => {
            let force = SPOT_FORCE.load(std::sync::atomic::Ordering::Relaxed);
            if force != 255 {
                return if force == which { 1.0 } else { 0.0 };
            }
            // Measured on 40 real frames (`warden_long`, spots layers pinned in ours): only the
            // second layer's dots pulse, peaking at age 44.5 + 63n at 6 % of full strength over
            // a 1 % floor; the first stays at its 2 % floor.
            if which == 1 {
                SPOT_FLOOR + SPOT_SWING * (((age - SPOT_PEAK_AGE) * SPOT_RATE).cos() * 0.5 + 0.5)
            } else {
                SPOT_IDLE
            }
        }
        GlowKind::Heart => {
            let since = (age - HEART_BEAT_AGE).rem_euclid(HEART_PERIOD);
            (1.0 - since / HEART_FADE).max(0.0)
        }
    }
}

const fn glow_count() -> u16 {
    let mut count = 0;
    let mut index = 0;
    while index < MODEL_COUNT {
        count += MODELS[index].glow.len() as u16;
        index += 1;
    }
    count
}

const fn model_count() -> u16 {
    MODEL_COUNT as u16
}

pub fn mob_base_slot(index: usize) -> u16 {
    index as u16
}

pub fn mob_overlay_slot(index: usize) -> Option<u16> {
    *LAYER_SLOTS.overlay.get(index)?
}

const fn eyes_count() -> u16 {
    let mut count = 0;
    let mut index = 0;
    while index < MODEL_COUNT {
        if MODELS[index].eyes_texture.is_some() {
            count += 1;
        }
        index += 1;
    }
    count
}

/// The texture cell of the glowing eyes of model `index`, after the overlay cells.
pub fn mob_eyes_slot(index: usize) -> Option<u16> {
    *LAYER_SLOTS.eyes.get(index)?
}

/// The texture cell of glowing layer `layer` of model `index`, after the eyes cells.
pub fn mob_glow_slot(index: usize, layer: usize) -> Option<u16> {
    let layers = MODELS.get(index)?.glow.len();
    (layer < layers).then(|| LAYER_SLOTS.glow[index] + layer as u16)
}

const ALEX_SLOT: u16 = model_count() + overlay_count() + eyes_count() + glow_count();

pub const fn alex_slot() -> u16 {
    ALEX_SLOT
}

const VILLAGER_TYPES: [&str; 7] = [
    "assets/minecraft/textures/entity/villager/type/desert.png",
    "assets/minecraft/textures/entity/villager/type/jungle.png",
    "assets/minecraft/textures/entity/villager/type/plains.png",
    "assets/minecraft/textures/entity/villager/type/savanna.png",
    "assets/minecraft/textures/entity/villager/type/snow.png",
    "assets/minecraft/textures/entity/villager/type/swamp.png",
    "assets/minecraft/textures/entity/villager/type/taiga.png",
];
const VILLAGER_PLAINS_INDEX: usize = 2;

const VILLAGER_PROFESSIONS: [&str; 14] = [
    "assets/minecraft/textures/entity/villager/profession/armorer.png",
    "assets/minecraft/textures/entity/villager/profession/butcher.png",
    "assets/minecraft/textures/entity/villager/profession/cartographer.png",
    "assets/minecraft/textures/entity/villager/profession/cleric.png",
    "assets/minecraft/textures/entity/villager/profession/farmer.png",
    "assets/minecraft/textures/entity/villager/profession/fisherman.png",
    "assets/minecraft/textures/entity/villager/profession/fletcher.png",
    "assets/minecraft/textures/entity/villager/profession/leatherworker.png",
    "assets/minecraft/textures/entity/villager/profession/librarian.png",
    "assets/minecraft/textures/entity/villager/profession/mason.png",
    "assets/minecraft/textures/entity/villager/profession/nitwit.png",
    "assets/minecraft/textures/entity/villager/profession/shepherd.png",
    "assets/minecraft/textures/entity/villager/profession/toolsmith.png",
    "assets/minecraft/textures/entity/villager/profession/weaponsmith.png",
];

const VILLAGER_LEVELS: [&str; 5] = [
    "assets/minecraft/textures/entity/villager/profession_level/stone.png",
    "assets/minecraft/textures/entity/villager/profession_level/iron.png",
    "assets/minecraft/textures/entity/villager/profession_level/gold.png",
    "assets/minecraft/textures/entity/villager/profession_level/emerald.png",
    "assets/minecraft/textures/entity/villager/profession_level/diamond.png",
];

const ZOMBIE_VILLAGER_TYPES: [&str; 7] = [
    "assets/minecraft/textures/entity/zombie_villager/type/desert.png",
    "assets/minecraft/textures/entity/zombie_villager/type/jungle.png",
    "assets/minecraft/textures/entity/zombie_villager/type/plains.png",
    "assets/minecraft/textures/entity/zombie_villager/type/savanna.png",
    "assets/minecraft/textures/entity/zombie_villager/type/snow.png",
    "assets/minecraft/textures/entity/zombie_villager/type/swamp.png",
    "assets/minecraft/textures/entity/zombie_villager/type/taiga.png",
];

const ZOMBIE_VILLAGER_PROFESSIONS: [&str; 14] = [
    "assets/minecraft/textures/entity/zombie_villager/profession/armorer.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/butcher.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/cartographer.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/cleric.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/farmer.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/fisherman.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/fletcher.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/leatherworker.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/librarian.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/mason.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/nitwit.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/shepherd.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/toolsmith.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/weaponsmith.png",
];

const ZOMBIE_VILLAGER_LEVELS: [&str; 5] = [
    "assets/minecraft/textures/entity/zombie_villager/profession_level/stone.png",
    "assets/minecraft/textures/entity/zombie_villager/profession_level/iron.png",
    "assets/minecraft/textures/entity/zombie_villager/profession_level/gold.png",
    "assets/minecraft/textures/entity/zombie_villager/profession_level/emerald.png",
    "assets/minecraft/textures/entity/zombie_villager/profession_level/diamond.png",
];

pub fn villager_type_slot(kind: i32) -> u16 {
    let start = alex_slot() + 1;
    let index = usize::try_from(kind)
        .ok()
        .filter(|&i| i < VILLAGER_TYPES.len())
        .unwrap_or(VILLAGER_PLAINS_INDEX);
    start + index as u16
}

pub fn villager_profession_slot(profession: i32) -> Option<u16> {
    let start = alex_slot() + 1 + VILLAGER_TYPES.len() as u16;
    let index = match profession {
        1..=14 => profession as usize - 1,
        _ => return None,
    };
    Some(start + index as u16)
}

pub fn villager_level_slot(profession: i32, level: i32) -> Option<u16> {
    if profession <= 0 || profession == 11 {
        return None;
    }
    let start = alex_slot() + 1 + VILLAGER_TYPES.len() as u16 + VILLAGER_PROFESSIONS.len() as u16;
    let index = usize::try_from(level - 1)
        .ok()
        .filter(|&i| i < VILLAGER_LEVELS.len())?;
    Some(start + index as u16)
}

/// The first texture cell of the zombie villager's biome types, professions and level badges
/// (the same order as the villager's), after the villager's.
const fn zombie_villager_start() -> u16 {
    alex_slot()
        + 1
        + VILLAGER_TYPES.len() as u16
        + VILLAGER_PROFESSIONS.len() as u16
        + VILLAGER_LEVELS.len() as u16
}

pub fn zombie_villager_type_slot(kind: i32) -> u16 {
    let index = usize::try_from(kind)
        .ok()
        .filter(|&i| i < ZOMBIE_VILLAGER_TYPES.len())
        .unwrap_or(VILLAGER_PLAINS_INDEX);
    zombie_villager_start() + index as u16
}

pub fn zombie_villager_profession_slot(profession: i32) -> Option<u16> {
    let index = match profession {
        1..=14 => profession as usize - 1,
        _ => return None,
    };
    Some(zombie_villager_start() + ZOMBIE_VILLAGER_TYPES.len() as u16 + index as u16)
}

pub fn zombie_villager_level_slot(profession: i32, level: i32) -> Option<u16> {
    if profession <= 0 || profession == 11 {
        return None;
    }
    let index = usize::try_from(level - 1)
        .ok()
        .filter(|&i| i < ZOMBIE_VILLAGER_LEVELS.len())?;
    Some(
        zombie_villager_start()
            + (ZOMBIE_VILLAGER_TYPES.len() + ZOMBIE_VILLAGER_PROFESSIONS.len()) as u16
            + index as u16,
    )
}

/// Texture cells of the sixteen default skins that have none of their own: the slim Alex and the
/// wide Steve (indices 0 and 15) use the Alex and player cells, the rest follow the villager
/// layers.
pub const EXTRA_DEFAULT_SKINS: usize = 16;

const fn extra_default_start() -> u16 {
    zombie_villager_start()
        + (ZOMBIE_VILLAGER_TYPES.len()
            + ZOMBIE_VILLAGER_PROFESSIONS.len()
            + ZOMBIE_VILLAGER_LEVELS.len()) as u16
}

/// The body texture cell of default skin `index` (0 to 17, see [`default_skin_index`]).
pub fn default_skin_slot(index: usize) -> u16 {
    match index {
        0 => alex_slot(),
        15 => steve_slot(),
        1..=14 => extra_default_start() + index as u16 - 1,
        _ => extra_default_start() + index.min(17) as u16 - 2,
    }
}

/// How many cells hold textures that never change.
pub const fn fixed_cells() -> u16 {
    extra_default_start() + EXTRA_DEFAULT_SKINS as u16
}

pub fn skin_ring_start() -> u16 {
    Area::Skins.start()
}

pub fn texture_plan() -> Vec<(u16, &'static str, [u32; 2])> {
    let mut plan = Vec::new();
    for (i, model) in MODELS.iter().enumerate() {
        plan.push((mob_base_slot(i), model.texture, model.tex_size));
        if let (Some(slot), Some(path)) = (mob_overlay_slot(i), model.overlay_texture) {
            // The breeze's wind is a 128 x 128 texture on a 32 x 32 model: its quads address it
            // in its own texels.
            let size = if model.name == "minecraft:breeze" {
                [128, 128]
            } else {
                model.tex_size
            };
            plan.push((slot, path, size));
        }
        if let (Some(slot), Some(path)) = (mob_eyes_slot(i), model.eyes_texture) {
            plan.push((slot, path, model.tex_size));
        }
        for (layer, glow) in model.glow.iter().enumerate() {
            if let Some(slot) = mob_glow_slot(i, layer) {
                plan.push((slot, glow.texture, model.tex_size));
            }
        }
    }
    plan.push((alex_slot(), ALEX_TEXTURE, [64, 64]));
    for (next, path) in (alex_slot() + 1..).zip(
        VILLAGER_TYPES
            .iter()
            .chain(VILLAGER_PROFESSIONS.iter())
            .chain(VILLAGER_LEVELS.iter()),
    ) {
        plan.push((next, *path, VILLAGER_TEX_SIZE));
    }
    for (next, path) in (zombie_villager_start()..).zip(
        ZOMBIE_VILLAGER_TYPES
            .iter()
            .chain(ZOMBIE_VILLAGER_PROFESSIONS.iter())
            .chain(ZOMBIE_VILLAGER_LEVELS.iter()),
    ) {
        plan.push((next, *path, VILLAGER_TEX_SIZE));
    }
    for index in (1..=14).chain(16..=17) {
        plan.push((
            default_skin_slot(index),
            default_skin_path_static(index),
            [64, 64],
        ));
    }
    debug_assert!(usize::from(fire_slot(1)) < usize::from(SHEET_SLOTS));
    plan
}

/// The first texture cell of the arrow and trident textures.
pub fn projectile_start() -> u16 {
    Area::Projectiles.start()
}

/// The first texture cell after the paintings, frames and orb.
#[cfg(test)]
pub fn hanging_end() -> u16 {
    hanging::hanging_start() + hanging::CELLS
}

/// The jar paths of the arrow and trident textures and their cells.
pub fn projectile_textures() -> impl Iterator<Item = (u16, &'static str)> {
    let start = projectile_start();
    debug_assert!(usize::from(start) + PROJECTILE_TEXTURES.len() <= usize::from(SHEET_SLOTS));
    PROJECTILE_TEXTURES
        .iter()
        .enumerate()
        .map(move |(i, path)| (start + i as u16, *path))
}

/// The two animated fire strips, whose current frames the entity sheet and the screen
/// overlay show.
pub struct FireAnimation {
    strips: [(Image, u64); 2],
    shown: [Option<u64>; 2],
}

impl FireAnimation {
    /// `None` unless both strips are stacks of square frames that fit a sheet cell.
    pub fn new(strips: [(Image, u64); 2]) -> Option<Self> {
        let fits = |(image, _): &(Image, u64)| {
            image.width > 0
                && image.width <= mako_render::v774::CELL_SIZE
                && image.height >= image.width
                && image.height.is_multiple_of(image.width)
                && image.rgba.len() == image.width as usize * image.height as usize * 4
        };
        strips.iter().all(fits).then_some(Self {
            strips,
            shown: [None; 2],
        })
    }

    pub fn overlay_strip(&self) -> &Image {
        &self.strips[1].0
    }

    fn frame(&self, index: usize, clock: f32) -> u64 {
        let (image, ticks) = &self.strips[index];
        let frames = u64::from(image.height / image.width);
        clock as u64 / ticks.max(&1) % frames
    }

    /// The frame number the overlay shows at `clock` game ticks.
    pub fn overlay_frame(&self, clock: f32) -> u64 {
        self.frame(1, clock)
    }

    /// Forgets what the sheet holds, after the sheet was recreated.
    pub fn reset(&mut self) {
        self.shown = [None; 2];
    }

    /// Hands `write` the frames the sheet does not show yet, as (cell, size, texels).
    pub fn update(&mut self, clock: f32, mut write: impl FnMut(u16, [u32; 2], &[u8]) -> bool) {
        for index in 0..2 {
            let frame = self.frame(index, clock);
            if self.shown[index] == Some(frame) {
                continue;
            }
            let image = &self.strips[index].0;
            let side = image.width as usize;
            let bytes = side * side * 4;
            let start = frame as usize * bytes;
            let texels = &image.rgba[start..start + bytes];
            if write(fire_slot(index), [image.width; 2], texels) {
                self.shown[index] = Some(frame);
            }
        }
    }
}

/// The texture cell of one of the two fire frames (`0` or `1`).
pub fn fire_slot(index: usize) -> u16 {
    Area::Fire.start() + index as u16
}

/// The texture cell of the enchantment glint (64 x 64).
pub fn glint_slot() -> u16 {
    Area::Glint.start()
}

/// The texture cell of the round ground shadow.
pub fn shadow_slot() -> u16 {
    Area::Shadow.start()
}

/// The top left cell of the dragon's 256 by 256 texture, a block of 2 by 2 cells.
pub fn dragon_slot() -> u16 {
    Area::DragonAndSkins.start() + SKINS_BESIDE_THE_DRAGON as u16
}

/// The ground shadow cell, the size of the jar's `textures/misc/shadow.png`.
pub const SHADOW_CELL: u32 = 64;

/// The ground shadow texture when the jar's cannot be read: the same hard-edged disk.
pub fn shadow_texture() -> Vec<u8> {
    let mut rgba = vec![0; (SHADOW_CELL * SHADOW_CELL * 4) as usize];
    let half = SHADOW_CELL as f32 / 2.0;
    for (index, pixel) in rgba.chunks_mut(4).enumerate() {
        let index = index as u32;
        let dx = (index % SHADOW_CELL) as f32 + 0.5 - half;
        let dy = (index / SHADOW_CELL) as f32 + 0.5 - half;
        pixel[3] = ((half - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) * 255.0) as u8;
    }
    rgba
}

/// The longest radius a display's shadow is drawn with (Minecraft Wiki, "Display").
const MAX_SHADOW_RADIUS: f32 = 32.0;
const MAX_SHADOW_DEPTH: i32 = 16;
/// The most blocks looked at for one shadow. Only a display's can come near it: one over 15 blocks wide
/// to each side reaches less far down.
const MAX_SHADOW_BLOCKS: usize = 16_384;

/// What casts a round shadow: a disk of `radius` blocks around the feet at `feet`, `strength`
/// 1 for every entity but a display.
struct Shadow {
    feet: DVec3,
    radius: f32,
    strength: f32,
    /// The body stands on it: the part right under the feet does not show.
    covered: bool,
    /// How far it is drawn from where it falls: that of something picked up flies along.
    moved: DVec3,
}

/// How near the feet a surface is for the body to stand on it.
const STANDS_ON: f64 = 0.05;

/// How much nearer to the eye than its block a shadow is drawn, as a part of its distance: enough
/// to win against the block, too little to reach the soles of a creaking a thousandth of a block
/// above it, which the real client draws over the shadow (`1.21.11-model-mobs/g2_front`).
const SHADOW_NEARER: f64 = 1.0 / 4096.0;

/// The strength left of a shadow of strength `strength` seen from `distance_squared` away
/// (gone at 16 blocks).
fn shadow_weight(strength: f32, distance_squared: f32) -> f32 {
    strength * (1.0 - distance_squared / 256.0)
}

/// How opaque the part of a shadow is that lies `height` blocks under the feet. Fitted on real
/// frames (`1.21.11-shots-displays2/shadows`: 0.28, 0.30, 0.03 and 1.0 for strengths 1, 1, 0.4
/// and 5 at 0.6 blocks; mobs one block up: 0.22).
fn shadow_alpha(weight: f32, height: f32) -> f32 {
    ((weight - height / 2.0) * 0.5).clamp(0.0, 1.0)
}

/// The blocks shadows fall on and the light there.
struct Ground<'a> {
    blocks: Option<&'a mako_physics_v774::WorldCollider<'a>>,
    /// The levels of light the sky has lost to the night and the weather.
    lost: u8,
}

impl Ground<'_> {
    /// How much of a shadow the light over the block at `pos` leaves.
    fn light(&self, world: &World, pos: [i32; 3]) -> f32 {
        let [sky, block] = light_in(world, pos);
        shadow_light(sky.saturating_sub(self.lost).max(block))
    }
}

/// The light of the sky and of blocks in a cell.
fn light_in(world: &World, [x, y, z]: [i32; 3]) -> [u8; 2] {
    [
        world.sky_light(x, y, z).unwrap_or(15),
        world.block_light(x, y, z).unwrap_or(0),
    ]
}

/// The part of a shadow that light of `level` leaves: the brightness curve of the Minecraft Wiki
/// ("Light"), and nothing below level 4. Measured under 14 lamps' distances and at five times of the
/// day, 0.03 off (`1.21.11-shots-shadow-light`, oracle run 52183757237).
fn shadow_light(level: u8) -> f32 {
    if level < 4 {
        return 0.0;
    }
    let share = f32::from(level.min(15)) / 15.0;
    share / (4.0 - 3.0 * share)
}

/// Whether the block is a whole cube that one can see, the only kind a shadow lies on: it falls through
/// a barrier (`1.21.11-shots-shadow/shadow_blocks`, oracle run 52188320839).
fn full_block(
    blocks: &mako_physics_v774::WorldCollider<'_>,
    [x, y, z]: [i32; 3],
    boxes: &mut Vec<mako_physics_v774::Aabb>,
) -> bool {
    use mako_physics_v774::CollisionWorld;
    let state = blocks.world.block(x, y, z);
    if state.and_then(|state| blocks.registry.short_name(state)) == Some("barrier") {
        return false;
    }
    boxes.clear();
    blocks.block_boxes(x, y, z, boxes);
    matches!(boxes[..], [b]
        if b.max_x - b.min_x > 0.999 && b.max_y - b.min_y > 0.999 && b.max_z - b.min_z > 0.999)
}

/// The lowest surface a shadow lies on: it reaches no farther down than to its side, and into the block
/// there. Displays of the radii 0.25 and 0.75 at ten heights and of two strengths
/// (`1.21.11-shots-kinds/shadow_reach*`, oracle run 52193586833).
fn lowest_ground(feet: f64, radius: f64, weight: f32) -> i32 {
    (feet - radius.min(f64::from(2.0 * weight))).floor() as i32
}

/// Draws `shadow` block by block: in every column under its disk, the part of the disk over the top of
/// every full block at or under the feet, so that one behind glass shows too, each in the light over that
/// block. With no blocks to look at, the ground is flat at the feet. Returns how many blocks it looked at.
fn push_shadow(
    shadow: Shadow,
    camera: &Camera,
    ground: &Ground<'_>,
    boxes: &mut Vec<mako_physics_v774::Aabb>,
    mesh: &mut EntityMeshV774,
) -> usize {
    let Shadow {
        feet,
        radius,
        strength,
        covered,
        moved,
    } = shadow;
    if radius <= 0.0 {
        return 0;
    }
    let weight = shadow_weight(strength, (feet - camera.eye()).length_squared() as f32);
    if weight <= 0.0 {
        return 0;
    }
    let radius = f64::from(radius.min(MAX_SHADOW_RADIUS));
    let origin = camera.render_origin().as_dvec3();
    let [x0, z0] = [feet.x - radius, feet.z - radius];
    let [x1, z1] = [feet.x + radius, feet.z + radius];
    let mut part = |[xa, xb]: [f64; 2], [za, zb]: [f64; 2], surface: f64, light: f32| {
        let alpha = shadow_alpha(weight, (feet.y - surface).max(0.0) as f32) * light;
        if alpha <= 0.0 || covered && feet.y - surface < STANDS_ON {
            return;
        }
        // On the block's face, a hair nearer to the eye: what stands on the block covers it.
        let corner = |x: f64, z: f64| {
            let place = DVec3::new(x, surface, z) + moved;
            (place + (camera.eye() - place) * SHADOW_NEARER - origin).as_vec3()
        };
        let uv = |x: f64, z: f64| {
            [
                ((x - x0) / (2.0 * radius)) as f32,
                ((z - z0) / (2.0 * radius)) as f32,
            ]
        };
        let quad = mako_render::v774::MobQuad {
            corners: [
                corner(xb, zb),
                corner(xa, zb),
                corner(xa, za),
                corner(xb, za),
            ],
            uvs: [uv(xb, zb), uv(xa, zb), uv(xa, za), uv(xb, za)],
            normal: Vec3::Y,
            part: "shadow",
            overlay: false,
            translucent: false,
        };
        mesh.push_shadow(&[quad], shadow_slot(), [SHADOW_CELL; 2], alpha);
    };
    let Some(blocks) = ground.blocks else {
        part([x0, x1], [z0, z1], feet.y, 1.0);
        return 0;
    };
    let across = |from: f64, to: f64| from.floor() as i32..to.ceil() as i32;
    let columns = across(x0, x1).len() * across(z0, z1).len();
    let top = (feet.y + 1e-3).floor() as i32 - 1;
    let depth = (top - lowest_ground(feet.y, radius, weight) + 1)
        .min(MAX_SHADOW_DEPTH)
        .min((MAX_SHADOW_BLOCKS / columns.max(1)) as i32 - 1);
    let mut looked_at = 0;
    for bx in across(x0, x1) {
        for bz in across(z0, z1) {
            for under in (top - depth..=top).rev() {
                looked_at += 1;
                if !full_block(blocks, [bx, under, bz], boxes) {
                    continue;
                }
                part(
                    [x0.max(f64::from(bx)), x1.min(f64::from(bx + 1))],
                    [z0.max(f64::from(bz)), z1.min(f64::from(bz + 1))],
                    f64::from(under + 1),
                    ground.light(blocks.world, [bx, under + 1, bz]),
                );
                // No light gets into this block: the ground under it is hidden or too dark.
                if light_in(blocks.world, [bx, under, bz]) == [0, 0] {
                    break;
                }
            }
        }
    }
    looked_at
}

/// A slime is a little smaller than its size, a magma cube is not. This and what follows is read off the
/// recorded models and shadows of `1.21.11-model-sizes` (oracle run 52189019569).
const SLIME_SCALE: f32 = 0.999;

/// Whether the scale attribute makes a shadow wider too. It does for all but these. The size of a phantom
/// leaves its shadow as it is.
fn grows_shadow(name: &str) -> bool {
    !matches!(
        name,
        "minecraft:slime" | "minecraft:magma_cube" | "minecraft:pufferfish"
    )
}

/// Whether a piglin looks at what it has in its off hand: only at gold it likes
/// (`1.21.11-shots-kinds3/piglin_offhand`, oracle run 52206739696).
fn admires(world: &World, piglin: &mako_world_v774::Entity) -> bool {
    piglin.equipment.get(&OFF_HAND).is_some_and(|stack| {
        !stack.is_empty() && world.registries.item_in_tag("piglin_loved", stack.item_id)
    })
}

/// How far a shadow reaches from the feet, in blocks.
fn shadow_radius(name: &str, baby: bool, slime_size: i32) -> f32 {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    if let Some(radius) = shadow_size::recorded(short, baby) {
        return radius;
    }
    let base = match short {
        "slime" | "magma_cube" => 0.25 * slime_size.max(1) as f32,
        "item" | "item_frame" => 0.0,
        _ => 0.5,
    };
    if baby { base * 0.5 } else { base }
}

pub const fn steve_slot() -> u16 {
    PLAYER_MODEL as u16
}

/// Which of the eighteen default skins a player without a downloaded one wears: the slim ones
/// first, then the wide ones, both in the order of `DEFAULT_SKIN_NAMES`, picked by the UUID's
/// Java hash modulo 18 (measured on the real 1.21.11 client, 67 ids).
pub fn default_skin_index(uuid: u128) -> usize {
    let bits = (uuid >> 64) as u64 ^ uuid as u64;
    let hash = (bits >> 32) as i32 ^ bits as i32;
    hash.rem_euclid(18) as usize
}

/// The jar path of default skin `index` (0 to 17).
pub fn default_skin_path(index: usize) -> String {
    default_skin_path_static(index).to_string()
}

/// The cape's turn back and to the side beyond its rest (radians) while its wearer is `lag` blocks
/// ahead of the point it trails toward; `step` is the swing of the own walk in degrees. In the real
/// client a block ahead is 100 degrees, a block up or down 10 (fitted: 99.6, to the side 99.9, and
/// 9.99), and the cape takes half of the first two, exact to 0.03 degrees in 864 recorded capes
/// (`1.21.11-model-cape`, oracle run 52167150875).
fn cape_swing(lag: [f32; 3], body_yaw: f32, step: f32) -> [f32; 2] {
    let (sin, cos) = body_yaw.to_radians().sin_cos();
    let forward = -sin * lag[0] + cos * lag[2];
    let right = -cos * lag[0] - sin * lag[2];
    let lean = (forward * 100.0).clamp(0.0, 150.0) / 2.0;
    let lift = (-lag[1] * 10.0).clamp(-6.0, 32.0);
    let side = (right * 100.0).clamp(-20.0, 20.0) / 2.0;
    [(lean + lift + step).to_radians(), side.to_radians()]
}

/// How fast the wearer of a cape moves, from 0 to 1, by how far it is ahead of the point the cape
/// trails toward.
fn cape_speed(lag: [f32; 3]) -> f32 {
    const RUNNING: f32 = 0.6;
    (Vec3::from(lag).length() / RUNNING).min(1.0)
}

/// Size of a cape or elytra texture.
const CAPE_TEX_SIZE: [u32; 2] = [64, 32];

/// The entity-sheet cell of a texture named by a resource location (`entity/equipment/wings/
/// elytra`, the namespace and the `.png` left off), with its size.
fn sheet_texture(location: &str) -> Option<(u16, [u32; 2])> {
    let path = location.strip_prefix("minecraft:").unwrap_or(location);
    MODELS.iter().enumerate().find_map(|(index, model)| {
        let name = model
            .texture
            .strip_prefix("assets/minecraft/textures/")?
            .strip_suffix(".png")?;
        (name == path).then_some((mob_base_slot(index), CAPE_TEX_SIZE))
    })
}

/// A texture of the jar or a pack named by a resource location, as the cells of [`trims`] know it.
/// `kind` is [`trims::TEXTURE`] or [`trims::SKIN`].
fn pack_texture(location: &str, kind: &str) -> Option<String> {
    let (namespace, name) = custom_armour::split(location)?;
    Some(format!("{kind}assets/{namespace}/textures/{name}.png"))
}

fn pack_look(key: &str) -> trims::TrimLook<'_> {
    trims::TrimLook {
        pattern: key,
        palette: "",
        darker: false,
        leggings: false,
    }
}

/// The default skin whose jar texture a resource location (`minecraft:entity/player/wide/kai`,
/// the namespace and the `.png` left off) names.
pub(crate) fn default_skin_index_of(location: &str) -> Option<usize> {
    let path = location.strip_prefix("minecraft:").unwrap_or(location);
    (0..18).find(|&index| {
        default_skin_path_static(index)
            .strip_prefix("assets/minecraft/textures/")
            .and_then(|p| p.strip_suffix(".png"))
            == Some(path)
    })
}

fn default_skin_path_static(index: usize) -> &'static str {
    const PATHS: [&str; 18] = [
        "assets/minecraft/textures/entity/player/slim/alex.png",
        "assets/minecraft/textures/entity/player/slim/ari.png",
        "assets/minecraft/textures/entity/player/slim/efe.png",
        "assets/minecraft/textures/entity/player/slim/kai.png",
        "assets/minecraft/textures/entity/player/slim/makena.png",
        "assets/minecraft/textures/entity/player/slim/noor.png",
        "assets/minecraft/textures/entity/player/slim/steve.png",
        "assets/minecraft/textures/entity/player/slim/sunny.png",
        "assets/minecraft/textures/entity/player/slim/zuri.png",
        "assets/minecraft/textures/entity/player/wide/alex.png",
        "assets/minecraft/textures/entity/player/wide/ari.png",
        "assets/minecraft/textures/entity/player/wide/efe.png",
        "assets/minecraft/textures/entity/player/wide/kai.png",
        "assets/minecraft/textures/entity/player/wide/makena.png",
        "assets/minecraft/textures/entity/player/wide/noor.png",
        "assets/minecraft/textures/entity/player/wide/steve.png",
        "assets/minecraft/textures/entity/player/wide/sunny.png",
        "assets/minecraft/textures/entity/player/wide/zuri.png",
    ];
    PATHS[index.min(17)]
}

fn default_slot(uuid: u128) -> u16 {
    default_skin_slot(default_skin_index(uuid))
}

/// The default skin a player without a downloaded one wears, the way the
/// entity renderer picks it.
pub fn default_skin_model(uuid: u128) -> SkinModel {
    if default_skin_index(uuid) < 9 {
        SkinModel::Slim
    } else {
        SkinModel::Classic
    }
}

/// Entities named Dinnerbone or Grumm are drawn upside down (Minecraft Wiki, "Easter eggs").
fn is_upside_down_name(name: &str) -> bool {
    matches!(name, "Dinnerbone" | "Grumm")
}

/// Whether the real client turns `entity` upside down: a player named Dinnerbone or Grumm whose
/// skin shows the cape layer (measured: oracle run of `1.21.11-shots-players` 21 and 25), or a
/// living entity whose custom name is plain text of one of the two names. An armour stand stays
/// upright (the same scene 21, picture `d`).
pub fn upside_down(world: &World, entity: &mako_world_v774::Entity, kind: &str) -> bool {
    if kind == "minecraft:player" {
        return world
            .players
            .get(entity.uuid)
            .is_some_and(|info| is_upside_down_name(&info.name))
            && skin_parts::shows_cape(kind, entity);
    }
    kind != "minecraft:armor_stand" && plain_name(entity).is_some_and(is_upside_down_name)
}

/// The name an entity was given, when it is a plain text.
pub fn plain_name(entity: &mako_world_v774::Entity) -> Option<&str> {
    let Some(EntityDataValue::OptionalComponent(Some(name))) =
        entity.metadata.get(&META_CUSTOM_NAME)
    else {
        return None;
    };
    match name.as_ref() {
        Nbt::String(text) => Some(text),
        Nbt::Compound(_) if name.get("extra").is_none() => match name.get("text") {
            Some(Nbt::String(text)) => Some(text),
            _ => None,
        },
        _ => None,
    }
}

const META_CUSTOM_NAME: u8 = 2;
/// Mixed into a wearer's uuid to cache the profile of the player head it wears apart from its
/// own skin.
const HEAD_PROFILE_KEY: u128 = 1 << 100;

enum SkinState {
    /// `body` is set when the skin takes a cell once it is loaded; a face alone takes none.
    Loading {
        body: bool,
    },
    Ready(usize),
    /// The download failed at this time; it is tried again after [`RETRY_AFTER`].
    Missing(Instant),
}

/// How long a texture that failed to load (offline for a moment, a server error) stays on the
/// default skin before it is requested again.
const RETRY_AFTER: Duration = Duration::from_secs(30);

struct Done {
    hash: String,
    image: Option<Image>,
    cape: bool,
}

enum Source {
    Url(String),
    /// A PNG that is already here.
    Picture(Arc<[u8]>),
}

struct Job {
    hash: String,
    source: Source,
    /// A cape (64 x 32, kept in the top half of its cell) instead of a skin.
    cape: bool,
}

/// A 64 x 32 cape in a 64 x 64 skin cell, the rest clear. Its clear texels stay clear: the cape is
/// drawn solid all the same, but wings with its picture are cut out along them.
fn cape_cell(cape: &Image) -> Image {
    let mut cell = Image {
        width: 64,
        height: 64,
        rgba: vec![0; 64 * 64 * 4],
    };
    let used = cape.rgba.len().min(64 * 32 * 4);
    cell.rgba[..used].copy_from_slice(&cape.rgba[..used]);
    cell
}

fn decode_job(bytes: &[u8], cape: bool) -> Option<Image> {
    if cape {
        player_cape(bytes).ok().map(|image| cape_cell(&image))
    } else {
        player_skin(bytes).ok()
    }
}

fn read_cached(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_TEXTURE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_TEXTURE_BYTES).then_some(bytes)
}

fn write_cached(path: &Path, bytes: &[u8]) {
    let Some(dir) = path.parent() else { return };
    let temp = path.with_extension("part");
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&temp, bytes))
        .and_then(|()| std::fs::rename(&temp, path));
    if let Err(error) = written {
        log::debug!("cannot cache a skin: {error}");
        let _ = std::fs::remove_file(&temp);
    }
}

fn load_skin(auth: Option<&Auth>, cache: Option<&Path>, job: &Job) -> Option<Image> {
    let url = match &job.source {
        Source::Url(url) => url,
        Source::Picture(png) => return decode_job(png, job.cape),
    };
    let path = cache.map(|dir| dir.join("skins").join(format!("{}.png", job.hash)));
    if let Some(path) = &path
        && let Some(bytes) = read_cached(path)
    {
        if let Some(image) = decode_job(&bytes, job.cape) {
            return Some(image);
        }
        let _ = std::fs::remove_file(path);
    }
    let bytes = match auth?.fetch_skin(url) {
        Ok(bytes) => bytes,
        Err(error) => {
            log::debug!("cannot download a v774 skin: {error}");
            return None;
        }
    };
    let image = decode_job(&bytes, job.cape)?;
    if let Some(path) = &path {
        write_cached(path, &bytes);
    }
    Some(image)
}

fn spawn_worker(cache: Option<PathBuf>, done: &Sender<Done>) -> Option<Sender<Job>> {
    let (jobs, rx) = channel::<Job>();
    let done = done.clone();
    let spawned = std::thread::Builder::new()
        .name("mako-v774-skins".into())
        .spawn(move || {
            let auth = Auth::new(Endpoints::default()).ok();
            while let Ok(job) = rx.recv() {
                let image = load_skin(auth.as_ref(), cache.as_deref(), &job);
                if done
                    .send(Done {
                        hash: job.hash,
                        image,
                        cape: job.cape,
                    })
                    .is_err()
                {
                    return;
                }
            }
        });
    spawned.is_ok().then_some(jobs)
}

pub struct EntityTextures {
    states: FxHashMap<String, SkinState>,
    jobs: Option<Sender<Job>>,
    done_tx: Sender<Done>,
    done: Receiver<Done>,
    ring: [Option<SkinCell>; SKIN_CELLS],
    own: Option<String>,
    frame: u64,
    cache: Option<PathBuf>,
    uploads: Vec<(u16, Image)>,
    faces: Vec<(String, Image, Image)>,
    /// The faces of the skins already loaded, `None` for a picture without one.
    known_faces: FxHashMap<String, Option<(Image, Image)>>,
}

struct SkinCell {
    hash: String,
    used: u64,
}

impl Default for EntityTextures {
    fn default() -> Self {
        let (done_tx, rx) = channel();
        Self {
            states: FxHashMap::default(),
            jobs: None,
            done_tx,
            done: rx,
            ring: [const { None }; SKIN_CELLS],
            own: None,
            frame: 0,
            cache: cache_dir(),
            uploads: Vec::new(),
            faces: Vec::new(),
            known_faces: FxHashMap::default(),
        }
    }
}

impl EntityTextures {
    fn ring_slot(index: usize) -> u16 {
        let Some(extra) = index.checked_sub(SKIN_RING_SLOTS) else {
            return skin_ring_start() + index as u16;
        };
        let (row, column) = (
            extra / SKINS_BESIDE_THE_DRAGON,
            extra % SKINS_BESIDE_THE_DRAGON,
        );
        Area::DragonAndSkins.start() + row as u16 * COLUMNS + column as u16
    }

    pub fn skin_slot(&mut self, url: &str) -> Option<u16> {
        self.texture_slot(url, false)
    }

    /// The cell of the local player's skin, which always gets one.
    pub fn own_skin_slot(&mut self, url: &str) -> Option<u16> {
        let hash = texture_hash(url)?;
        if self.own.as_deref() != Some(hash) {
            self.own = Some(hash.to_string());
        }
        self.texture_slot(url, false)
    }

    /// The cell of a cape, loaded like a skin.
    pub fn cape_slot(&mut self, url: &str) -> Option<u16> {
        self.texture_slot(url, true)
    }

    /// Delivers the face of a skin that is only shown as a face; it takes no cell.
    pub fn request_face(&mut self, url: &str) {
        let Some(hash) = texture_hash(url) else {
            return;
        };
        if let Some(known) = self.known_faces.get(hash) {
            if let Some((face, hat)) = known {
                self.faces
                    .push((hash.to_string(), face.clone(), hat.clone()));
            }
            return;
        }
        match self.states.get(hash) {
            Some(SkinState::Loading { .. } | SkinState::Ready(_)) => {}
            Some(SkinState::Missing(at)) if at.elapsed() < RETRY_AFTER => {}
            Some(SkinState::Missing(_)) | None => {
                self.load(hash, Source::Url(url.to_string()), false, false);
            }
        }
    }

    /// The cell of a cape whose PNG is already here. `name` is no hash, so no address of a server
    /// can stand for it.
    fn picture_slot(&mut self, name: &str, png: &Arc<[u8]>) -> Option<u16> {
        self.slot_of(name, true, || Source::Picture(Arc::clone(png)))
    }

    fn texture_slot(&mut self, url: &str, cape: bool) -> Option<u16> {
        self.slot_of(texture_hash(url)?, cape, || Source::Url(url.to_string()))
    }

    fn slot_of(&mut self, hash: &str, cape: bool, source: impl FnOnce() -> Source) -> Option<u16> {
        let own = self.own.as_deref() == Some(hash);
        match self.states.get(hash) {
            Some(SkinState::Ready(index)) => {
                let index = *index;
                if let Some(cell) = &mut self.ring[index] {
                    cell.used = self.frame;
                }
                return Some(Self::ring_slot(index));
            }
            Some(SkinState::Loading { body: true }) => return None,
            Some(SkinState::Loading { body: false }) => {
                if (own || self.has_room())
                    && let Some(SkinState::Loading { body }) = self.states.get_mut(hash)
                {
                    *body = true;
                }
                return None;
            }
            Some(SkinState::Missing(at)) if at.elapsed() < RETRY_AFTER => return None,
            Some(SkinState::Missing(_)) | None => {}
        }
        if own || self.has_room() {
            self.load(hash, source(), cape, true);
        }
        None
    }

    fn load(&mut self, hash: &str, source: Source, cape: bool, body: bool) {
        if self.states.len() >= MAX_LOADED_SKINS && !self.states.contains_key(hash) {
            self.states.retain(
                |_, state| !matches!(state, SkinState::Missing(at) if at.elapsed() >= RETRY_AFTER),
            );
            if self.states.len() >= MAX_LOADED_SKINS && self.own.as_deref() != Some(hash) {
                return;
            }
        }
        if self.jobs.is_none() {
            self.jobs = spawn_worker(self.cache.clone(), &self.done_tx);
        }
        let job = Job {
            hash: hash.to_string(),
            source,
            cape,
        };
        let sent = self.jobs.as_ref().is_some_and(|j| j.send(job).is_ok());
        let state = if sent {
            SkinState::Loading { body }
        } else {
            SkinState::Missing(Instant::now())
        };
        self.states.insert(hash.to_string(), state);
    }

    fn evictable(&self, index: usize) -> bool {
        self.ring[index].as_ref().is_none_or(|cell| {
            self.frame - cell.used > SKIN_KEEP_FRAMES
                && self.own.as_deref() != Some(cell.hash.as_str())
        })
    }

    /// Whether one more skin would find a cell, counting those still loading.
    fn has_room(&self) -> bool {
        let loading = self
            .states
            .values()
            .filter(|state| matches!(state, SkinState::Loading { body: true }))
            .count();
        (0..SKIN_CELLS)
            .filter(|&index| self.evictable(index))
            .count()
            > loading
    }

    fn claim(&self, own: bool) -> Option<usize> {
        if let Some(free) = self.ring.iter().position(Option::is_none) {
            return Some(free);
        }
        let used = |index: &usize| self.ring[*index].as_ref().map_or(0, |cell| cell.used);
        (0..SKIN_CELLS)
            .filter(|&index| self.evictable(index))
            .min_by_key(used)
            .or_else(|| own.then(|| (0..SKIN_CELLS).min_by_key(used)).flatten())
    }

    fn remember_face(&mut self, hash: &str, image: &Image) {
        let face = crate::heads::face_layers(image);
        if let Some((face, hat)) = &face {
            self.faces
                .push((hash.to_string(), face.clone(), hat.clone()));
        }
        if self.known_faces.len() >= MAX_KNOWN_FACES {
            let states = &self.states;
            self.known_faces.retain(|hash, _| states.contains_key(hash));
        }
        self.known_faces.insert(hash.to_string(), face);
    }

    /// Called once per drawn frame, before the frame looks its skins up.
    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.frame += 1;
        while let Ok(done) = self.done.try_recv() {
            let Some(image) = done.image else {
                self.states
                    .insert(done.hash, SkinState::Missing(Instant::now()));
                continue;
            };
            if !done.cape {
                self.remember_face(&done.hash, &image);
            }
            let body = matches!(
                self.states.get(&done.hash),
                Some(SkinState::Loading { body: true })
            );
            let own = self.own.as_deref() == Some(done.hash.as_str());
            let Some(index) = body.then(|| self.claim(own)).flatten() else {
                self.states.remove(&done.hash);
                continue;
            };
            if let Some(old) = self.ring[index].take() {
                self.states.remove(&old.hash);
            }
            self.ring[index] = Some(SkinCell {
                hash: done.hash.clone(),
                used: self.frame,
            });
            self.states.insert(done.hash, SkinState::Ready(index));
            self.uploads.push((Self::ring_slot(index), image));
        }
        self.uploads.drain(..)
    }
}

/// A player's `textures` property, decoded once.
struct ParsedSkin {
    /// The property value this was decoded from.
    value: String,
    url: Option<String>,
    cape_url: Option<String>,
    model: SkinModel,
}

/// The value of the `textures` property.
fn textures_of(properties: &[ProfileProperty]) -> Option<&str> {
    let property = properties.iter().find(|p| p.name == "textures")?;
    Some(&property.value)
}

/// The decoded `textures` property of each player, so the base64 JSON is
/// only parsed again when a Player Info update brings a different value.
#[derive(Default)]
struct SkinProperties {
    parsed: FxHashMap<u128, ParsedSkin>,
    /// The own player while Nick Hider hides the skin.
    hidden: Option<u128>,
}

impl SkinProperties {
    fn get(&mut self, uuid: u128, properties: &[ProfileProperty]) -> Option<&ParsedSkin> {
        self.decoded(uuid, textures_of(properties)?)
    }

    fn decoded(&mut self, uuid: u128, value: &str) -> Option<&ParsedSkin> {
        if self.hidden == Some(uuid) {
            return None;
        }
        let fresh = self
            .parsed
            .get(&uuid)
            .is_some_and(|parsed| parsed.value == value);
        if !fresh {
            if self.parsed.len() >= MAX_PARSED_SKINS {
                self.parsed.clear();
            }
            let textures = parse_textures(value);
            self.parsed.insert(
                uuid,
                ParsedSkin {
                    value: value.to_string(),
                    model: textures.as_ref().map_or(SkinModel::Classic, |t| t.model),
                    cape_url: textures.as_ref().and_then(|t| t.cape_url.clone()),
                    url: textures.and_then(|t| t.skin_url),
                },
            );
        }
        self.parsed.get(&uuid)
    }
}

impl SkinProperties {
    /// The skin last decoded for `uuid`, kept after the player left the tab list: servers add
    /// an NPC to the list, spawn it and remove the entry again, and the real client keeps the
    /// skin it looked up for the entity.
    fn last(&self, uuid: u128) -> Option<&ParsedSkin> {
        self.parsed.get(&uuid)
    }
}

/// The local player's skin from the Mojang profile of the signed-in account, for when the
/// server's Player Info does not carry one (offline-mode servers, singleplayer, proxies).
#[derive(Default)]
struct OwnProfile {
    uuid: Option<u128>,
    parsed: Option<ParsedSkin>,
    pending: Option<Receiver<Option<ParsedSkin>>>,
}

fn fetch_own_profile(uuid: u128) -> Option<ParsedSkin> {
    // Mojang accounts have random (version 4) ids; offline and dev ids are version 3, and the
    // profile server knows nothing about them.
    if (uuid >> 76) & 0xf != 4 {
        return None;
    }
    let id = format!("{uuid:032x}");
    let value = Auth::new(Endpoints::default())
        .and_then(|auth| auth.profile_textures(&id))
        .map_err(|error| log::debug!("cannot read the own profile: {error}"))
        .ok()
        .flatten()?;
    let textures = parse_textures(&value)?;
    Some(ParsedSkin {
        value,
        model: textures.model,
        cape_url: textures.cape_url,
        url: textures.skin_url,
    })
}

impl OwnProfile {
    /// Names the local player; the profile is fetched once, in the background.
    fn set(&mut self, uuid: u128, fetch: impl FnOnce(u128) -> Option<ParsedSkin> + Send + 'static) {
        if self.uuid == Some(uuid) {
            return;
        }
        *self = Self {
            uuid: Some(uuid),
            ..Self::default()
        };
        let (sender, receiver) = channel();
        let spawned = std::thread::Builder::new()
            .name("mako-v774-profile".into())
            .spawn(move || {
                let _ = sender.send(fetch(uuid));
            });
        if spawned.is_ok() {
            self.pending = Some(receiver);
        }
    }

    fn get(&mut self, uuid: u128) -> Option<&ParsedSkin> {
        if self.uuid != Some(uuid) {
            return None;
        }
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok(parsed) => {
                    self.parsed = parsed;
                    self.pending = None;
                }
                Err(TryRecvError::Disconnected) => self.pending = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        self.parsed.as_ref()
    }
}

/// The decoded skin of a player: from the tab list entry's `textures` property, else the one
/// seen last, else (for the local player) the account's profile.
fn player_skin_of<'a>(
    skins: &'a mut SkinProperties,
    own: &'a mut OwnProfile,
    world: &World,
    uuid: u128,
) -> Option<&'a ParsedSkin> {
    if skins.hidden == Some(uuid) {
        return None;
    }
    let listed = world.players.get(uuid);
    if let Some(value) = listed.and_then(|info| textures_of(&info.properties)) {
        return skins.decoded(uuid, value);
    }
    if skins.parsed.contains_key(&uuid) {
        return skins.last(uuid);
    }
    own.get(uuid)
}

/// A map in an item frame, drawn after the entities by the map module.
pub struct FrameMap {
    pub matrix: Mat4,
    pub id: i32,
    pub brightness: f32,
}

fn nearest_first(maps: &mut [FrameMap], eye: Vec3) {
    let middle = Vec3::new(64.0, 64.0, 0.0);
    maps.sort_by_cached_key(|map| {
        let distance = map.matrix.transform_point3(middle).distance_squared(eye);
        // Not below zero, so the bits are in the order of the numbers.
        distance.to_bits()
    });
}

/// What the local player's model is drawn from in third person: where the player stands this
/// frame and what the player wears and holds.
pub struct OwnView<'a> {
    pub id: i32,
    pub uuid: u128,
    /// The model is drawn: the camera is outside the head.
    pub shown: bool,
    /// The camera is in the head. In bed the model is drawn all the same.
    pub from_within: bool,
    /// The feet this frame (interpolated between ticks).
    pub feet: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub pose: mako_physics_v774::Pose,
    pub burning: bool,
    /// Without health, until it respawns.
    pub dead: bool,
    pub invisible: bool,
    pub glowing: bool,
    pub left_handed: bool,
    /// The displayed skin parts of the options, as the client information packet sends them.
    pub skin_parts: u8,
    /// The hand an item is in use in (`true`: the off hand).
    pub using: Option<bool>,
    /// The arrows and the bee stings in the body.
    pub stuck: [i32; 2],
    /// The spin of a riptide launch.
    pub spinning: bool,
    /// The swing of the cape in step with the walk, in degrees.
    pub cape_step: f32,
    /// The stacks by Set Equipment slot: main hand, off hand, feet, legs, chest, head.
    pub equipment: [&'a Slot; 6],
    /// How tall the player is and who sits on it.
    pub height: f32,
    pub riders: &'a [i32],
}

/// What the player in the inventory picture holds.
#[derive(Clone, Copy)]
pub struct PreviewHands {
    /// The selected hotbar slot.
    pub selected: i16,
    pub left_handed: bool,
    /// The skin is not drawn (invisible or spectator); armour and held items are.
    pub hidden: bool,
    /// The outer layers of the skin that are on in Skin Customization.
    pub layers: u8,
    /// Nothing of the inventory is shown, only the skin and the Mako cosmetics.
    pub bare: bool,
}

/// The local player as the entity pass sees it: one entity of its own, so it moves, turns,
/// swings and flashes with the code that draws the other players.
#[derive(Default)]
struct OwnPlayer {
    store: EntityStore,
    motions: Motions,
    id: i32,
    active: bool,
    shown: bool,
    doll: bool,
    /// The yaw of the boat the player sits in: the body turns with it, the head with the look.
    ride_yaw: Option<f32>,
    height: f32,
    riders: Vec<i32>,
}

impl OwnPlayer {
    fn pose(&self) -> Option<mako_world_v774::EntityPose> {
        let mut pose = self.motions.sample(self.id)?;
        // The own model nods with the mouse, not from tick to tick
        // (`1.21.11-model-own/02_own_swim`, oracle run 52144153204).
        pose.pitch = self.store.get(self.id)?.pitch;
        if let Some(yaw) = self.ride_yaw {
            // The head keeps looking where the player looks, the body turns with the boat.
            let look = pose.body_yaw + pose.head_yaw;
            pose.body_yaw = yaw;
            pose.head_yaw = (look - yaw + 180.0).rem_euclid(360.0) - 180.0;
        }
        Some(pose)
    }
}

pub const DOLL_SAMPLE_ITEM: &str = "minecraft:diamond_sword";
const DOLL_EYE: Vec3 = Vec3::new(0.0, 1.0, 100.0);

fn turn_doll(
    pose: &mut mako_world_v774::EntityPose,
    look: mako_render::player_model::InventoryLook,
) {
    let (sin, cos) = (look.body_yaw - pose.body_yaw).to_radians().sin_cos();
    for flat in [&mut pose.velocity, &mut pose.cape_lag] {
        let [x, y, z] = *flat;
        *flat = [x * cos - z * sin, y, x * sin + z * cos];
    }
    pose.body_yaw = look.body_yaw;
    pose.head_yaw = look.head_yaw;
    pose.pitch = look.head_pitch;
}

/// Where an entity is drawn this frame and where it looks.
#[derive(Debug, Clone, Copy)]
pub struct Stance {
    pub feet: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
}

impl From<mako_world_v774::EntityPose> for Stance {
    fn from(pose: mako_world_v774::EntityPose) -> Self {
        Self {
            feet: pose.position,
            yaw: pose.body_yaw + pose.head_yaw,
            pitch: pose.pitch,
        }
    }
}

#[derive(Default)]
pub struct EntitiesV774Client {
    kinds: ById<Kind>,
    extents: ById<Extent>,
    own: OwnPlayer,
    custom_armour: custom_armour::CustomArmour,
    /// The swing of the own cape in step with the walk, in degrees.
    own_cape_step: f32,
    /// Capes ripple while their wearer moves (the Wavy cape mod).
    pub wavy_capes: bool,
    tremble: enderman::Tremble,
    fine: fine_cells::FineCells,
    pub villager_hats: villager_hats::VillagerHats,
    passive: passive::Passive,
    pub motions: Arc<Motions>,
    /// The entity the camera sits in, which is not drawn.
    pub watched: Option<i32>,
    textures: EntityTextures,
    pub cosmetics: cosmetics::Cosmetics,
    skins: SkinProperties,
    worn_heads: worn_head::WornHeads,
    scale_attribute: Option<i32>,
    own_profile: OwnProfile,
    dropped: DroppedItems,
    projectiles: Projectiles,
    shot_objects: shot_objects::ShotObjects,
    bobbers: fishing::Bobbers,
    falling: falling::FallingBlocks,
    moving_blocks: pistons::MovingBlocks,
    pub cages: cages::Cages,
    in_cage: Option<cages::InCage>,
    loose: loose::Loose,
    pickups: pickups::Pickups,
    /// The own player, wherever it is.
    own_place: Option<Collector>,
    hanging: Hanging,
    crystals: end_crystal::Crystals,
    leashes: leash::Leashes,
    trims: trims::Trims,
    frame_maps: Vec<FrameMap>,
    /// The maps whose data has arrived: a frame holds a map's picture only for these (without
    /// data the real client draws the item in a plain frame).
    known_maps: std::collections::HashSet<i32>,
    quads: Vec<mako_render::v774::MobQuad>,
    armour_quads: Vec<mako_render::v774::MobQuad>,
    /// Cape and elytra quads of the entity being drawn, split off its body quads.
    accessory_quads: Vec<mako_render::v774::MobQuad>,
    part_mats: PartMats,
    flame_quads: [Vec<mako_render::v774::MobQuad>; 2],
    flames: bool,
    /// A mob is being drawn into a window, see [`Self::fill_window`].
    in_window: bool,
    window_eye: Option<Vec3>,
    shadows_off: bool,
    draw_range: DrawRange,
    /// The render distance the player chose, within what the server sends.
    chosen_distance: u32,
    lighting: LightingState,
    sky_lost: u8,
    /// The ticks the server counts for its world.
    world_age: i64,
    display_motion: crate::v774_displays::Interpolator,
    /// The boxes of the block a shadow is looking at, kept to not allocate each frame.
    shadow_boxes: Vec<mako_physics_v774::Aabb>,
    /// How many pictures were drawn, for what moves with them.
    pictures: u16,
    frame_dt: f32,
    frozen: bool,
}

/// Mobs that are lit like a lamp wherever they are, but not inside a spawner: block light 15 in
/// every recorded frame, where the mobs next to them have 0 (`1.21.11-mob-items`, oracle runs
/// 52103631793 and 52105508326; in a spawner 52201953638).
fn shines(name: &str) -> bool {
    matches!(
        name,
        "minecraft:allay"
            | "minecraft:blaze"
            | "minecraft:magma_cube"
            | "minecraft:vex"
            | "minecraft:wither"
    )
}

/// A brightness and the tint over it.
type Light = (f32, [f32; 3]);

/// The lighting of the frame, with the light of each pair of light levels once one was asked
/// for: a frame has at most 256, and one curve costs more than finding the entity's cell.
struct LightingState {
    lighting: mako_render::Lighting,
    /// By sky light times 16 plus block light.
    levels: Box<[Cell<Option<Light>>; 256]>,
}

impl Default for LightingState {
    fn default() -> Self {
        Self::new(mako_render::Lighting::FULL)
    }
}

impl LightingState {
    fn new(lighting: mako_render::Lighting) -> Self {
        Self {
            lighting,
            levels: Box::new([const { Cell::new(None) }; 256]),
        }
    }

    fn set(&mut self, lighting: mako_render::Lighting) {
        if self.lighting == lighting {
            return;
        }
        self.lighting = lighting;
        for level in self.levels.iter_mut() {
            *level.get_mut() = None;
        }
    }

    fn levels(&self, sky: u8, block: u8) -> Light {
        let known = (sky < 16 && block < 16)
            .then(|| &self.levels[usize::from(sky) * 16 + usize::from(block)]);
        if let Some(light) = known.and_then(Cell::get) {
            return light;
        }
        let light = self.lighting.against_day(sky, block);
        if let Some(known) = known {
            known.set(Some(light));
        }
        light
    }
}

/// The entity data index of a player's or mannequin's main arm (0 left, 1 right).
const AVATAR_MAIN_HAND: u8 = 15;
/// Whether a player or mannequin has its main hand on the left.
pub fn left_handed(entity: &mako_world_v774::Entity) -> bool {
    matches!(
        entity.metadata.get(&AVATAR_MAIN_HAND),
        Some(EntityDataValue::HumanoidArm(0))
    )
}

/// The arm a hand (`dropped::MAIN_HAND` or the off hand) of an entity holds its item with.
fn arm_place(world: &World, entity: &mako_world_v774::Entity, hand: u8) -> Place {
    if holds_left(world, entity) == (hand == dropped::MAIN_HAND) {
        Place::ThirdPersonLeft
    } else {
        Place::ThirdPersonRight
    }
}

/// Whether an entity has its main hand on the left. Mobs say it with a flag, where armour stands
/// keep other flags.
fn holds_left(world: &World, entity: &mako_world_v774::Entity) -> bool {
    match entity.metadata.get(&AVATAR_MAIN_HAND) {
        Some(EntityDataValue::HumanoidArm(arm)) => *arm == 0,
        Some(EntityDataValue::Byte(flags)) => {
            flags & 0x02 != 0
                && world.registries.entity_type_name(entity.kind) != Some("minecraft:armor_stand")
        }
        _ => false,
    }
}

/// The model an item display shows: a trident, a spear and a spyglass are flat only in a slot, on
/// the ground, in a frame and on a shelf (`items/trident.json` of the game).
fn displayed_model(name: &str, context: u8) -> &str {
    if (6..=9).contains(&context) {
        name
    } else {
        hand_model(name)
    }
}

/// Where an item display shows its item, from the number of its context.
fn display_place(context: u8) -> Place {
    match context {
        1 => Place::ThirdPersonLeft,
        2 => Place::ThirdPersonRight,
        3 => Place::FirstPersonLeft,
        4 => Place::FirstPersonRight,
        5 => Place::Head,
        6 => Place::Gui,
        7 => Place::Ground,
        8 => Place::Fixed,
        9 => Place::Shelf,
        _ => Place::None,
    }
}

/// A creeper struck by lightning. Its charge is two pixels off its body and moves by a hundredth of
/// its texture a tick (`1.21.11-shots-charge/06_charge`, oracle run 52144153204).
const META_CHARGED: u8 = 17;
const CHARGE_GROWS: f32 = 2.0;
const CHARGE_RATE: f32 = 0.01;

/// The charge of a wither with half of its health or less is half a pixel off its body.
const WITHER_CHARGE_GROWS: f32 = 0.5;

/// It moves down by a hundredth of its texture a tick, and to and fro by three textures. Read off 25
/// pictures over 332 ticks and fitted with every number free: 192.007 texels times the cosine of 0.02 of
/// the age, 0.4 texels off (`1.21.11-model-wither`, oracle run 52178923316).
fn wither_charge_shift(age: f32) -> [f32; 2] {
    [(age * 0.02).cos() * 3.0, age * CHARGE_RATE].map(|shift| shift.rem_euclid(1.0))
}
const META_HEALTH: u8 = 9;
/// For how many ticks after its death the own body is there (`1.21.11-shots-dying/30_own_behind`, oracle run
/// 52849102119). The body of anybody else stays until the server takes it away.
const OWN_BODY_LIES: f32 = 20.0;
/// How many arrows and stings stick in a living entity.
const META_ARROWS: u8 = 12;
const META_STINGS: u8 = 13;
/// The block an enderman carries.
const META_CARRIED_BLOCK: u8 = 16;

fn carried_block(name: &str, entity: &mako_world_v774::Entity) -> Option<i32> {
    match entity.metadata.get(&META_CARRIED_BLOCK) {
        Some(EntityDataValue::OptionalBlockState(state)) if name == "minecraft:enderman" => *state,
        _ => None,
    }
}

/// Whether a vex charges: red, with its sword up.
fn charging(name: &str, entity: &mako_world_v774::Entity) -> bool {
    name == "minecraft:vex"
        && matches!(entity.metadata.get(&16), Some(EntityDataValue::Byte(flags)) if flags & 1 != 0)
}
/// Bit 1: an item is in use; bit 2: in the off hand.
const LIVING_FLAGS: u8 = 8;
const LIVING_FLAG_SPIN: u8 = 4;
/// The block light a glow item frame has at least: the wood of one in a room at light 3 and in a
/// moonlit night is lit like that (`1.21.11-shots-light-colour`, run 52157111351).
const GLOW_FRAME_LIGHT: u8 = 5;
/// How far an eye is from the middle of the head: two of its pixels.
const EYE_ASIDE: f32 = 2.0 / 16.0;
const BREEZE: &str = "minecraft:breeze";
const CREAKING: &str = "minecraft:creaking";

/// The part matrices of the last model drawn, to hang held items on its arms.
struct PartMats([Mat4; MAX_PARTS]);

impl Default for PartMats {
    fn default() -> Self {
        Self([Mat4::IDENTITY; MAX_PARTS])
    }
}

/// What the own player has in the head slot of the inventory.
fn own_head(world: &World) -> Option<&Slot> {
    let stack = world.inventory.player_slots.get(5)?;
    Some(stack).filter(|stack| !stack.is_empty())
}

/// The model of an item on a head, `None` for armour and skulls.
fn head_look<'a>(world: &'a World, stack: &Slot) -> Option<std::borrow::Cow<'a, str>> {
    let item = world.item_name(stack.item_id)?;
    worn_head::is_item_head(item, stack).then(|| item_look(world, stack, Place::Head))?
}

/// The name an item's model is kept under: the item's, with the colour of this stack.
fn item_look<'a>(
    world: &'a World,
    stack: &Slot,
    place: Place,
) -> Option<std::borrow::Cow<'a, str>> {
    let at_rest = InUse::default();
    if let Some(look) = crate::v774_item_looks::look(stack, &world.registries, place, at_rest) {
        return Some(look.into());
    }
    let name = world.item_name(stack.item_id)?;
    Some(coloured(name, stack, &world.registries))
}

/// The look the server or a resource pack chose for what `entity` holds, as it is used.
fn chosen_look(
    world: &World,
    entity: &mako_world_v774::Entity,
    hand: u8,
    in_use: InUse,
) -> Option<String> {
    let stack = entity.equipment.get(&hand);
    let stack = stack.filter(|stack| !stack.is_empty())?;
    let place = arm_place(world, entity, hand);
    crate::v774_item_looks::look(stack, &world.registries, place, in_use)
}

/// Bakes the models the hands of `entity` show while they use their items.
fn ensure_used(
    dropped: &mut DroppedItems,
    world: &World,
    entity: &mako_world_v774::Entity,
    using: Option<f32>,
    cast: [bool; 2],
    bake: &mut dyn FnMut(&str) -> Bake,
) {
    let in_use = using::in_use(world, entity, using, cast);
    for (hand, in_use) in [MAIN_HAND, OFF_HAND].into_iter().zip(in_use) {
        if let Some((_, Some(model))) = using::hand_use(world, entity, hand, using) {
            dropped.ensure(model, bake);
        }
        if in_use != InUse::default()
            && let Some(look) = chosen_look(world, entity, hand, in_use)
        {
            dropped.ensure(hand_model(&look), bake);
        }
    }
}

pub struct EntityScene<'a> {
    pub world: &'a World,
    pub camera: &'a Camera,
    pub aspect: f32,
    pub dt: f32,
    pub local_id: i32,
    pub viewer: Viewer<'a>,
    pub render_distance: u32,
    /// Where the blocks are: for the water at a swimming player and the ground under a shadow.
    pub water: Option<mako_physics_v774::WorldCollider<'a>>,
}

impl EntityScene<'_> {
    /// How far entities are drawn.
    fn reach(&self) -> f32 {
        self.render_distance as f32 * 16.0 + DISTANCE_MARGIN
    }

    /// What the camera sees, and how far entities are drawn.
    fn view(&self) -> (Frustum, f32) {
        let max_distance = self.reach();
        (self.frustum_reaching(max_distance), max_distance)
    }

    fn frustum_reaching(&self, far: f32) -> Frustum {
        let view_proj = self
            .camera
            .relative_view_proj_reaching(self.aspect, Mat4::IDENTITY, far);
        Frustum::from_view_proj(&view_proj)
    }
}

/// Where a guardian's pupil sits, in pixels to its side and down: it follows the viewer `to`.
/// Fitted to 863 recorded guardians that look ahead, within 0.01 (`1.21.11-model-mobs`, oracle run
/// 52117287179; `1.21.11-model-moves/c_guardians`, 52124889723).
fn guardian_pupil(to: Vec3, yaw: f32) -> [f32; 2] {
    let side = ((-to.x).atan2(to.z) - yaw.to_radians()).sin();
    let down = if to.y > 0.0 { 0.0 } else { 1.0 };
    [-side.signum() * 2.0 * side.abs().sqrt(), down]
}

/// The box around the feet of a mob that must be out of view before it is not drawn. The model of a
/// big mob reaches past its hitbox by up to a quarter (a giant's arms, a happy ghast's tentacles).
fn cull_box(name: &str) -> (Vec3, Vec3) {
    let (width, height) = entity_size(name).map_or((0.0, 0.0), |size| (size.width, size.height));
    let half = CULL_HALF.max(1.25 * width);
    (
        Vec3::new(-half, -CULL_BELOW.max(0.3 * height), -half),
        Vec3::new(half, CULL_ABOVE.max(1.25 * height), half),
    )
}

/// The mean edge of the hitbox of a grown one of a type.
fn mean_edge(name: &str) -> f64 {
    f64::from(entity_size(name).map_or(0.0, |size| size.width * 2.0 + size.height)) / 3.0
}

/// From how far away and in which box an entity type shows, worked out from its name once.
#[derive(Debug, Clone, Copy)]
struct Extent {
    /// [`EntitiesV774Client::draw_reach`] of a grown one of the usual scale; `None` for a type
    /// whose entity data say more about its size.
    reach: Option<f64>,
    /// See [`cull_box`].
    low: Vec3,
    high: Vec3,
}

impl Extent {
    fn of(name: &str, range: DrawRange) -> Self {
        let varies = mako_physics_v774::pose::is_posed_player(name)
            || matches!(
                name,
                hanging::PAINTING
                    | "minecraft:slime"
                    | "minecraft:magma_cube"
                    | "minecraft:pufferfish"
                    | "minecraft:salmon"
                    | "minecraft:armor_stand"
            );
        let (low, high) = cull_box(name);
        Self {
            reach: (!varies).then(|| range.of(name, mean_edge(name))),
            low,
            high,
        }
    }

    /// Whether one that is `grown` times the usual size, with its feet at `at`, can be seen.
    fn in_view(&self, at: Vec3, grown: f32, frustum: &Frustum) -> bool {
        frustum.intersects_aabb(at + self.low * grown, at + self.high * grown)
    }
}

/// Whether a primed TNT or a falling block with its feet at `at` can be seen.
fn falling_in_view(at: [f64; 3], camera: &Camera, frustum: &Frustum, max_distance: f32) -> bool {
    let position = (DVec3::from_array(at) - camera.render_origin().as_dvec3()).as_vec3();
    position.distance_squared(camera.eye_offset()) <= max_distance * max_distance
        && frustum.intersects_aabb(position - Vec3::ONE, position + Vec3::splat(2.0))
}

/// Whether water reaches the entity's feet: the block its feet are in holds water up to that
/// height (a swimming player in the sea leans along the look direction, one crawling on land
/// leans flat).
fn entity_in_water(blocks: &mako_physics_v774::WorldCollider<'_>, feet: [f64; 3]) -> bool {
    let (x, y, z) = (
        feet[0].floor() as i32,
        feet[1].floor() as i32,
        feet[2].floor() as i32,
    );
    blocks.fluid_state(x, y, z).amount > 0
}

/// Whether an entity kicks up pieces of the ground: everything with the sprint flag, standing or
/// moving, that is not in water or lava. An invisible player and a spectator do too
/// (`1.21.11-particles-others`, run 52197928228, `05_sprint_players`: 221 pieces in 221 ticks under
/// each; `04_sprint_still` and, for the liquids, `07_wet`, run 52199058448).
pub fn kicks_up_dust(
    entity: &mako_world_v774::Entity,
    feet: [f64; 3],
    blocks: &mako_physics_v774::WorldCollider<'_>,
) -> bool {
    let [x, y, z] = feet.map(|v| v.floor() as i32);
    entity.is_sprinting()
        && mako_physics_v774::pose::remote_pose(entity) != mako_physics_v774::Pose::Crouching
        && blocks.fluid_state(x, y, z).is_empty()
        && blocks.lava_state(x, y, z).is_empty()
}

impl EntitiesV774Client {
    fn draw_crystal(
        &mut self,
        scene: &EntityScene<'_>,
        entity: &mako_world_v774::entities::Entity,
        frustum: &Frustum,
        max_distance: f32,
        mesh: &mut EntityMeshV774,
    ) {
        let Some(pose) = self.motions.sample(entity.id) else {
            return;
        };
        if entity.is_invisible() {
            return;
        }
        let camera = scene.camera;
        let origin = camera.render_origin().as_dvec3();
        let absolute = DVec3::from_array(pose.position);
        let position = (absolute - origin).as_vec3();
        // The beam reaches far past the crystal: what is culled is the box around both.
        let far =
            end_crystal::beam_target(entity).map_or(position, |block| (block - origin).as_vec3());
        let reach = Vec3::splat(CRYSTAL_CULL);
        if position.distance_squared(camera.eye_offset()) > max_distance * max_distance
            || !frustum.intersects_aabb(position.min(far) - reach, position.max(far) + reach)
        {
            return;
        }
        let brightness = self.lit_by(scene.world, absolute.as_vec3(), 1.0, mesh);
        let age = mako_render::v774::crystal_age(pose.age + end_crystal::start(entity.uuid));
        self.crystals.draw(
            entity,
            position,
            origin,
            camera.eye_offset(),
            age,
            brightness,
            mesh,
        );
        mesh.set_light_tint(None);
        // A crystal with a beam casts no ground shadow (`1.21.11-shots-crystal-shadow`, near
        // and far; `-shots-crystal` 13 and 14 show the same with the plate).
        if end_crystal::beam_target(entity).is_none() {
            let shadow = Shadow {
                feet: absolute,
                radius: shadow_radius(END_CRYSTAL, false, 0),
                strength: 1.0,
                covered: false,
                moved: DVec3::ZERO,
            };
            push_shadow(
                shadow,
                camera,
                &Ground {
                    blocks: scene.water.as_ref(),
                    lost: self.sky_lost,
                },
                &mut self.shadow_boxes,
                mesh,
            );
        }
    }

    /// Whether the fire frames are in the sheet, so burning entities can show flames.
    pub fn set_flames(&mut self, available: bool) {
        self.flames = available;
    }

    /// The resource packs changed.
    pub fn forget_hanging_pictures(&mut self) {
        self.hanging.clear();
    }

    pub fn clear(&mut self) {
        Arc::make_mut(&mut self.motions).clear();
        self.projectiles.clear();
        self.shot_objects.clear();
        self.bobbers.clear();
        self.falling.clear();
        self.cages.clear();
        self.loose.clear();
        self.pickups.clear();
        self.own_place = None;
        self.hanging.clear();
        self.display_motion.clear();
    }

    /// The pictures of the maps outlive a change of the dimension: the server sends each only once
    /// (`map_portal` in `1.21.11-carried-dimension`).
    pub fn forget_maps(&mut self) {
        self.known_maps.clear();
    }

    /// The server sent data of an entity.
    pub fn data_changed(&mut self, data: &SetEntityData) {
        self.display_motion.data_changed(data.entity_id);
        let age = || self.motions.sample(data.entity_id).map_or(0.0, |m| m.age);
        self.passive.data_changed(data, age);
    }

    /// Whether the world stands still this frame (`/tick freeze`).
    pub fn set_frozen(&mut self, frozen: bool) {
        self.frozen = frozen;
    }

    /// Flies the projectiles on the client between server updates, `dt`
    /// seconds on. `local` is the local player's entity id and eye.
    pub fn advance_projectiles(
        &mut self,
        dt: f32,
        world: &World,
        blocks: &impl CollisionWorld,
        local: (i32, [f64; 3]),
    ) {
        let dt = if SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed) {
            // `fill` takes them out later in the frame.
            f32::from_bits(SHOT_TICK_SECONDS.load(std::sync::atomic::Ordering::Relaxed))
        } else {
            dt
        };
        self.projectiles.advance(dt, world, blocks, local);
        self.shot_objects.advance(dt, world, blocks);
        self.bobbers.advance(dt, world, blocks);
    }

    /// Lets primed TNT and falling blocks fall, `dt` seconds on.
    pub fn advance_falling(
        &mut self,
        dt: f32,
        world: &World,
        blocks: &impl CollisionWorld,
        looks: falling::BlockLooks<'_>,
    ) {
        self.falling.advance(dt, world, blocks, looks);
    }

    /// Finds where the blocks pistons have under way are, `partial` ticks after the last tick.
    /// Call it before [`Self::prepare_items`].
    pub fn place_moving_blocks(
        &mut self,
        world: &World,
        looks: falling::BlockLooks<'_>,
        partial: f32,
    ) {
        self.moving_blocks.place(world, looks, partial);
    }

    /// Finds the light on the falling and the moving blocks this scene shows. Call it before
    /// [`Self::fill`].
    pub fn light_falling(&mut self, scene: &EntityScene<'_>, looks: falling::BlockLooks<'_>) {
        if self.falling.is_empty() && self.moving_blocks.pieces().is_empty() {
            return;
        }
        let (frustum, max_distance) = scene.view();
        self.moving_blocks.light_in_view(scene.world, looks, |at| {
            falling_in_view(at, scene.camera, &frustum, max_distance)
        });
        self.falling.light_in_view(scene.world, looks, |at| {
            falling_in_view(at, scene.camera, &frustum, max_distance)
        });
    }

    /// An entity event packet, for what it changes in the way the entity is drawn.
    pub fn status(&mut self, world: &World, id: i32, status: i8) {
        self.falling.event(world, id, status);
        self.shot_objects.event(world, id, status);
        Arc::make_mut(&mut self.motions).status(id, status);
    }

    /// The places loyalty tridents started back since the last call, to play
    /// the return sound.
    /// The particles arrows left since the last call.
    pub fn drain_arrow_trails(&mut self) -> std::vec::Drain<'_, projectiles::Trail> {
        self.projectiles.drain_trails()
    }

    /// What shot objects left since the last call.
    pub fn drain_shot_trails(&mut self) -> std::vec::Drain<'_, crate::v774_shot_trails::Trail> {
        self.shot_objects.drain_trails()
    }

    pub fn drain_return_sounds(&mut self) -> std::vec::Drain<'_, [f64; 3]> {
        self.projectiles.drain_return_sounds()
    }

    pub fn event(&mut self, id: i32, event: MotionEvent) {
        Arc::make_mut(&mut self.motions).event(id, event);
    }

    /// A swing or a hit of the local player, for its model in third person.
    pub fn own_event(&mut self, event: MotionEvent) {
        let id = self.own.id;
        self.own.motions.event(id, event);
    }

    /// The boat yaw the own model's body follows while it rows (`None` otherwise).
    pub fn set_own_ride_yaw(&mut self, yaw: Option<f32>) {
        self.own.ride_yaw = yaw;
    }

    pub fn set_doll(&mut self, on: bool) {
        self.own.doll = on;
    }

    /// The local player this frame. Its model moves on while it is not drawn, so a camera that
    /// leaves the head finds a swimmer level and a walker in the middle of a step.
    pub fn set_own(&mut self, view: OwnView<'_>) {
        self.own.shown = view.shown;
        self.own.height = view.height;
        self.own.riders.clear();
        self.own.riders.extend_from_slice(view.riders);
        self.cosmetics.hats.from_within = view.from_within;
        self.own_cape_step = view.cape_step;
        if view.shown {
            self.own_profile.set(view.uuid, fetch_own_profile);
        }
        let revived = !view.dead && self.own.motions.dying(view.id).is_some();
        if !self.own.active || self.own.id != view.id || revived {
            self.own.store.clear();
            self.own.motions.clear();
            self.own.store.spawn(&SpawnEntity {
                entity_id: view.id,
                uuid: view.uuid,
                kind: 0,
                position: view.feet,
                velocity: LpVec3([0.0; 3]),
                pitch: 0,
                yaw: 0,
                head_yaw: 0,
                data: 0,
            });
            self.own.id = view.id;
            self.own.active = true;
        }
        let Some(entity) = self.own.store.get_mut(view.id) else {
            return;
        };
        entity.uuid = view.uuid;
        entity.position = view.feet;
        entity.yaw = view.yaw;
        entity.pitch = view.pitch;
        entity.head_yaw = view.yaw;
        let flags = u8::from(view.burning)
            | (u8::from(view.invisible) << 5)
            | (u8::from(view.glowing) << 6)
            | (u8::from(view.pose == mako_physics_v774::Pose::FallFlying) << 7);
        entity
            .metadata
            .insert(0, EntityDataValue::Byte(flags as i8));
        entity
            .metadata
            .insert(6, EntityDataValue::Pose(view.pose.id()));
        entity
            .metadata
            .insert(META_HEALTH, EntityDataValue::Float(f32::from(!view.dead)));
        entity.metadata.insert(
            skin_parts::META_SKIN_PARTS,
            EntityDataValue::Byte(view.skin_parts as i8),
        );
        let using = view.using.map_or(0, |offhand| 1 | (u8::from(offhand) << 1))
            | (u8::from(view.spinning) * LIVING_FLAG_SPIN);
        entity
            .metadata
            .insert(LIVING_FLAGS, EntityDataValue::Byte(using as i8));
        for (index, count) in [META_ARROWS, META_STINGS].into_iter().zip(view.stuck) {
            entity.metadata.insert(index, EntityDataValue::Int(count));
        }
        entity.metadata.insert(
            AVATAR_MAIN_HAND,
            EntityDataValue::HumanoidArm(i32::from(!view.left_handed)),
        );
        for (index, stack) in view.equipment.iter().enumerate() {
            let slot = index as u8;
            if entity.equipment.get(&slot) != Some(*stack) {
                entity.equipment.insert(slot, (*stack).clone());
            }
        }
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.textures.drain_uploads()
    }

    /// The face and hat of every skin that finished loading since the last
    /// call, keyed by texture hash, for the tab list heads.
    pub fn drain_faces(&mut self) -> std::vec::Drain<'_, (String, Image, Image)> {
        self.textures.faces.drain(..)
    }

    /// The texture cell of a skin that a player head block wears, once it has loaded; it is
    /// requested the first time. `url` must be a `textures.minecraft.net` skin URL.
    pub fn head_skin_slot(&mut self, url: &str) -> Option<u16> {
        self.textures.skin_slot(url)
    }

    /// Starts loading a skin that is only shown as a face (the tab list).
    pub fn set_item_style(&mut self, style: dropped::ItemStyle) {
        self.dropped.style = style;
    }

    pub fn hide_own_skin(&mut self, uuid: Option<u128>) {
        self.skins.hidden = uuid;
        self.cosmetics.own_hidden = uuid.is_some();
    }

    pub fn request_skin(&mut self, uuid: u128, properties: &[ProfileProperty]) {
        if let Some(url) = self
            .skins
            .get(uuid, properties)
            .and_then(|parsed| parsed.url.as_deref())
        {
            self.textures.request_face(url);
        }
    }

    /// The feet of the entity as it is drawn now, on its way to where the server put it.
    pub fn shown_at(&self, entity: &mako_world_v774::Entity) -> [f64; 3] {
        self.motions
            .sample(entity.id)
            .map_or(entity.position, |pose| pose.position)
    }

    /// See [`mako_world_v774::Motions::dust_edge`].
    pub fn dust_edge(&self, id: i32) -> [Option<f64>; 2] {
        self.motions.dust_edge(id)
    }

    /// The model of an item that `bake` had ordered.
    pub fn item_arrived(&mut self, name: String, sprite: Option<HeldSprite>) {
        self.dropped.arrived(&name, sprite);
    }

    /// Gets the items near `center` ready to be drawn; `bake` loads or orders one the first time
    /// it is seen.
    pub fn prepare_items(
        &mut self,
        world: &World,
        center: [f64; 3],
        range: f64,
        bake: &mut dyn FnMut(&str) -> Bake,
    ) {
        let shield = world.registries.id("minecraft:item", "minecraft:shield");
        let shield = shield.map(|id| id as i32);
        Arc::make_mut(&mut self.motions).set_shield(shield);
        self.own.motions.set_shield(shield);
        for motions in [Arc::make_mut(&mut self.motions), &mut self.own.motions] {
            motions.set_stabs(STABS.iter().filter_map(|&(name, ticks)| {
                Some((world.registries.id("minecraft:item", name)? as i32, ticks))
            }));
        }
        let falling = &self.falling;
        self.dropped.prepare(
            world,
            &self.cages.mobs,
            center,
            range,
            &|id| falling.variant(id),
            self.moving_blocks.pieces(),
            bake,
        );
        // The model an item shows while it is used has a texture of its own.
        for entity in world.entities.iter() {
            let near = |axis: usize| (entity.position[axis] - center[axis]).abs() <= range;
            let cast = self.cast_rods(entity.id, using::held_items(world, entity));
            let ready = active_hand(entity).is_some()
                || cast != [false; 2]
                || using::holds_crossbow(world, entity);
            if ready && near(0) && near(1) && near(2) {
                let using = self.motions.sample(entity.id).and_then(|pose| pose.using);
                ensure_used(&mut self.dropped, world, entity, using, cast, bake);
            }
        }
        // So may the inventory picture's: the hotbar (menu slots 36 to 44) and the off hand (45).
        for stack in world.inventory.player_slots.iter().skip(36).take(10) {
            for place in [Place::ThirdPersonRight, Place::ThirdPersonLeft] {
                if !stack.is_empty()
                    && let Some(name) = item_look(world, stack, place)
                {
                    self.dropped.ensure(hand_model(&name), bake);
                }
            }
        }
        // What is on the own head is seen in third person and in the inventory.
        if let Some(name) = own_head(world).and_then(|stack| head_look(world, stack)) {
            self.dropped.ensure(hand_model(&name), bake);
        }
        // The own model's held items (third person) need cells too.
        if (self.own.shown || self.own.doll)
            && let Some(entity) = self.own.store.iter().next()
        {
            let using = self
                .own
                .motions
                .sample(self.own.id)
                .and_then(|pose| pose.using);
            let cast = self.cast_rods(self.own.id, using::held_items(world, entity));
            ensure_used(&mut self.dropped, world, entity, using, cast, bake);
            for hand in [dropped::MAIN_HAND, dropped::OFF_HAND] {
                if let Some(name) = entity
                    .equipment
                    .get(&hand)
                    .filter(|stack| !stack.is_empty())
                    .and_then(|stack| item_look(world, stack, arm_place(world, entity, hand)))
                {
                    self.dropped.ensure(hand_model(&name), bake);
                }
            }
        }
    }

    /// Puts `name` on the sheet now and returns where its icon starts there and how wide it is.
    pub fn item_icon_place(
        &mut self,
        name: &str,
        bake: &mut dyn FnMut(&str) -> Option<HeldSprite>,
    ) -> Option<([u32; 2], f32)> {
        self.dropped
            .ensure(name, &mut |name| Bake::done(bake(name)));
        let (x, y) = self.dropped.icon_origin(name)?;
        Some(([x, y], self.dropped.icon_span(name)?))
    }

    /// Forgets the models of items: the resource packs changed.
    pub fn forget_items(&mut self) {
        self.dropped.forget();
    }

    /// Bakes the trims of the armour worn near `center`, by the player and in the own
    /// inventory; `read` returns a file of the player's jar.
    pub fn prepare_trims(
        &mut self,
        world: &World,
        center: [f64; 3],
        range: f64,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        self.trims.next_frame();
        let within = |position: [f64; 3]| {
            let square = |axis: usize| (position[axis] - center[axis]).powi(2);
            square(0) + square(1) + square(2) <= range * range
        };
        let all = || world.entities.iter().chain(self.cages.mobs.iter());
        // The textures a mannequin's profile names outside the game's own.
        for entity in all().filter(|e| within(e.position)) {
            let Some(EntityDataValue::ResolvableProfile(profile)) = entity.metadata.get(&17) else {
                continue;
            };
            let patch = &profile.skin_patch;
            let skin = patch
                .body
                .as_deref()
                .filter(|l| default_skin_index_of(l).is_none());
            let others = [patch.cape.as_deref(), patch.elytra.as_deref()]
                .map(|named| named.filter(|l| sheet_texture(l).is_none()));
            let skin = skin.and_then(|l| pack_texture(l, trims::SKIN));
            let others = others.map(|l| pack_texture(l?, trims::TEXTURE));
            for key in skin.into_iter().chain(others.into_iter().flatten()) {
                self.trims.ensure(pack_look(&key), read);
            }
        }
        let near = all().filter(|entity| !entity.equipment.is_empty() && within(entity.position));
        let worn = near.flat_map(|entity| {
            ArmourPiece::ALL.into_iter().filter_map(move |piece| {
                let stack = entity.equipment.get(&armour::equipment_slot(piece))?;
                Some((piece, stack))
            })
        });
        // Menu slots 5 to 8 are the player's helmet down to the boots.
        let own = ArmourPiece::ALL
            .into_iter()
            .rev()
            .zip(world.inventory.player_slots.iter().skip(5));
        let special = |stack: &Slot| {
            stack.added.iter().any(|component| {
                matches!(
                    component,
                    DataComponent::Trim(_) | DataComponent::Equippable(_)
                )
            })
        };
        for (piece, stack) in worn.chain(own).filter(|(_, stack)| special(stack)) {
            let Some(item) = world.item_name(stack.item_id).filter(|_| !stack.is_empty()) else {
                continue;
            };
            let asset = match armour::asset_of(item, stack, piece) {
                Some(armour::Asset::Custom(id)) => {
                    self.custom_armour.ensure(id, read);
                    for layer in self.custom_armour.layers(id, piece) {
                        self.trims.ensure(layer.look(), read);
                    }
                    id
                }
                Some(armour::Asset::Material(_)) => match armour::worn(item, stack, piece) {
                    Some(worn) => worn.asset,
                    None => continue,
                },
                None => continue,
            };
            let leggings = piece.leggings_layer();
            if let Some(look) = trims::trim_of(stack, &world.registries, asset, leggings) {
                self.trims.ensure(look, read);
            }
        }
    }

    /// The packs have changed: trims and the armour of packs are read again.
    pub fn forget_worn_textures(&mut self) {
        self.trims = trims::Trims::default();
        self.custom_armour = custom_armour::CustomArmour::default();
    }

    /// Where an entity's body is shown after the last tick, and where it looks (yaw, pitch). For
    /// somebody who moves that is a few ticks behind the server's last word.
    pub fn place_shown(&self, entity: &mako_world_v774::Entity) -> ([f64; 3], f32, f32) {
        self.motions
            .get(entity.id)
            .map_or((entity.position, entity.yaw, entity.pitch), |motion| {
                let turn = motion.raw();
                (motion.position(), turn.yaw, turn.pitch)
            })
    }

    /// The eyes of a player at [`Self::place_shown`]. The crumbs of a player who walks and turns while
    /// it eats are born there, within 0.001 blocks and 0.02 degrees in six bites
    /// (`1.21.11-other-players/bot_moves_eats`, oracle run 52301040892).
    pub fn eyes_shown(&self, entity: &mako_world_v774::Entity) -> ([f64; 3], f32, f32) {
        let ([x, y, z], yaw, pitch) = self.place_shown(entity);
        let height = crate::v774_spectator_view::eye_height("minecraft:player", entity)
            * f64::from(self.attribute_scale(entity));
        ([x, y + height, z], yaw, pitch)
    }

    /// Who used an item since the last call ([`Motions::drain_used`]).
    pub fn drain_used(&mut self) -> std::vec::Drain<'_, (i32, u32)> {
        Arc::make_mut(&mut self.motions).drain_used()
    }

    pub fn drain_trim_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.trims.drain_uploads()
    }

    pub fn drain_item_uploads(&mut self) -> std::vec::Drain<'_, ([u32; 2], Image)> {
        self.dropped.drain_uploads()
    }

    /// Loads what the paintings, item frames and orbs near `center` need; `read` returns a file of
    /// the player's jar. [`Self::prepare_passive`] comes after it and loads the pictures of the
    /// paintings: all that a frame shows holds its place on the sheet before anything new is put
    /// there.
    pub fn prepare_hanging(
        &mut self,
        world: &World,
        center: [f64; 3],
        range: f64,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        let textures = self.passive.textures();
        textures.begin();
        self.hanging.prepare(world, center, range, textures, read);
    }

    pub fn drain_hanging_uploads(&mut self) -> std::vec::Drain<'_, ([u32; 2], Image)> {
        self.hanging.drain_uploads()
    }

    /// Rebuilds `mesh` as the player the inventory shows: the own skin and the armour in menu
    /// slots 5 to 8, posed by `look` and placed by `matrix` (the GUI transform without its
    /// translation). The mesh is kept between frames, so call this only when something changed.
    pub fn fill_inventory_player(
        &mut self,
        world: &World,
        uuid: u128,
        hands: PreviewHands,
        look: mako_render::player_model::InventoryLook,
        matrix: Mat4,
        mesh: &mut EntityMeshV774,
    ) {
        mesh.clear();
        mesh.set_gui_lamps(true);
        self.dropped.look_from(None);
        let (slot, skin_model) = self.own_skin(world, uuid);
        let name = if skin_model == SkinModel::Slim {
            "minecraft:player_slim"
        } else {
            "minecraft:player"
        };
        let Some(model) = mob_model(name) else {
            return;
        };
        let slots: &[Slot] = if hands.bare {
            &[]
        } else {
            &world.inventory.player_slots
        };
        let held = |menu: usize, main: bool| {
            let place = if main == hands.left_handed {
                Place::ThirdPersonLeft
            } else {
                Place::ThirdPersonRight
            };
            slots
                .get(menu)
                .filter(|stack| !stack.is_empty())
                .and_then(|stack| {
                    let glints = crate::v774_hud::glints(stack, &world.registries);
                    Some((item_look(world, stack, place)?, glints))
                })
        };
        // The right arm's item, then the left's.
        let selected = 36 + hands.selected.clamp(0, 8) as usize;
        let mut items = [held(selected, true), held(45, false)];
        if hands.left_handed {
            items.swap(0, 1);
        }
        let worn_item = |menu: usize| {
            let stack = slots.get(menu)?;
            world.item_name(Some(stack).filter(|stack| !stack.is_empty())?.item_id)
        };
        let chest = slots.get(6);
        let wings =
            !hands.hidden && chest.is_some_and(|stack| armour::wears_wings(worn_item(6), stack));
        let cape = self
            .shown_cape(world, uuid, wings)
            .filter(|_| hands.layers & skin_layers::CAPE != 0 && !hands.hidden)
            .map(|cell| (cell, [64, 64]));
        let pose = MobPose {
            body_yaw: look.body_yaw,
            head_yaw: look.head_yaw,
            head_pitch: look.head_pitch,
            holding: items.each_ref().map(Option::is_some),
            uses: settled(
                items.each_ref().map(|item| match item {
                    Some((name, _)) if crate::v774_hand::is_loaded(name) => ArmUse::Loaded,
                    Some((name, _)) if is_spear(hand_model(name)) => ArmUse::Spear(None),
                    _ => ArmUse::None,
                }),
                usize::from(hands.left_handed),
            ),
            accessories: match (wings, cape) {
                (true, _) => 2,
                (false, Some(_)) => 1,
                (false, None) => 0,
            },
            layers: hands.layers,
            ..MobPose::default()
        };
        model.quads_and_parts(&pose, &mut self.quads, &mut self.part_mats.0);
        self.accessory_quads.clear();
        let accessory = &mut self.accessory_quads;
        self.quads.retain(|quad| {
            let worn = matches!(quad.part, "cloak" | "left_wing" | "right_wing");
            if worn {
                accessory.push(*quad);
            }
            !worn
        });
        let place = |quads: &mut Vec<mako_render::v774::MobQuad>| {
            for quad in quads {
                for corner in &mut quad.corners {
                    *corner = matrix.transform_point3(*corner);
                }
                quad.normal = matrix.transform_vector3(quad.normal);
            }
        };
        if !hands.hidden {
            place(&mut self.quads);
            mesh.push(&self.quads, false, slot, [64, 64], 1.0, false);
        }
        if let Some((cell, size)) = cape.or(wings.then_some(ELYTRA_CELL)) {
            for quad in &mut self.accessory_quads {
                // As in the world: the sheet is half as high, and a wing's one painted face is
                // shaded as if it looked at the player.
                if size[1] == 32 {
                    quad.uvs.iter_mut().for_each(|uv| uv[1] *= 2.0);
                }
                if wings && matrix.transform_vector3(quad.normal).z < 0.0 {
                    quad.normal = -quad.normal;
                }
            }
            place(&mut self.accessory_quads);
            let alpha = if wings { 1.0 } else { SOLID_ALPHA };
            if self.show_hd_cape(uuid, cell, 1.0, alpha, mesh) {
                let quads = &self.accessory_quads;
                mesh.push_alpha(quads, false, cell, size, 1.0, false, [1.0; 3], alpha);
            }
        }
        let hat = match (hands.hidden, hands.bare) {
            (true, _) => None,
            (false, true) => self.bare_hat(world, uuid),
            (false, false) => self.own_hat(world, uuid),
        };
        for piece in ArmourPiece::ALL {
            if hats::off(piece, &hat) {
                continue;
            }
            let menu = match piece {
                ArmourPiece::Head => 5,
                ArmourPiece::Chest => 6,
                ArmourPiece::Legs => 7,
                ArmourPiece::Feet => 8,
            };
            let Some(stack) = slots.get(menu).filter(|stack| !stack.is_empty()) else {
                continue;
            };
            let item = world.item_name(stack.item_id);
            let asset = item.and_then(|item| armour::asset_of(item, stack, piece));
            if let Some(armour::Asset::Custom(id)) = asset {
                let mats = &self.part_mats.0;
                let glint = crate::v774_hud::glints(stack, &world.registries);
                let layers = self.custom_armour.layers(id, piece);
                for (over, layer) in (0u8..=u8::MAX).zip(layers) {
                    let (Some(cell), Some(tint)) =
                        (self.trims.cell(layer.look()), layer.tint(stack))
                    else {
                        continue;
                    };
                    model.armour_quads(mats, piece, 0.0, &mut self.armour_quads);
                    place(&mut self.armour_quads);
                    armour::lay_over(&mut self.armour_quads, over, None);
                    let quads = &self.armour_quads;
                    mesh.push_tinted(quads, false, cell, ARMOUR_TEX_SIZE, 1.0, false, tint);
                    if glint {
                        mesh.push_armour_glint(quads, glint_slot());
                    }
                }
                // An asset that no pack has shows nothing, no trim either.
                let trim = trims::trim_of(stack, &world.registries, id, piece.leggings_layer())
                    .filter(|_| !layers.is_empty());
                if let Some(cell) = trim.and_then(|look| self.trims.cell(look)) {
                    let over = u8::try_from(layers.len()).unwrap_or(u8::MAX).max(2);
                    model.armour_quads(mats, piece, 0.0, &mut self.armour_quads);
                    place(&mut self.armour_quads);
                    armour::lay_over(&mut self.armour_quads, over, None);
                    let quads = &self.armour_quads;
                    mesh.push(quads, false, cell, ARMOUR_TEX_SIZE, 1.0, false);
                    if glint {
                        mesh.push_armour_glint(quads, glint_slot());
                    }
                }
                continue;
            }
            let Some(worn) = world
                .item_name(stack.item_id)
                .and_then(|item| armour::worn(item, stack, piece))
            else {
                continue;
            };
            let mats = &self.part_mats.0;
            if !model.armour_quads(mats, piece, 0.0, &mut self.armour_quads) {
                break;
            }
            place(&mut self.armour_quads);
            mesh.push_tinted(
                &self.armour_quads,
                false,
                worn.cell,
                ARMOUR_TEX_SIZE,
                1.0,
                false,
                worn.tint,
            );
            let glint = crate::v774_hud::glints(stack, &world.registries);
            if glint {
                mesh.push_armour_glint(&self.armour_quads, glint_slot());
            }
            let trim = trims::trim_of(stack, &world.registries, worn.asset, piece.leggings_layer());
            let layers = [worn.overlay, trim.and_then(|look| self.trims.cell(look))];
            for (layer, cell) in (1u8..).zip(layers) {
                let Some(cell) = cell else {
                    continue;
                };
                model.armour_quads(mats, piece, 0.0, &mut self.armour_quads);
                place(&mut self.armour_quads);
                armour::lay_over(&mut self.armour_quads, layer, None);
                mesh.push(&self.armour_quads, false, cell, ARMOUR_TEX_SIZE, 1.0, false);
                if glint {
                    mesh.push_armour_glint(&self.armour_quads, glint_slot());
                }
            }
        }
        for (item, (part, left)) in items
            .into_iter()
            .zip([("right_arm", false), ("left_arm", true)])
        {
            if let (Some((item, glint)), Some(part)) = (item, model.part_index(part)) {
                let arm = matrix * self.part_mats.0[part];
                self.dropped
                    .draw_held(hand_model(&item), arm, left, 1.0, glint, mesh);
            }
        }
        if let Some(hat) = &hat {
            self.draw_hat(hat, model, matrix, 1.0, Vec3::ZERO, mesh);
        }
        let crown = own_head(world).filter(|_| !hands.bare);
        if let (Some(stack), Some(part)) = (crown, model.part_index("head")) {
            let head = matrix * self.part_mats.0[part];
            self.draw_worn_head(world, uuid, stack, head, 1.0, mesh);
        }
    }

    /// Changes when the block or skull on the own head can be drawn or gets another skin.
    pub fn own_head_key(&mut self, world: &World, uuid: u128) -> Option<(u32, u32)> {
        let stack = own_head(world)?;
        let kind = world
            .item_name(stack.item_id)
            .and_then(worn_head::HeadKind::of_item);
        if let Some(kind) = kind {
            let (slot, _) = self.skull_cell(kind, uuid, Some(stack))?;
            return Some((slot.into(), 0));
        }
        self.dropped
            .icon_origin(hand_model(&head_look(world, stack)?))
    }

    /// The texture cell of the local player's cape once it is ready.
    pub fn own_cape(&mut self, world: &World, uuid: u128) -> Option<u16> {
        let skin = player_skin_of(&mut self.skins, &mut self.own_profile, world, uuid)?;
        self.textures.cape_slot(skin.cape_url.as_deref()?)
    }

    /// The cape the local player's model wears, or with `wings` the one its wings are painted with:
    /// Mako capes have no picture for wings.
    pub fn shown_cape(&mut self, world: &World, uuid: u128, wings: bool) -> Option<u16> {
        let mako = (!wings).then(|| self.mako_cape(uuid, true)).flatten();
        mako.or_else(|| self.own_cape(world, uuid))
    }

    /// The texture cell of a player's Mako cape once it is ready.
    fn mako_cape(&mut self, uuid: u128, own: bool) -> Option<u16> {
        let (name, png) = self.cosmetics.cape(uuid, own)?;
        self.textures.picture_slot(&name, &png)
    }

    /// The texture cell and arm model of the local player's skin: the
    /// downloaded skin once it is ready, the default Steve or Alex until then.
    pub fn own_skin(&mut self, world: &World, uuid: u128) -> (u16, SkinModel) {
        self.own_profile.set(uuid, fetch_own_profile);
        let parsed = player_skin_of(&mut self.skins, &mut self.own_profile, world, uuid);
        let model = parsed.map_or(SkinModel::Classic, |p| p.model);
        let url = parsed.and_then(|p| p.url.as_deref());
        match url.and_then(|url| self.textures.own_skin_slot(url)) {
            Some(slot) => (slot, model),
            None => (default_slot(uuid), default_skin_model(uuid)),
        }
    }

    /// Draws what is in the head slot and is not armour, on a head with the model matrix `matrix`: a
    /// skull (a player head with the skin of its profile) or an item with its `head` display.
    #[allow(clippy::too_many_arguments)]
    fn draw_worn_head(
        &mut self,
        world: &World,
        wearer: u128,
        stack: &Slot,
        matrix: Mat4,
        brightness: f32,
        mesh: &mut EntityMeshV774,
    ) {
        let Some(item) = world.item_name(stack.item_id) else {
            return;
        };
        let Some(kind) = worn_head::HeadKind::of_item(item) else {
            if let Some(look) = head_look(world, stack) {
                let look = hand_model(&look);
                if let Some(kind) = self.dropped.skull(look) {
                    if let Some(placed) = self.dropped.skull_worn(look, matrix) {
                        let stack = Some(stack);
                        self.draw_skull_item(kind, placed, wearer, stack, brightness, mesh);
                    }
                    return;
                }
                self.dropped.draw_worn(look, matrix, 0.0, brightness, mesh);
            }
            return;
        };
        let Some((slot, tex)) = self.skull_cell(kind, wearer, Some(stack)) else {
            return;
        };
        self.worn_heads
            .draw(kind, matrix, slot, tex, brightness, false, mesh);
    }

    /// The texture cell and its size for the skull `kind`; a player head takes the skin of the
    /// profile in `stack` (cached under `owner`).
    fn skull_cell(
        &mut self,
        kind: worn_head::HeadKind,
        owner: u128,
        stack: Option<&Slot>,
    ) -> Option<(u16, [u32; 2])> {
        Some(match kind {
            worn_head::HeadKind::Dragon => (dragon_slot(), [256, 256]),
            worn_head::HeadKind::Player => match stack {
                Some(stack) => (self.profile_skin_slot(owner, stack), [64, 64]),
                None => (steve_slot(), [64, 64]),
            },
            other => {
                let model = other.mob().and_then(mob_model)?;
                (mob_base_slot(Self::model_index(model)), model.tex_size)
            }
        })
    }

    /// The texture cell and its size of a head in the own first-person hand. `owner` keeps the
    /// skins of two heads apart.
    pub fn hand_skull(
        &mut self,
        kind: worn_head::HeadKind,
        owner: u128,
        stack: &Slot,
    ) -> Option<(u16, [u32; 2])> {
        self.skull_cell(kind, owner, Some(stack))
    }

    /// Draws a skull item (`kind`) placed by `matrix`, with the skin of `stack`'s profile.
    #[allow(clippy::too_many_arguments)]
    fn draw_skull_item(
        &mut self,
        kind: worn_head::HeadKind,
        matrix: Mat4,
        owner: u128,
        stack: Option<&Slot>,
        brightness: f32,
        mesh: &mut EntityMeshV774,
    ) {
        if let Some((slot, tex)) = self.skull_cell(kind, owner, stack) {
            self.worn_heads
                .draw_item(kind, matrix, slot, tex, brightness, mesh);
        }
    }

    /// Draws a head that an entity carries as a block, placed by `matrix`; false for any other block.
    fn draw_skull_state(
        &mut self,
        state: i32,
        matrix: Mat4,
        owner: u128,
        brightness: f32,
        mesh: &mut EntityMeshV774,
    ) -> bool {
        let Some(kind) = self.dropped.skull_of_state(state) else {
            return false;
        };
        self.draw_skull_item(kind, matrix, owner, None, brightness, mesh);
        true
    }

    /// The texture cell of a player head's profile: its skin once loaded, a default skin named
    /// by the profile's texture patch, else Steve.
    fn profile_skin_slot(&mut self, wearer: u128, stack: &Slot) -> u16 {
        let profile = stack.added.iter().find_map(|component| match component {
            DataComponent::Profile(profile) => Some(profile),
            _ => None,
        });
        let Some(profile) = profile else {
            return steve_slot();
        };
        // The texture a profile names comes before the skin it carries, and the default skin of its
        // id stands in for one (oracle run 52172422578, `heads_both`).
        let named = profile.skin_patch.body.as_deref();
        if let Some(index) = named.and_then(default_skin_index_of) {
            return default_skin_slot(index);
        }
        let (id, props) = match &profile.profile {
            ProfileKind::Partial {
                uuid, properties, ..
            } => (*uuid, properties.as_slice()),
            ProfileKind::Complete {
                uuid, properties, ..
            } => (Some(*uuid), properties.as_slice()),
        };
        // Cached under an id of its own: the wearer's own skin has the id `wearer`.
        let parsed = self.skins.get(wearer ^ HEAD_PROFILE_KEY, props);
        if let Some(slot) = parsed
            .and_then(|parsed| parsed.url.as_deref())
            .and_then(|url| self.textures.skin_slot(url))
        {
            return slot;
        }
        id.map_or_else(steve_slot, |id| default_skin_slot(default_skin_index(id)))
    }

    /// The light an entity is drawn with: the lightmap at the entity's cell (the same curve,
    /// gamma and sun factor as the terrain's), relative to full daylight (noon, no rain), so an
    /// entity in full sun keeps its texture colours and one at night is dim. The colour of the
    /// light (warm for block light) is returned too, as the tint over the brightness.
    pub(super) fn light_at(&self, world: &World, pos: Vec3, eye: f32) -> Light {
        let x = pos.x.floor() as i32;
        let y = (pos.y + eye).floor() as i32;
        let z = pos.z.floor() as i32;
        let sky = world.sky_light(x, y, z).unwrap_or(15);
        let block = world.block_light(x, y, z).unwrap_or(0);
        self.light_levels(sky, block)
    }

    /// Brightness and tint for the given sky and block light levels (see [`Self::light_at`]).
    pub(super) fn light_levels(&self, sky: u8, block: u8) -> Light {
        self.lighting.levels(sky, block)
    }

    /// A glow squid shines like a full lamp and goes dark after a hit: entity data 17 counts the
    /// dark ticks down, and the light returns over the last ten (`1.21.11-model-mobs/e2_fox_bee`,
    /// oracle run 52117287179).
    fn glow_squid_light(
        &self,
        world: &World,
        entity: &mako_world_v774::Entity,
        eye: Vec3,
    ) -> Light {
        let dark = match entity.metadata.get(&17) {
            Some(EntityDataValue::Int(ticks)) => (*ticks).clamp(0, 10) as f32,
            _ => 0.0,
        };
        let [x, y, z] = eye.to_array().map(|v| v.floor() as i32);
        let own = ((1.0 - dark / 10.0) * 15.0) as u8;
        self.light_levels(
            world.sky_light(x, y, z).unwrap_or(15),
            world.block_light(x, y, z).unwrap_or(0).max(own),
        )
    }

    #[cfg(test)]
    fn brightness(&self, world: &World, pos: Vec3) -> f32 {
        self.light_at(world, pos, 1.0).0
    }

    /// The sky and block light of the cell of `pos`.
    fn levels_at(world: &World, pos: Vec3) -> (u8, u8) {
        let [x, y, z] = pos.floor().to_array().map(|c| c as i32);
        (
            world.sky_light(x, y, z).unwrap_or(15),
            world.block_light(x, y, z).unwrap_or(0),
        )
    }

    /// The brightness of these light levels; what is pushed next takes their colour.
    fn lit_with(&self, sky: u8, block: u8, mesh: &mut EntityMeshV774) -> f32 {
        let (brightness, tint) = self.light_levels(sky, block);
        mesh.set_light_tint(Some(tint));
        brightness
    }

    /// The brightness at `pos`; what is pushed next takes the colour of the light there.
    fn lit_by(&self, world: &World, pos: Vec3, eye: f32, mesh: &mut EntityMeshV774) -> f32 {
        let (brightness, tint) = self.light_at(world, pos, eye);
        mesh.set_light_tint(Some(tint));
        brightness
    }

    /// Names the network id of the `minecraft:scale` attribute (see `LocalPlayer::scale_attribute_id`).
    pub fn set_scale_attribute(&mut self, id: Option<i32>) {
        self.scale_attribute = id;
        Arc::make_mut(&mut self.motions).set_scale_attribute(id);
    }

    /// The value of the entity's `minecraft:scale` attribute, 1 when it has none; kept inside
    /// the attribute's range of 0.0625 to 16.
    pub fn attribute_scale(&self, entity: &mako_world_v774::Entity) -> f32 {
        scale_of(self.scale_attribute, entity)
    }

    /// The Entity Shadows option and what the Entity Distance option gives.
    pub fn set_view_options(&mut self, shadows: bool, draw_range: DrawRange) {
        self.shadows_off = !shadows;
        if self.draw_range != draw_range {
            self.draw_range = draw_range;
            self.extents = ById::default();
        }
    }

    /// The chunks players show in, whatever the automatic quality mode lowers the rest to.
    pub fn set_chosen_distance(&mut self, chunks: u32) {
        self.chosen_distance = chunks;
    }

    /// Whether a player this far from the eye is in a chunk in view: a square, as in the real
    /// client, at any height.
    fn in_chosen_distance(&self, scene: &EntityScene<'_>, from_eye: Vec3) -> bool {
        let chunks = self.chosen_distance.max(scene.render_distance);
        let reach = chunks as f32 * 16.0 + DISTANCE_MARGIN;
        from_eye.x.abs() <= reach && from_eye.z.abs() <= reach
    }

    /// The own body while it is drawn (third person).
    pub fn own_shown(&self) -> Option<(&mako_world_v774::Entity, Stance)> {
        let shown = self.own.active && self.own.shown;
        let entity = shown.then(|| self.own.store.get(self.own.id)).flatten()?;
        let stance = Stance {
            feet: entity.position,
            yaw: entity.yaw,
            pitch: entity.pitch,
        };
        Some((entity, stance))
    }

    /// Where each primed TNT in sight of the client stands, with the ticks its fuse has left.
    pub(crate) fn fuses<'a>(
        &'a self,
        world: &'a World,
    ) -> impl Iterator<Item = ([f64; 3], f32)> + 'a {
        world
            .entities
            .iter()
            .filter_map(|entity| match self.falling.sample(entity)? {
                (at, falling::Look::Primed { left, .. }) if !entity.is_invisible() => {
                    Some((at, left))
                }
                _ => None,
            })
    }

    /// Where `entity` was drawn by the last [`Self::fill`] and where it looked. An interaction has no
    /// body and stands at once where the server puts it (`others`, oracle run 52182350751), unless
    /// something carries it.
    pub fn stance(&self, kind: &str, entity: &mako_world_v774::Entity) -> Stance {
        let id = entity.id;
        // Only what lives has a head; the server turns the others by their own yaw.
        let living = mako_world_v774::sizes::is_living(kind);
        let still = Stance {
            feet: entity.position,
            yaw: if living { entity.head_yaw } else { entity.yaw },
            pitch: entity.pitch,
        };
        let carried = |motion: &mako_world_v774::Motion| motion.is_seated(entity);
        if kind == "minecraft:interaction" && !self.motions.of(entity).is_some_and(carried) {
            return still;
        }
        if let Some((_, pose)) = self.projectiles.sample(id) {
            return Stance {
                feet: pose.position,
                yaw: pose.yaw,
                pitch: pose.pitch,
            };
        }
        if let Some(feet) = self.shot_objects.place(id) {
            return Stance { feet, ..still };
        }
        if let Some((feet, _)) = self.falling.sample(entity) {
            return Stance { feet, ..still };
        }
        let Some(pose) = self.motions.sample(id) else {
            return still;
        };
        let own = self.motions.sample_yaw(id).filter(|_| !living);
        Stance {
            yaw: own.unwrap_or(pose.body_yaw + pose.head_yaw),
            ..pose.into()
        }
    }

    /// Whether the body of `entity` with its feet at `feet` is near enough to be drawn.
    pub fn in_reach(
        &self,
        scene: &EntityScene<'_>,
        entity: &mako_world_v774::Entity,
        name: &str,
        feet: [f64; 3],
    ) -> bool {
        let eye = scene.camera.eye();
        let away = |at: [f64; 3]| DVec3::from_array(at).distance(eye);
        let told = match self.passive.mount_of(entity.id) {
            Some(_) => self.motions.server_place(entity),
            None => scene.world.place_of(entity),
        };
        let near = if mako_physics_v774::pose::is_posed_player(name) {
            self.in_chosen_distance(scene, (DVec3::from_array(feet) - eye).as_vec3())
        } else {
            away(feet) <= f64::from(scene.reach())
        };
        near && away(told) < self.draw_reach(scene.world, entity, name)
    }

    /// How far away the real client still draws this entity.
    pub fn draw_reach(&self, world: &World, entity: &mako_world_v774::Entity, name: &str) -> f64 {
        reach_of(self.draw_range, self.scale_attribute, world, entity, name)
    }

    /// The levels of light the sky has lost to the night and the weather.
    pub fn set_sky_lost(&mut self, levels: u8) {
        self.sky_lost = levels;
    }

    pub fn set_world_age(&mut self, ticks: i64) {
        self.world_age = ticks;
    }

    /// The renderer's lighting (sun, gamma, ambient light) for the next [`Self::fill`].
    pub fn set_lighting(&mut self, lighting: mako_render::Lighting) {
        self.lighting.set(lighting);
    }

    fn model_index(model: &MobModel) -> usize {
        MODELS
            .iter()
            .position(|m| m.name == model.name)
            .or_else(|| MODELS.iter().position(|m| m.texture == model.texture))
            .unwrap_or(0)
    }

    /// The flame layers of a burning entity, from its hitbox: a baby has its own, smaller one.
    fn push_flames(
        &mut self,
        name: &str,
        entity: &mako_world_v774::Entity,
        position: Vec3,
        camera: &Camera,
        mesh: &mut EntityMeshV774,
    ) {
        let Some(size) = entity_size(name) else {
            return;
        };
        let factor = if baby_metadata(name, entity) {
            mako_world_v774::sizes::baby_hitbox_scale(name)
        } else {
            grown_factor(name, entity)
        } * self.attribute_scale(entity);
        let forward = Vec3::new(-camera.yaw.sin(), 0.0, -camera.yaw.cos());
        flame_quads(
            position,
            size.width * factor,
            size.height * factor,
            Vec3::new(-forward.z, 0.0, forward.x),
            -forward,
            &mut self.flame_quads,
        );
        mesh.without_outline(|mesh| {
            for (index, quads) in self.flame_quads.iter().enumerate() {
                mesh.push(quads, false, fire_slot(index), FLAME_TEX_SIZE, 1.0, false);
            }
        });
    }

    /// Notes that the data of map `id` has arrived.
    pub fn note_map(&mut self, id: i32) {
        self.known_maps.insert(id);
    }

    /// The maps in item frames, the nearest to `eye` first: there are only so many pictures.
    pub fn drain_frame_maps(&mut self, eye: Vec3) -> std::vec::Drain<'_, FrameMap> {
        nearest_first(&mut self.frame_maps, eye);
        self.frame_maps.drain(..)
    }

    fn advance_motions(&mut self, dt: f32, scene: &EntityScene<'_>) {
        let entities = &scene.world.entities;
        let Some(blocks) = scene.water.as_ref() else {
            return Arc::make_mut(&mut self.motions).advance(dt, entities);
        };
        let loose = &mut self.loose;
        Arc::make_mut(&mut self.motions).advance_with(dt, entities, |entity| {
            let name = scene.world.entity_kind_name(entity.kind);
            Some(loose.place(entity, name, blocks))
        });
    }

    /// Where the own player is, for orbs and for what it picks up. `attracts`: orbs fly to it.
    pub fn set_own_place(&mut self, world: &World, own: Collector, attracts: bool) {
        self.own_place = Some(own);
        self.loose.look_around(world, &self.motions, own, attracts);
    }

    /// An entity was picked up: it flies to the one who took it. Says where it was and whether it
    /// is an experience orb.
    pub fn take(&mut self, world: &World, taken: i32, collector: i32) -> Option<([f64; 3], bool)> {
        let entity = world.entities.get(taken)?;
        let name = world.entity_kind_name(entity.kind)?;
        let shot = self.projectiles.sample(taken);
        let from = shot
            .map(|(_, pose)| pose.position)
            .or_else(|| self.loose.place_now(entity))
            .or_else(|| self.motions.get(taken).map(|motion| motion.position()))
            .unwrap_or(entity.position);
        let orb = name == hanging::EXPERIENCE_ORB;
        let light = if orb {
            let [x, y, z] = from.map(|v| v.floor() as i32);
            let block = world.block_light(x, y, z).unwrap_or(0);
            let sky = world.sky_light(x, y, z).unwrap_or(15);
            self.light_levels(sky, hanging::orb_light(block))
        } else {
            let eye = 0.85 * crate::v774_server_hud::entity_height(name, entity) as f32;
            self.light_at(world, DVec3::from_array(from).as_vec3(), eye)
        };
        self.pickups.take(
            world,
            &self.motions,
            self.own_place,
            entity,
            from,
            collector,
            light,
            shot,
        );
        Some((from, orb))
    }

    /// Draws what is on its way to the one who picked it up.
    fn draw_pickups(&mut self, scene: &EntityScene<'_>, mesh: &mut EntityMeshV774) {
        let partial = self.motions.partial();
        let origin = scene.camera.render_origin().as_dvec3();
        let pickups = std::mem::take(&mut self.pickups);
        for flight in pickups.flights() {
            let entity = &flight.entity;
            let Some(name) = scene.world.entity_kind_name(entity.kind) else {
                continue;
            };
            if entity.is_invisible() {
                continue;
            }
            let at = DVec3::from_array(flight.position(partial));
            let from = DVec3::from_array(flight.from());
            let moved = at - from;
            let position = (at - origin).as_vec3();
            let (brightness, tint) = flight.light;
            mesh.set_light_tint(Some(tint));
            if let Some((kind, pose)) = flight.shot {
                self.projectiles.draw_model(
                    kind,
                    name,
                    entity,
                    &pose,
                    position,
                    projectile_start(),
                    brightness,
                    mesh,
                );
            } else if name == hanging::EXPERIENCE_ORB {
                let axes = hanging::camera_axes(scene.camera.forward());
                self.hanging
                    .draw_orb(entity, position, flight.age, axes, flight.light, mesh);
                self.push_small_shadow(scene, from, moved, mesh);
            } else if name == dropped::ITEM_ENTITY
                && self.draw_item(scene.world, entity, position, flight.age, brightness, mesh)
            {
                self.push_small_shadow(scene, from, moved, mesh);
            }
        }
        mesh.set_light_tint(None);
        self.pickups = pickups;
    }

    /// The ground shadow of a dropped item or an experience orb.
    fn push_small_shadow(
        &mut self,
        scene: &EntityScene<'_>,
        feet: DVec3,
        moved: DVec3,
        mesh: &mut EntityMeshV774,
    ) {
        let shadow = Shadow {
            feet,
            radius: dropped::SHADOW_RADIUS,
            strength: dropped::SHADOW_STRENGTH,
            covered: false,
            moved,
        };
        push_shadow(
            shadow,
            scene.camera,
            &Ground {
                blocks: scene.water.as_ref(),
                lost: self.sky_lost,
            },
            &mut self.shadow_boxes,
            mesh,
        );
    }

    /// Draws a dropped item and says whether it holds anything.
    fn draw_item(
        &mut self,
        world: &World,
        entity: &mako_world_v774::Entity,
        position: Vec3,
        age: f32,
        brightness: f32,
        mesh: &mut EntityMeshV774,
    ) -> bool {
        let Some((stack, item)) = stack_of(entity)
            .and_then(|stack| Some((stack, item_look(world, stack, Place::Ground)?)))
        else {
            return false;
        };
        let item = item.as_ref();
        let look = ItemLook {
            count: stack.count,
            item_id: stack.item_id,
            uuid: entity.uuid,
            position,
            age,
            brightness,
        };
        if let Some(skull) = self.dropped.skull(item) {
            for copy in 0..5 {
                let heads = &self.worn_heads;
                let lowest = |place: &Mat4| heads.lowest(skull, place);
                let Some(matrix) = self.dropped.skull_ground(item, &look, copy, lowest) else {
                    break;
                };
                self.draw_skull_item(skull, matrix, entity.uuid, Some(stack), brightness, mesh);
            }
        } else {
            self.dropped.draw(item, &look, mesh);
            if crate::v774_hud::glints(stack, &world.registries) {
                self.dropped.draw_glint(mesh);
            }
        }
        true
    }

    #[cfg(test)]
    pub fn fill(&mut self, scene: &EntityScene<'_>, mesh: &mut EntityMeshV774) {
        self.advance(scene);
        self.draw(scene, mesh);
    }

    /// The half of [`Self::fill`] that moves everything on. [`Self::draw`] leaves the motions alone.
    pub fn advance(&mut self, scene: &EntityScene<'_>) {
        let world = scene.world;
        let camera = scene.camera;
        self.pictures = self.pictures.wrapping_add(1);
        self.frame_maps.clear();
        let eye = camera.eye_offset();
        let view = wide_view(camera, scene.aspect);
        self.dropped
            .look_from(view.map(|view| Onlooker { eye, view }));
        Arc::make_mut(&mut self.motions).track_rules(&world.entities, |entity| {
            mako_world_v774::motion_rules_for(
                world.registries.entity_type_name(entity.kind).unwrap_or(""),
                entity,
            )
        });
        let dt = if SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed) {
            f32::from_bits(SHOT_TICK_SECONDS.swap(0, std::sync::atomic::Ordering::Relaxed))
        } else {
            scene.dt
        };
        Arc::make_mut(&mut self.motions).show_at(shown_partial());
        self.display_motion
            .advance(if self.frozen { 0.0 } else { dt }, &world.entities);
        self.frame_dt = dt;
        Arc::make_mut(&mut self.motions).freeze(self.frozen, &world.entities, |entity| {
            world.runs_frozen(entity, scene.local_id)
        });
        // At most eight ticks at a time: the motions drop what is beyond ten.
        if let Some(blocks) = scene.water.as_ref() {
            Arc::make_mut(&mut self.motions).set_dry(&world.entities, |entity| {
                !entity_in_water(blocks, entity.position)
            });
        }
        let mut left = dt;
        while left > 0.4 {
            self.advance_motions(0.4, scene);
            left -= 0.4;
        }
        self.advance_motions(left, scene);
        if let Some(own) = self.own.store.get(self.own.id) {
            let height = f64::from(self.own.height);
            Arc::make_mut(&mut self.motions).seat_on_own(
                &self.own.riders,
                own.position,
                height,
                true,
                &world.entities,
            );
        }
        self.pickups.advance(world, &self.motions, self.own_place);
        self.passive
            .collect_riders(world, self.own.id, &self.own.riders);
    }

    pub fn draw(&mut self, scene: &EntityScene<'_>, mesh: &mut EntityMeshV774) {
        let world = scene.world;
        let camera = scene.camera;
        let eye = camera.eye_offset();
        mesh.clear();
        mesh.hide_shadows(self.shadows_off);
        // Positions below are relative to the render origin (f64 maths).
        mesh.set_origin(camera.render_origin());
        if self.own.active {
            self.draw_own(scene, mesh);
        }
        self.draw_pickups(scene, mesh);
        self.draw_moving_blocks(scene, mesh);
        if world.entities.is_empty() {
            return;
        }
        let (frustum, max_distance) = scene.view();
        let player_frustum = scene.frustum_reaching(PLAYER_FAR);
        let origin = camera.render_origin().as_dvec3();
        let viewpoint = origin + eye.as_dvec3();
        let billboards = Billboards::new(camera.forward());
        let marks_players = scene.viewer.highlights && scene.viewer.spectator;
        self.kinds.begin();
        self.extents.begin();
        for entity in world.entities.iter() {
            if entity.id == scene.local_id || self.watched == Some(entity.id) {
                continue;
            }
            let type_name = || world.entity_kind_name(entity.kind);
            let Some(kind) = self.kinds.get(entity.kind, type_name, Kind::of) else {
                continue;
            };
            mesh.set_light_tint(None);
            // The server names no place for a passenger: its own is where it got on.
            let told = match self.passive.mount_of(entity.id) {
                Some(_) => self.motions.server_place(entity),
                None => entity.position,
            };
            let away = DVec3::from_array(told).distance_squared(viewpoint);
            mesh.set_near(away as u32);
            let range = self.draw_range;
            let extent = self
                .extents
                .get(entity.kind, type_name, |name| Extent::of(name, range));
            let Some(extent) = extent else {
                continue;
            };
            // A display has a range of its own.
            if !matches!(kind.role, Role::Display(_)) {
                let reach = match extent.reach {
                    Some(reach) if !kind.is_baby(entity) && self.attribute_scale(entity) == 1.0 => {
                        reach
                    }
                    _ => type_name().map_or(0.0, |name| self.draw_reach(world, entity, name)),
                };
                let at = match kind.role {
                    Role::Hanging(_) => world.place_of(entity),
                    _ => told,
                };
                if DVec3::from_array(at).distance_squared(viewpoint) >= reach * reach {
                    continue;
                }
            }
            let outline = if marks_players || entity.is_glowing() {
                type_name()
                    .and_then(|name| outline::color_of(world, entity, name, scene.viewer, false))
            } else {
                None
            };
            mesh.set_outline(outline);
            if let Role::Projectile(_) = kind.role {
                let Some((kind, pose)) = self.projectiles.sample(entity.id) else {
                    continue;
                };
                if entity.is_invisible() {
                    continue;
                }
                let absolute = DVec3::from_array(pose.position);
                let position = (absolute - origin).as_vec3();
                if position.distance_squared(eye) > max_distance * max_distance
                    || !frustum.intersects_aabb(
                        position - Vec3::splat(PROJECTILE_CULL),
                        position + Vec3::splat(PROJECTILE_CULL),
                    )
                {
                    continue;
                }
                let Some(name) = type_name() else {
                    continue;
                };
                let brightness = self.lit_by(world, absolute.as_vec3(), 1.0, mesh);
                if kind.is_item() {
                    let age = self.projectiles.age(entity.id);
                    if let Some(item) = thrown_item(world, entity, name)
                        && !shot_objects::hidden(position, eye, age)
                    {
                        self.dropped.draw_display_item(
                            &item,
                            shot_objects::GROUND,
                            shot_objects::thrown_pose(position, camera, 1.0, false),
                            brightness,
                            mesh,
                        );
                    }
                } else {
                    self.projectiles.draw_model(
                        kind,
                        name,
                        entity,
                        &pose,
                        position,
                        projectile_start(),
                        brightness,
                        mesh,
                    );
                }
                continue;
            }
            if let Role::Other = kind.role {
                let Some(name) = type_name() else {
                    continue;
                };
                if name == leash::LEASH_KNOT {
                    let absolute = DVec3::from_array(world.place_of(entity));
                    let position = (absolute - origin).as_vec3();
                    let reach = Vec3::splat(HANGING_CULL);
                    if position.distance_squared(eye) <= max_distance * max_distance
                        && frustum.intersects_aabb(position - reach, position + reach)
                    {
                        self.draw_knot(world, absolute, position, mesh);
                    }
                } else if !self.draw_shot_object(scene, entity, name, &frustum, max_distance, mesh)
                {
                    self.draw_bobber(scene, entity, &frustum, max_distance, mesh);
                }
                continue;
            }
            if let Role::Falling(_) = kind.role {
                if let Some((at, look)) = self.falling.sample(entity)
                    && !entity.is_invisible()
                {
                    self.draw_falling(scene, entity.id, at, look, &frustum, max_distance, mesh);
                }
                continue;
            }
            if let Role::Display(kind) = kind.role {
                let view = (&frustum, max_distance, &billboards);
                self.draw_display(scene, entity, kind, view, mesh);
                continue;
            }
            if let Role::Crystal = kind.role {
                self.draw_crystal(scene, entity, &frustum, max_distance, mesh);
                continue;
            }
            if let Role::Hanging(kind) = kind.role {
                let (absolute, age) = if kind == hanging::Kind::Orb {
                    match self.motions.sample(entity.id) {
                        Some(pose) => (DVec3::from_array(pose.position), pose.age),
                        None => continue,
                    }
                } else {
                    (DVec3::from_array(world.place_of(entity)), 0.0)
                };
                let position = (absolute - origin).as_vec3();
                let hanging =
                    type_name().and_then(|name| Placed::of(name, &world.registries, entity));
                let reach = hanging.map_or(HANGING_CULL, |hanging| {
                    let sides = DVec3::from(hanging.max) - DVec3::from(hanging.min);
                    HANGING_CULL.max(sides.max_element() as f32 / 2.0)
                });
                if position.distance_squared(eye) > max_distance * max_distance
                    || !frustum.intersects_aabb(
                        position - Vec3::splat(reach),
                        position + Vec3::splat(reach),
                    )
                {
                    continue;
                }
                // A frame or painting is lit by the cell it hangs in, not the one above it, which
                // is the ceiling for a frame on one.
                let glow = kind == hanging::Kind::GlowItemFrame;
                let mut brightness = if glow {
                    let (sky, block) = Self::levels_at(world, absolute.as_vec3());
                    self.lit_with(sky, block.max(GLOW_FRAME_LIGHT), mesh)
                } else {
                    self.lit_by(world, absolute.as_vec3(), 0.0, mesh)
                };
                match kind {
                    hanging::Kind::Painting => {
                        let lighting = &self.lighting;
                        let light = |at: Vec3| {
                            let [x, y, z] = (at.as_dvec3() + origin).floor().as_ivec3().to_array();
                            let sky = world.sky_light(x, y, z).unwrap_or(15);
                            lighting.levels(sky, world.block_light(x, y, z).unwrap_or(0))
                        };
                        let textures = self.passive.textures();
                        self.hanging
                            .draw_painting(world, entity, position, textures, light, mesh);
                    }
                    hanging::Kind::ItemFrame | hanging::Kind::GlowItemFrame => {
                        let stack = hanging::frame_stack(entity);
                        let map_id = stack
                            .filter(|stack| {
                                world.item_name(stack.item_id) == Some("minecraft:filled_map")
                            })
                            .and_then(hanging::map_id_of)
                            .filter(|id| self.known_maps.contains(id));
                        let matrix = self.hanging.draw_frame(
                            entity,
                            glow,
                            position,
                            brightness,
                            map_id.is_some(),
                            mesh,
                        );
                        if glow && map_id.is_none() {
                            // What it holds shines.
                            brightness = self.lit_with(15, 15, mesh);
                        }
                        if let Some(id) = map_id {
                            self.frame_maps.push(FrameMap {
                                matrix: hanging::map_matrix(entity, position),
                                id,
                                brightness,
                            });
                        } else if let Some(item) =
                            stack.and_then(|stack| item_look(world, stack, Place::Fixed))
                        {
                            let item = item.as_ref();
                            if let Some(skull) = self.dropped.skull(item) {
                                if let Some(placed) = self.dropped.skull_framed(item, matrix) {
                                    self.draw_skull_item(
                                        skull,
                                        placed,
                                        entity.uuid,
                                        stack,
                                        brightness,
                                        mesh,
                                    );
                                }
                            } else {
                                self.dropped.draw_framed(item, matrix, brightness, mesh);
                                if stack
                                    .is_some_and(|s| crate::v774_hud::glints(s, &world.registries))
                                {
                                    self.dropped.draw_glint(mesh);
                                }
                            }
                        }
                    }
                    hanging::Kind::Orb => {
                        // It shines by itself.
                        mesh.set_light_tint(None);
                        let axes = hanging::camera_axes(camera.forward());
                        let [x, y, z] = absolute.floor().as_ivec3().to_array();
                        let block = world.block_light(x, y, z).unwrap_or(0);
                        let light = self.light_levels(
                            world.sky_light(x, y, z).unwrap_or(15),
                            hanging::orb_light(block),
                        );
                        self.hanging
                            .draw_orb(entity, position, age, axes, light, mesh);
                        self.push_small_shadow(scene, absolute, DVec3::ZERO, mesh);
                    }
                }
                continue;
            }
            let Some(mut pose) = self.motions.sample(entity.id) else {
                continue;
            };
            if let Some(mount) = self.mount_yaw(world, entity.id) {
                pose.turn_on_mount(mount);
            }
            let absolute = DVec3::new(pose.position[0], pose.position[1], pose.position[2]);
            let position = (absolute - origin).as_vec3();
            let Some(name) = type_name() else {
                continue;
            };
            let player = mako_physics_v774::pose::is_posed_player(name);
            let near = if player {
                self.in_chosen_distance(scene, position - eye)
            } else {
                position.distance_squared(eye) <= max_distance * max_distance
            };
            if !near {
                continue;
            }
            // The beam that heals a dragon shows even when the dragon is out of view.
            if let Role::Passive(model) = kind.role
                && is_dragon(model)
                && !entity.is_invisible()
            {
                self.draw_healing(scene, entity.id, absolute, pose.age, mesh);
            }
            let grown = (grown_factor(name, entity) * self.attribute_scale(entity)).max(1.0);
            let seen = if player { &player_frustum } else { &frustum };
            if !extent.in_view(position, grown, seen) {
                continue;
            }
            // A spectator is not drawn for players of other game modes (spectators do not burn).
            let hidden_spectator = name == "minecraft:player"
                && world
                    .players
                    .get(entity.uuid)
                    .is_some_and(|i| i.game_mode == 3)
                && !scene.viewer.spectator;
            if hidden_spectator {
                continue;
            }
            self.draw_living(scene, entity, name, &kind, &pose, absolute, position, mesh);
            mesh.set_light_tint(None);
        }
        mesh.set_light_tint(None);
        mesh.set_outline(None);
        self.draw_leashes(scene, &frustum, max_distance, mesh);
    }

    /// The mob `id` as the window of its inventory shows it: at the origin, `scale` pixels to the
    /// block, upright, turned toward the mouse by `look`, in the light of the screens. Returns its
    /// height in blocks, `None` when there is no such mob.
    pub fn fill_window(
        &mut self,
        scene: &EntityScene<'_>,
        id: i32,
        look: mako_render::player_model::InventoryLook,
        scale: f32,
        mesh: &mut EntityMeshV774,
    ) -> Option<f32> {
        mesh.clear();
        let world = scene.world;
        let entity = world.entities.get(id)?;
        let name = world.entity_kind_name(entity.kind)?;
        let mut pose = self.motions.sample(id)?;
        pose.body_yaw = look.body_yaw;
        pose.head_yaw = look.head_yaw;
        pose.pitch = look.head_pitch;
        let tilt = Mat3::from_rotation_x(look.tilt.to_radians());
        // Down is positive on the screen.
        let upright = Mat4::from_scale(Vec3::new(scale, -scale, scale));
        let kind = Kind::of(name);
        self.draw_in_window(
            scene,
            entity,
            name,
            &pose,
            upright * Mat4::from_mat3(tilt),
            mesh,
        );
        Some(kind.height(name, entity) as f32)
    }

    pub fn fill_doll(
        &mut self,
        scene: &EntityScene<'_>,
        look: mako_render::player_model::InventoryLook,
        scale: f32,
        sample: bool,
        mesh: &mut EntityMeshV774,
    ) -> bool {
        let mut own = std::mem::take(&mut self.own);
        let drawn = self.draw_doll(&mut own, scene, look, scale, sample, mesh);
        self.own = own;
        drawn
    }

    fn draw_doll(
        &mut self,
        own: &mut OwnPlayer,
        scene: &EntityScene<'_>,
        look: mako_render::player_model::InventoryLook,
        scale: f32,
        sample: bool,
        mesh: &mut EntityMeshV774,
    ) -> bool {
        let Some(mut pose) = own.pose().filter(|_| own.active) else {
            return false;
        };
        let Some(entity) = own.store.get_mut(own.id) else {
            return false;
        };
        if sample {
            pose.swing = mako_render::player_model::sample_swing(pose.age);
            pose.swing_off_hand = false;
        }
        let empty_hand = entity
            .equipment
            .get(&dropped::MAIN_HAND)
            .is_none_or(Slot::is_empty);
        let lent = scene
            .world
            .registries
            .id("minecraft:item", DOLL_SAMPLE_ITEM)
            .filter(|_| sample && empty_hand);
        if let Some(id) = lent {
            let stack = Slot {
                count: 1,
                item_id: id as i32,
                added: Vec::new(),
                removed: Vec::new(),
            };
            entity.equipment.insert(dropped::MAIN_HAND, stack);
        }
        turn_doll(&mut pose, look);
        self.own_profile.set(entity.uuid, fetch_own_profile);
        let within = std::mem::replace(&mut self.cosmetics.hats.from_within, false);
        mesh.clear();
        mesh.set_fine_cells(self.fine_cells());
        self.window_eye = Some(DOLL_EYE);
        let matrix = mako_render::player_model::inventory_matrix(0.0, 0.0, scale, look);
        self.draw_in_window(scene, entity, "minecraft:player", &pose, matrix, mesh);
        self.window_eye = None;
        self.cosmetics.hats.from_within = within;
        if lent.is_some() {
            entity.equipment.insert(dropped::MAIN_HAND, Slot::empty());
        }
        true
    }

    fn draw_in_window(
        &mut self,
        scene: &EntityScene<'_>,
        entity: &mako_world_v774::Entity,
        name: &str,
        pose: &mako_world_v774::EntityPose,
        matrix: Mat4,
        mesh: &mut EntityMeshV774,
    ) {
        mesh.set_origin(IVec3::ZERO);
        mesh.set_outline(None);
        mesh.hide_shadows(true);
        mesh.place_in_window(matrix);
        self.dropped.look_from(None);
        self.in_window = true;
        let absolute = DVec3::from_array(pose.position);
        self.draw_living(
            scene,
            entity,
            name,
            &Kind::of(name),
            pose,
            absolute,
            Vec3::ZERO,
            mesh,
        );
        self.in_window = false;
        mesh.set_light_tint(None);
        mesh.leave_window();
    }

    /// Where the body of the animal or monster under `rider` faces; none on a boat or a cart.
    fn mount_yaw(&self, world: &World, rider: i32) -> Option<f32> {
        let mount = self.passive.mount_of(rider)?;
        let name = world.entity_name(mount)?;
        if mako_render::v774::vehicle_model(name).is_some() {
            return None;
        }
        self.motions.sample(mount).map(|pose| pose.body_yaw)
    }

    /// Draws the blocks pistons have under way.
    fn draw_moving_blocks(&mut self, scene: &EntityScene<'_>, mesh: &mut EntityMeshV774) {
        let origin = scene.camera.render_origin().as_dvec3();
        let eye = scene.camera.eye_offset();
        for piece in self.moving_blocks.pieces() {
            let Some(sides) = &piece.light else {
                continue;
            };
            let corner = (DVec3::from_array(piece.at) - origin).as_vec3();
            mesh.set_near(corner.distance_squared(eye) as u32);
            let block = dropped::LoneBlock {
                state: piece.state as i32,
                choice: piece.choice,
                corner,
                sides,
                translucent: piece.translucent,
            };
            self.dropped
                .draw_block(block, eye, &self.lighting.lighting, mesh);
        }
    }

    /// Draws a primed TNT or a falling block with its feet at `at`.
    #[allow(clippy::too_many_arguments)]
    fn draw_falling(
        &mut self,
        scene: &EntityScene<'_>,
        id: i32,
        at: [f64; 3],
        look: falling::Look,
        frustum: &Frustum,
        max_distance: f32,
        mesh: &mut EntityMeshV774,
    ) {
        if matches!(look, falling::Look::Hidden) {
            return;
        }
        let camera = scene.camera;
        let absolute = DVec3::from_array(at);
        let position = (absolute - camera.render_origin().as_dvec3()).as_vec3();
        if !falling_in_view(at, camera, frustum, max_distance) {
            return;
        }
        match look {
            falling::Look::Primed { left, block } => {
                let (level, tint) =
                    self.light_at(scene.world, absolute.as_vec3(), falling::TNT_EYE);
                self.dropped.draw_primed(
                    block,
                    falling::primed_matrix(position, left),
                    tint.map(|c| c * level),
                    mako_render::v774::primed::flashes(left),
                    mesh,
                );
            }
            falling::Look::Block { state } => {
                if let Some((light, shift)) = self.falling.light(id) {
                    let block = dropped::LoneBlock {
                        state,
                        choice: self.falling.variant(id),
                        corner: position - Vec3::new(0.5, 0.0, 0.5) + Vec3::from(shift),
                        sides: light,
                        translucent: false,
                    };
                    let eye = camera.eye_offset();
                    self.dropped
                        .draw_block(block, eye, &self.lighting.lighting, mesh);
                }
            }
            falling::Look::Hidden => {}
        }
        let shadow = Shadow {
            feet: absolute,
            radius: FALLING_SHADOW,
            strength: 1.0,
            covered: false,
            moved: DVec3::ZERO,
        };
        push_shadow(
            shadow,
            camera,
            &Ground {
                blocks: scene.water.as_ref(),
                lost: self.sky_lost,
            },
            &mut self.shadow_boxes,
            mesh,
        );
    }

    /// Draws a block or item display: its model under the entity's position, billboard,
    /// interpolated transformation and (items) display context. Of a text display only the shadow is
    /// drawn here, its text comes with the labels (`v774_displays`).
    fn draw_display(
        &mut self,
        scene: &EntityScene<'_>,
        entity: &mako_world_v774::Entity,
        kind: display::Kind,
        (frustum, max_distance, billboards): (&Frustum, f32, &Billboards),
        mesh: &mut EntityMeshV774,
    ) {
        let world = scene.world;
        let camera = scene.camera;
        let reach = Reach::of(entity);
        let at = self.motions.placement(entity);
        let absolute = DVec3::from_array(at.position);
        let position = (absolute - camera.render_origin().as_dvec3()).as_vec3();
        let far = (64.0 * self.draw_range.factor() as f32 * reach.view_range.clamp(0.0, 64.0))
            .min(max_distance);
        if position.distance_squared(camera.eye_offset()) > far * far
            || !reach.in_view(position, frustum)
        {
            return;
        }
        let base = display::base(entity);
        let shadow = Shadow {
            feet: absolute,
            radius: base.shadow_radius,
            strength: base.shadow_strength,
            covered: false,
            moved: DVec3::ZERO,
        };
        push_shadow(
            shadow,
            camera,
            &Ground {
                blocks: scene.water.as_ref(),
                lost: self.sky_lost,
            },
            &mut self.shadow_boxes,
            mesh,
        );
        let (brightness, tint) = match base.brightness {
            Some((block, sky)) => self.light_levels(sky, block),
            // A display is lit by the cell it is in, not the one above its feet.
            None => self.light_at(world, absolute.as_vec3(), 0.0),
        };
        mesh.set_light_tint(Some(tint));
        let pose = Mat4::from_translation(position)
            * billboards.turn(base.billboard, at.yaw, at.pitch)
            * self
                .display_motion
                .matrix(entity.id, world.entities.arrival(entity.id), &base);
        match kind {
            display::Kind::Block => {
                if let Some(state) = display::block_state(entity)
                    && !self.draw_skull_state(state, pose, entity.uuid, brightness, mesh)
                {
                    mesh.with_block_outline(|mesh| {
                        self.dropped
                            .draw_displayed_state(state, pose, brightness, mesh);
                    });
                }
            }
            display::Kind::Item => {
                if let Some((stack, context)) = display::item(entity)
                    && let Some(name) = item_look(world, stack, display_place(context))
                {
                    let name = displayed_model(&name, context);
                    // An item model's front is its -Z side, which a display turns to its +Z
                    // (measured: swords and apples came out mirrored without this turn).
                    let pose = pose * Mat4::from_rotation_y(std::f32::consts::PI);
                    if let Some(skull) = self.dropped.skull(name) {
                        if let Some(matrix) = self.dropped.skull_displayed(name, context, pose) {
                            self.draw_skull_item(
                                skull,
                                matrix,
                                entity.uuid,
                                Some(stack),
                                brightness,
                                mesh,
                            );
                        }
                    } else {
                        self.dropped
                            .draw_displayed_item(name, context, pose, brightness, mesh);
                        if crate::v774_hud::glints(stack, &world.registries) {
                            self.dropped.draw_glint(mesh);
                        }
                    }
                }
            }
            display::Kind::Text => {}
        }
    }

    /// The local player's model, where the camera's player stands, in third person.
    fn draw_own(&mut self, scene: &EntityScene<'_>, mesh: &mut EntityMeshV774) {
        let mut own = std::mem::take(&mut self.own);
        own.motions.track_rules(&own.store, |_| MotionRules {
            exact: true,
            ..motion_rules("minecraft:player")
        });
        let own_dt = if SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed) {
            self.frame_dt
        } else {
            scene.dt
        };
        own.motions.show_at(shown_partial());
        own.motions.advance(own_dt, &own.store);
        if own.shown
            && let (Some(entity), Some(mut pose)) = (own.store.get(own.id), own.pose())
            && pose.dying.is_none_or(|ticks| ticks < OWN_BODY_LIES)
        {
            if let Some(mount) = self.mount_yaw(scene.world, entity.id) {
                pose.turn_on_mount(mount);
            }
            let absolute = DVec3::from_array(entity.position);
            let origin = scene.camera.render_origin().as_dvec3();
            let position = (absolute - origin).as_vec3();
            let name = "minecraft:player";
            mesh.set_outline(outline::color_of(
                scene.world,
                entity,
                name,
                scene.viewer,
                true,
            ));
            self.draw_living(
                scene,
                entity,
                name,
                &Kind::of(name),
                &pose,
                absolute,
                position,
                mesh,
            );
            mesh.set_light_tint(None);
            mesh.set_outline(None);
        }
        self.own = own;
    }

    /// The arrows and stings in a player's or mannequin's body, by the numbers the server counts.
    fn draw_stuck(
        &mut self,
        entity: &mako_world_v774::Entity,
        model: &MobModel,
        eye: Vec3,
        brightness: f32,
        mesh: &mut EntityMeshV774,
    ) {
        for (kind, index, cell, size) in [
            (Stuck::Arrow, META_ARROWS, 0, PROJECTILE_TEX_SIZE),
            (
                Stuck::Sting,
                META_STINGS,
                projectiles::STING_CELL,
                STING_TEX_SIZE,
            ),
        ] {
            let Some(EntityDataValue::Int(count)) = entity.metadata.get(&index) else {
                continue;
            };
            let slot = projectile_start() + cell;
            for matrix in stuck_matrices(kind, *count, entity.id, model, &self.part_mats.0) {
                stuck_quads(kind, matrix, &mut self.armour_quads);
                // Both sides of a plane lie on each other: only the one that is seen is drawn.
                self.armour_quads
                    .retain(|quad| quad.normal.dot(eye - quad.corners[0]) > 0.0);
                mesh.push(&self.armour_quads, false, slot, size, brightness, false);
            }
        }
    }

    /// Draws one entity that has a pose: a dropped item or a model with its armour, held items,
    /// shadow and flames. `position` is `absolute` relative to the render origin.
    #[allow(clippy::too_many_arguments)]
    fn draw_living(
        &mut self,
        scene: &EntityScene<'_>,
        entity: &mako_world_v774::Entity,
        name: &str,
        kind: &Kind,
        pose: &mako_world_v774::EntityPose,
        absolute: DVec3,
        position: Vec3,
        mesh: &mut EntityMeshV774,
    ) {
        let world = scene.world;
        let camera = scene.camera;
        let viewer = self.window_eye.unwrap_or_else(|| self.eye(scene));
        let burning = self.flames
            && !self.in_window
            && !matches!(kind.role, Role::Item)
            && matches!(entity.metadata.get(&0), Some(EntityDataValue::Byte(flags)) if flags & 1 != 0)
            && !kind.fire_immune;
        if !burning && draws_nothing(world, entity, name, scene) {
            return;
        }
        let (brightness, tint) = if burning || self.in_window {
            (1.0, None)
        } else {
            // The real client reads the light at the eye: a pig (eye 0.6) and a zombie (1.74)
            // standing at the same spot read different cells (`probe_pig`, `probe_zombie`).
            let eye = 0.85 * kind.height(name, entity) as f32 * self.attribute_scale(entity);
            let (brightness, tint) = if let Some(cage) = &self.in_cage {
                let [sky, block] = cage.light;
                self.light_levels(sky, block)
            } else if name == "minecraft:glow_squid" {
                self.glow_squid_light(world, entity, absolute.as_vec3() + Vec3::Y * eye)
            } else if shines(name) {
                let at = absolute.as_vec3() + Vec3::Y * eye;
                self.light_levels(Self::levels_at(world, at).0, 15)
            } else {
                self.light_at(world, absolute.as_vec3(), eye)
            };
            (brightness, Some(tint))
        };
        mesh.set_light_tint(tint);
        let own = entity.id == scene.local_id;
        let body = visibility::body_of(world, entity, name, scene.viewer, own);
        let thing = match kind.role {
            Role::Item => true,
            Role::Passive(model) => is_vehicle(model),
            _ => false,
        };
        if thing && body != Body::Shown {
            if burning {
                self.push_flames(name, entity, position, camera, mesh);
            }
            return;
        }
        if let Role::Item = kind.role {
            if self.draw_item(world, entity, position, pose.age, brightness, mesh) {
                self.push_small_shadow(scene, absolute, DVec3::ZERO, mesh);
            }
            return;
        }
        if let Role::Passive(passive) = kind.role {
            self.draw_passive(
                scene, entity, name, passive, pose, position, brightness, body, mesh,
            );
            if burning {
                self.push_flames(name, entity, position, camera, mesh);
            }
            return;
        }
        let Role::Mob(index) = kind.role else {
            return;
        };
        // A giant has the cells of a zombie but a model of its own.
        let model = match &MODELS[index] {
            model if model.name == name => model,
            model => mob_model(name).unwrap_or(model),
        };
        let mut slim = false;
        // The cells of the cape and elytra textures a player or mannequin carries: a downloaded
        // cape or a texture already in the entity sheet, named by the profile.
        let mut cape: Option<(u16, [u32; 2])> = None;
        let mut wings: Option<(u16, [u32; 2])> = None;
        let mut mako_cape: Option<(u16, [u32; 2])> = None;
        let shows_cape = |_: &&str| skin_parts::shows_cape(model.name, entity);
        let (slot, tex_size) = if model.name == "minecraft:player" {
            let own = self.own_profile.uuid == Some(entity.uuid);
            if skin_parts::shows_cape(model.name, entity) {
                mako_cape = self
                    .mako_cape(entity.uuid, own)
                    .map(|slot| (slot, [64, 64]));
            }
            let parsed = player_skin_of(&mut self.skins, &mut self.own_profile, world, entity.uuid);
            let downloaded = parsed
                .as_ref()
                .and_then(|parsed| parsed.url.as_deref())
                .and_then(|url| {
                    if own {
                        self.textures.own_skin_slot(url)
                    } else {
                        self.textures.skin_slot(url)
                    }
                });
            cape = parsed
                .and_then(|parsed| parsed.cape_url.as_deref())
                .filter(shows_cape)
                .and_then(|url| self.textures.cape_slot(url))
                .map(|slot| (slot, [64, 64]));
            slim = match (&downloaded, &parsed) {
                (Some(_), Some(parsed)) => parsed.model == SkinModel::Slim,
                _ => default_skin_model(entity.uuid) == SkinModel::Slim,
            };
            (
                downloaded.unwrap_or_else(|| default_slot(entity.uuid)),
                [64, 64],
            )
        } else if model.name == "minecraft:mannequin" {
            let mut slot = None;
            // Mannequins default to the slim Alex.
            slim = true;
            if let Some(EntityDataValue::ResolvableProfile(resolvable)) = entity.metadata.get(&17) {
                let props = match &resolvable.profile {
                    ProfileKind::Partial { properties, .. }
                    | ProfileKind::Complete { properties, .. } => properties.as_slice(),
                };
                let parsed = self.skins.get(entity.uuid, props);
                let cape_url = parsed.and_then(|parsed| parsed.cape_url.as_deref());
                slot = parsed
                    .as_ref()
                    .and_then(|parsed| parsed.url.as_deref())
                    .and_then(|url| self.textures.skin_slot(url));
                if slot.is_some() {
                    slim = parsed.is_some_and(|parsed| parsed.model == SkinModel::Slim);
                }
                // A texture and model given in the profile itself (`/summon mannequin` with
                // `profile: {texture, model}`) name one of the jar's default skins.
                let patch = &resolvable.skin_patch;
                let trims = &self.trims;
                let packed = |location: &str, kind| {
                    let key = pack_texture(location, kind)?;
                    trims.cell(pack_look(&key))
                };
                let named = |location: &str| {
                    sheet_texture(location).or_else(|| {
                        packed(location, trims::TEXTURE).map(|cell| (cell, CAPE_TEX_SIZE))
                    })
                };
                cape = match cape_url.filter(shows_cape) {
                    Some(url) => self.textures.cape_slot(url).map(|slot| (slot, [64, 64])),
                    None => patch.cape.as_deref().and_then(named),
                };
                wings = patch.elytra.as_deref().and_then(named);
                if let Some(index) = patch.body.as_deref().and_then(default_skin_index_of) {
                    slot = Some(default_skin_slot(index));
                    slim = index < 9;
                } else if let Some(cell) = patch
                    .body
                    .as_deref()
                    .and_then(|location| packed(location, trims::SKIN))
                {
                    slot = Some(cell);
                    slim = false;
                }
                if let Some(model) = patch.model {
                    slim = model == 1;
                }
            }
            (slot.unwrap_or_else(alex_slot), [64, 64])
        } else {
            let angry = if charging(name, entity) {
                mob_overlay_slot(index)
            } else {
                None
            };
            (
                angry.unwrap_or_else(|| mob_base_slot(index)),
                model.tex_size,
            )
        };
        let held = |hand| {
            entity
                .equipment
                .get(&hand)
                .filter(|stack| !stack.is_empty())
                .and_then(|stack| item_look(world, stack, arm_place(world, entity, hand)))
        };
        let humanoid = matches!(model.name, "minecraft:player" | "minecraft:mannequin");
        let held = [held(MAIN_HAND), held(OFF_HAND)];
        let mut hands = self.rod_models(
            entity.id,
            held.each_ref().map(|name| name.as_deref().map(hand_model)),
        );
        let mut uses = [ArmUse::None; 2];
        // The models of a used item, `None` where it is the one it always has.
        let mut used = [None; 2];
        // A look somebody chose has stages of its own.
        let mut chosen = [None, None];
        if humanoid {
            let cast = self.cast_rods(entity.id, using::held_items(world, entity));
            let in_use = using::in_use(world, entity, pose.using, cast);
            for (i, hand) in [MAIN_HAND, OFF_HAND].into_iter().enumerate() {
                if let Some((arm, model)) = using::hand_use(world, entity, hand, pose.using) {
                    uses[i] = arm;
                    used[i] = model;
                    if model.is_some() || in_use[i] != InUse::default() {
                        chosen[i] = chosen_look(world, entity, hand, in_use[i]);
                    }
                }
            }
        }
        for (used, chosen) in used.iter_mut().zip(&chosen) {
            if let Some(look) = chosen {
                *used = Some(hand_model(look));
            }
        }
        let model = if slim && humanoid {
            &MODELS[SLIM_MODEL]
        } else {
            model
        };
        // A remote player's pose comes from entity data index 6 alone, not from the flags byte.
        let remote_pose = if humanoid {
            mako_physics_v774::pose::remote_pose(entity)
        } else {
            mako_physics_v774::Pose::Standing
        };
        let sneaking = remote_pose == mako_physics_v774::Pose::Crouching;
        let gliding = pose.gliding.is_some();
        // The gliding pose without the flag swims (a mannequin posed by a command).
        let swimming = remote_pose == mako_physics_v774::Pose::Swimming
            || (remote_pose == mako_physics_v774::Pose::FallFlying && !gliding);
        let swim_in_water = pose.swim > 0.0
            && scene
                .water
                .as_ref()
                .is_some_and(|blocks| entity_in_water(blocks, pose.position));
        let baby = kind.is_baby(entity);
        let slime_size = if matches!(model.name, "minecraft:slime" | "minecraft:magma_cube") {
            match entity.metadata.get(&16) {
                Some(EntityDataValue::Int(size)) => (*size).max(1),
                _ => 1,
            }
        } else {
            1
        };
        let (small_stand, show_arms, show_base_plate, stand_poses) =
            if model.name == "minecraft:armor_stand" {
                let flags = match entity.metadata.get(&15) {
                    Some(EntityDataValue::Byte(b)) => *b,
                    _ => 0,
                };
                let mut poses = DEFAULT_STAND_POSES;
                for (slot, entry) in poses.iter_mut().enumerate() {
                    if let Some(EntityDataValue::Rotations(rot)) =
                        entity.metadata.get(&(16 + slot as u8))
                    {
                        *entry = *rot;
                    }
                }
                (
                    flags & 0x01 != 0,
                    flags & 0x04 != 0,
                    flags & 0x08 == 0,
                    Some(poses),
                )
            } else {
                (false, false, true, None)
            };
        let scale = match model.name {
            "minecraft:slime" => SLIME_SCALE * grown_factor(name, entity),
            "minecraft:magma_cube" | "minecraft:phantom" => grown_factor(name, entity),
            _ => 1.0,
        };
        // The `minecraft:scale` attribute grows or shrinks every living entity (the server's
        // `/attribute ... minecraft:scale`), a plain model scale about its feet.
        let scale = scale * self.attribute_scale(entity);
        let upside_down = upside_down(world, entity, name);
        let flip = if upside_down {
            kind.height(name, entity) as f32 + 0.1
        } else {
            0.0
        };
        // Bits of a mob's flags: 2 it is left-handed, 4 it is attacking. The byte 15 of a player
        // or an armour stand means something else.
        let mob_flags = match entity.metadata.get(&15) {
            Some(EntityDataValue::Byte(flags))
                if !matches!(name, "minecraft:player" | "minecraft:armor_stand") =>
            {
                *flags
            }
            _ => 0,
        };
        let left_handed = mob_flags & 0x02 != 0;
        let left_main = left_handed
            || humanoid
                && matches!(
                    entity.metadata.get(&AVATAR_MAIN_HAND),
                    Some(EntityDataValue::HumanoidArm(0))
                );
        let [main_item, off_item] = hands.map(|item| using::lifts_arm(name, item));
        // The arms that hold a spyglass to the eye, in model order: right, left.
        let spyglass = match entity.metadata.get(&LIVING_FLAGS) {
            Some(EntityDataValue::Byte(flags)) if humanoid && flags & 1 != 0 => {
                let offhand = flags & 2 != 0;
                let held = hands[usize::from(offhand)]
                    .is_some_and(|name| name == hand_model("minecraft:spyglass"));
                let left = offhand != left_main;
                [held && !left, held && left]
            }
            _ => [false; 2],
        };
        let crossbow_piglin = name == "minecraft:piglin"
            && hands[0].is_some_and(|item| item.starts_with("minecraft:crossbow"));
        let aggressive = !crossbow_piglin && mob_flags & 0x04 != 0 || charging(name, entity);
        let piglin_arms = if name != "minecraft:piglin" {
            PiglinArms::Free
        } else if crossbow_piglin {
            entity
                .equipment
                .get(&MAIN_HAND)
                .map_or(PiglinArms::Free, |stack| {
                    if let Some(using) = pose.using {
                        let ticks = crate::v774_item_use::crossbow_charge_ticks(stack, |id| {
                            world.registries.name("minecraft:enchantment", id)
                        });
                        PiglinArms::Charging((using / ticks.max(1) as f32).min(1.0))
                    } else if crate::v774_item_use::loaded_crossbow_model(
                        "minecraft:crossbow",
                        stack,
                        |id| world.item_name(id),
                    )
                    .is_some()
                    {
                        PiglinArms::Holding
                    } else {
                        PiglinArms::Free
                    }
                })
        } else if admires(world, entity) {
            PiglinArms::Admiring
        } else {
            PiglinArms::Free
        };
        let lying = matches!(
            entity.metadata.get(&6),
            Some(EntityDataValue::Pose(id)) if *id == mako_physics_v774::Pose::Sleeping.id()
        )
        .then(|| scene.water.as_ref())
        .flatten()
        .and_then(|blocks| crate::v774_view::bed_facing_yaw(blocks, absolute.to_array()));
        let carried_block = carried_block(name, entity);
        let mob_spear = using::mob_spear(world, entity, name, left_handed, pose.using);
        let raises_head = enderman::is_angry(name, entity);
        let mob_pose = MobPose {
            carries_block: carried_block.is_some(),
            raises_head,
            lying,
            // Its arm only goes up with a use that was seen to begin.
            spyglass: spyglass.map(|eye| eye && pose.using.is_some()),
            aggressive,
            bow: hands[0].is_some_and(|item| item == "minecraft:bow"),
            left_handed,
            piglin_arms,
            // The arms in model order: right, left.
            holding: if left_main {
                [off_item, main_item]
            } else {
                [main_item, off_item]
            },
            stabs: (humanoid || mob_spear.is_some()) && pose.stabs,
            mob_spear,
            uses: settled(
                if left_main { [uses[1], uses[0]] } else { uses },
                usize::from(left_main),
            ),
            position: if sneaking {
                position - Vec3::Y * CROUCH_DROP
            } else if raises_head {
                position + self.tremble.next()
            } else {
                position
            },
            body_yaw: pose.body_yaw,
            // The head turns the other way on an upside-down body.
            head_yaw: if upside_down {
                -pose.head_yaw
            } else {
                pose.head_yaw
            },
            head_pitch: if upside_down { -pose.pitch } else { pose.pitch },
            limb_swing: pose.steps(baby),
            // A fast glider's arms and legs all but stop swinging.
            limb_amount: if gliding {
                pose.limb_amount / glide::limb_damp(pose.velocity)
            } else {
                pose.limb_amount
            },
            age: pose.age,
            swing: pose.swing,
            swing_off_hand: pose.swing_off_hand != left_main,
            on_ground: entity.on_ground,
            sneaking,
            riding: self.passive.mount_of(entity.id).is_some(),
            swim: if humanoid { pose.swim } else { 0.0 },
            swimming,
            swim_in_water,
            // A small armour stand has the head and the body of a young one.
            baby: baby || small_stand,
            scale,
            show_arms,
            show_base_plate,
            stand_poses,
            upside_down: flip,
            fall: pose
                .dying
                .and_then(|ticks| mako_render::v774::death_fall(name, ticks)),
            accessories: 0,
            layers: skin_parts::shown_layers(name, entity),
            cape: cape_swing(
                pose.cape_lag,
                pose.body_yaw,
                if own { self.own_cape_step } else { 0.0 },
            ),
            gliding,
            glide_lean: pose
                .gliding
                .map_or(0.0, |ticks| (ticks * ticks / 100.0).clamp(0.0, 1.0)),
            spinning: matches!(
                entity.metadata.get(&LIVING_FLAGS),
                Some(EntityDataValue::Byte(flags))
                    if humanoid && *flags as u8 & LIVING_FLAG_SPIN != 0
            ),
            glide_roll: if gliding {
                glide::roll(pose.body_yaw + pose.head_yaw, pose.velocity)
            } else {
                0.0
            },
            wings: pose.wings,
            guardian: if matches!(name, "minecraft:guardian" | "minecraft:elder_guardian") {
                let mood = self.motions.mood(entity.id);
                let eye = position + Vec3::Y * mako_world_v774::sizes::eye_height(name);
                GuardianPose {
                    tail: mood.tail,
                    spikes: mood.spikes,
                    eye: guardian_pupil(viewer - eye, pose.body_yaw + pose.head_yaw),
                }
            } else {
                GuardianPose::default()
            },
            nose_rate: entity.id.rem_euclid(10) as f32 * 0.01,
            beat: mako_render::v774::phantom_beat(entity.id, pose.age),
        };
        let mut accessories = 0u8;
        let mut cape_cell: Option<(u16, [u32; 2])> = None;
        let mut wing_cell: Option<(u16, [u32; 2])> = None;
        let only_head = visibility::only_head(world, entity, name, scene.viewer, own);
        let elytra = entity
            .equipment
            .get(&4)
            .filter(|_| !only_head)
            .filter(|stack| armour::wears_wings(world.item_name(stack.item_id), stack));
        if humanoid {
            if elytra.is_some() {
                accessories |= 2;
                wing_cell = Some(wings.or(cape).unwrap_or(ELYTRA_CELL));
            } else if let Some(cape) = mako_cape.or(cape)
                && body == Body::Shown
            {
                accessories |= 1;
                cape_cell = Some(cape);
            }
        }
        let mob_pose = MobPose {
            accessories,
            ..mob_pose
        };
        // Around an invisible player too (`1.21.11-shots-swirl/r3_invisible`, oracle run 52301566226).
        if mob_pose.spinning && matches!(name, "minecraft:player" | "minecraft:mannequin") {
            let eye = camera.eye_offset();
            riptide::swirl_quads(model, &mob_pose, eye, &mut self.accessory_quads);
            shot_objects::push_swirl(&mut self.accessory_quads, brightness, mesh);
        }
        model.quads_and_parts(&mob_pose, &mut self.quads, &mut self.part_mats.0);
        self.accessory_quads.clear();
        if elytra.is_some() && model.wears_wings() {
            accessories = 2;
            wing_cell = Some(ELYTRA_CELL);
            model.wing_quads(&mob_pose, &mut self.accessory_quads);
        } else if accessories != 0 {
            let accessory = &mut self.accessory_quads;
            self.quads.retain(|quad| {
                if matches!(quad.part, "cloak" | "left_wing" | "right_wing") {
                    accessory.push(*quad);
                    false
                } else {
                    true
                }
            });
            if self.wavy_capes
                && accessories & 1 != 0
                && let Some(cloak) = model.part_index("cloak")
            {
                wave_cape(
                    &mut self.accessory_quads,
                    self.part_mats.0[cloak],
                    mob_pose.cape[0],
                    mob_pose.age,
                    cape_speed(pose.cape_lag),
                );
            }
            // The player model's texels are normalised by 64 x 64; a 64 x 32 sheet texture
            // (the elytra) needs its v stretched back.
            if matches!(cape_cell.or(wing_cell), Some((_, [_, 32]))) {
                for quad in &mut self.accessory_quads {
                    for uv in &mut quad.uvs {
                        uv[1] *= 2.0;
                    }
                }
            }
        }
        if accessories != 0
            && let Some((cell, size)) = cape_cell.or(wing_cell)
        {
            // A wing is painted on one face only. Seen from its other side the real client
            // shades that face as if it looked at the camera (dark under a crouching wing,
            // `1.21.11-shots-shadows/rest_side`).
            if accessories & 2 != 0 {
                let eye = viewer;
                for quad in &mut self.accessory_quads {
                    if quad.normal.dot(eye - quad.corners[0]) < 0.0 {
                        quad.normal = -quad.normal;
                    }
                }
            }
            // A cape is solid whatever its texture holds; wings cut their clear texels.
            let alpha = if accessories & 1 != 0 {
                SOLID_ALPHA
            } else {
                1.0
            };
            let drawn = self.show_hd_cape(entity.uuid, cell, brightness, alpha, mesh);
            let wings = accessories & 2 != 0;
            if wings {
                mesh.toggle_worn();
            }
            if drawn {
                mesh.push_alpha(
                    &self.accessory_quads,
                    false,
                    cell,
                    size,
                    brightness,
                    // Neither a cape nor wings take the hurt flash (`1.21.11-shots-flash4`, a
                    // black cape stays black).
                    false,
                    [1.0; 3],
                    alpha,
                );
            }
            if wings {
                mesh.toggle_worn();
            }
            if elytra.is_some_and(|stack| crate::v774_hud::glints(stack, &world.registries)) {
                mesh.push_armour_glint(&self.accessory_quads, glint_slot());
            }
        }
        if model.name == "minecraft:creaking" {
            mako_render::v774::passive_models::PModel::face_eye(&mut self.quads, viewer);
        }
        if only_head && body == Body::SeeThrough {
            self.quads.retain(|quad| quad.part == "head");
        }
        if body != Body::Shown && !outline::leaves_out_body(entity, name) {
            mesh.push_outline_only(&self.quads, false, slot, tex_size);
            // The clothes of a stray, bogged or drowned have no part in it
            // (`1.21.11-shots-glow/18_hidden_layers`).
        }
        match body {
            Body::Shown if outline::leaves_out_body(entity, name) => {
                mesh.without_outline(|mesh| {
                    mesh.push(&self.quads, false, slot, tex_size, brightness, pose.hurt);
                });
            }
            Body::Shown => {
                mesh.push(&self.quads, false, slot, tex_size, brightness, pose.hurt);
            }
            Body::SeeThrough => {
                mesh.push_see_through(&self.quads, slot, tex_size, brightness);
                if only_head {
                    return;
                }
            }
            Body::Hidden => {}
        }
        let shown = body == Body::Shown;
        if let Some(overlay) = mob_overlay_slot(index).filter(|_| shown || model.name == BREEZE) {
            if model.name == "minecraft:zombie_villager" {
                let (kind, profession, level) = villager_data(entity);
                self.armour_quads.clear();
                let hat = self.villager_hats.biome_shows(true, kind, profession);
                self.armour_quads.extend(
                    self.quads
                        .iter()
                        .filter(|quad| hat || !quad.is_on_villagers_head()),
                );
                let biome = zombie_villager_type_slot(kind);
                mesh.push(
                    &self.armour_quads,
                    true,
                    biome,
                    tex_size,
                    brightness,
                    pose.hurt,
                );
                // The young have no work, but the hat of it takes away that of the biome.
                let profession = if baby { 0 } else { profession };
                let layers = [
                    zombie_villager_profession_slot(profession),
                    zombie_villager_level_slot(profession, level),
                ];
                for slot in layers.into_iter().flatten() {
                    mesh.push(&self.quads, true, slot, tex_size, brightness, pose.hurt);
                }
            } else if model.name == BREEZE {
                // The wind around it.
                mesh.without_outline(|mesh| {
                    mesh.push(&self.quads, true, overlay, tex_size, brightness, pose.hurt);
                });
            } else {
                mesh.push(&self.quads, true, overlay, tex_size, brightness, pose.hurt);
            }
        }
        if name == "minecraft:creeper"
            && matches!(
                entity.metadata.get(&META_CHARGED),
                Some(EntityDataValue::Boolean(true))
            )
            && let Some(charge) = mob_overlay_slot(index)
        {
            model.grown_quads(&self.part_mats.0, CHARGE_GROWS, &mut self.armour_quads);
            let shift = [(pose.age * CHARGE_RATE).fract(); 2];
            mesh.push_charge(&self.armour_quads, charge, tex_size, shift);
        }
        if name == "minecraft:wither"
            && passive::wounds(world, entity) >= 0.5
            && let Some(charge) = mob_overlay_slot(index)
        {
            model.grown_quads(
                &self.part_mats.0,
                WITHER_CHARGE_GROWS,
                &mut self.armour_quads,
            );
            let shift = wither_charge_shift(pose.age);
            mesh.push_charge(&self.armour_quads, charge, tex_size, shift);
        }
        // Glowing eyes stay when the body goes (seen on spiders, endermen, phantoms and breezes).
        mesh.toggle_worn();
        if let Some(eyes) = mob_eyes_slot(index).filter(|_| shown || model.name != CREAKING) {
            // A creaking's eyes only shine while it is awake (entity data 17, Minecraft Wiki), a breeze's take the
            // shade of their side but not the dark (`1.21.11-model-moves/b_wind_*`, oracle run
            // 52124889723).
            let awake = || {
                matches!(
                    entity.metadata.get(&17),
                    Some(EntityDataValue::Boolean(true))
                )
            };
            if model.name == "minecraft:breeze" {
                mesh.set_light_tint(None);
                mesh.push(&self.quads, false, eyes, tex_size, 1.0, false);
                mesh.set_light_tint(tint);
            } else if model.name != "minecraft:creaking" || awake() {
                let mut quads = &self.quads;
                if enderman::HIDDEN_FROM_BEHIND.contains(&name) {
                    enderman::outer_sides(quads, camera.eye_offset(), &mut self.accessory_quads);
                    quads = &self.accessory_quads;
                }
                mesh.push_emissive(quads, eyes, tex_size);
            }
        }
        mesh.toggle_worn();
        for (layer, glow) in model.glow.iter().enumerate().filter(|_| shown) {
            let Some(slot) = mob_glow_slot(index, layer) else {
                continue;
            };
            match glow.kind {
                GlowKind::Steady => mesh.push_emissive(&self.quads, slot, tex_size),
                kind => mesh.push_glow(&self.quads, slot, tex_size, glow_alpha(kind, pose.age)),
            }
        }
        if model.name == "minecraft:villager" && shown {
            let (kind, profession, level) = villager_data(entity);
            let hat = self.villager_hats.biome_shows(false, kind, profession);
            let profession = if baby { 0 } else { profession };
            villager_layer_quads(&self.part_mats.0, 0.02, hat, &mut self.armour_quads);
            mesh.push(
                &self.armour_quads,
                false,
                villager_type_slot(kind),
                VILLAGER_TEX_SIZE,
                brightness,
                pose.hurt,
            );
            if let Some(prof_slot) = villager_profession_slot(profession) {
                villager_layer_quads(&self.part_mats.0, 0.04, true, &mut self.armour_quads);
                mesh.push(
                    &self.armour_quads,
                    false,
                    prof_slot,
                    VILLAGER_TEX_SIZE,
                    brightness,
                    pose.hurt,
                );
            }
            if let Some(level_slot) = villager_level_slot(profession, level) {
                villager_layer_quads(&self.part_mats.0, 0.06, true, &mut self.armour_quads);
                mesh.push(
                    &self.armour_quads,
                    false,
                    level_slot,
                    VILLAGER_TEX_SIZE,
                    brightness,
                    pose.hurt,
                );
            }
        }
        mesh.toggle_worn();
        let hat = (shown && !only_head)
            .then(|| self.hat_on(world, entity, name))
            .flatten();
        // Armour and worn heads never take the red hurt flash (measured,
        // `1.21.11-shots-flash3` and `flash4`).
        for piece in ArmourPiece::ALL {
            if hats::off(piece, &hat) {
                continue;
            }
            let Some(stack) = entity
                .equipment
                .get(&armour::equipment_slot(piece))
                .filter(|stack| !stack.is_empty())
            else {
                continue;
            };
            let item = world.item_name(stack.item_id);
            let asset = item.and_then(|item| armour::asset_of(item, stack, piece));
            if let Some(armour::Asset::Custom(id)) = asset {
                let mats = &self.part_mats.0;
                let glint = crate::v774_hud::glints(stack, &world.registries);
                let layers = self.custom_armour.layers(id, piece);
                for (over, layer) in (0u8..=u8::MAX).zip(layers) {
                    let (Some(cell), Some(tint)) =
                        (self.trims.cell(layer.look()), layer.tint(stack))
                    else {
                        continue;
                    };
                    model.armour_quads(mats, piece, 0.0, &mut self.armour_quads);
                    armour::lay_over(&mut self.armour_quads, over, Some(viewer));
                    let quads = &self.armour_quads;
                    mesh.push_tinted(quads, false, cell, ARMOUR_TEX_SIZE, brightness, false, tint);
                    if glint {
                        mesh.push_armour_glint(quads, glint_slot());
                    }
                }
                // An asset that no pack has shows nothing, no trim either.
                let trim = trims::trim_of(stack, &world.registries, id, piece.leggings_layer())
                    .filter(|_| !layers.is_empty());
                if let Some(cell) = trim.and_then(|look| self.trims.cell(look)) {
                    let over = u8::try_from(layers.len()).unwrap_or(u8::MAX).max(2);
                    model.armour_quads(mats, piece, 0.0, &mut self.armour_quads);
                    armour::lay_over(&mut self.armour_quads, over, Some(viewer));
                    let quads = &self.armour_quads;
                    mesh.push(quads, false, cell, ARMOUR_TEX_SIZE, brightness, false);
                    if glint {
                        mesh.push_armour_glint(quads, glint_slot());
                    }
                }
                continue;
            }
            let Some(worn) = world
                .item_name(stack.item_id)
                .and_then(|item| armour::worn(item, stack, piece))
            else {
                continue;
            };
            let mats = &self.part_mats.0;
            if !model.armour_quads(mats, piece, 0.0, &mut self.armour_quads) {
                break;
            }
            let quads = &self.armour_quads;
            mesh.push_tinted(
                quads,
                false,
                worn.cell,
                ARMOUR_TEX_SIZE,
                brightness,
                false,
                worn.tint,
            );
            let glint = crate::v774_hud::glints(stack, &world.registries);
            if glint {
                mesh.push_armour_glint(&self.armour_quads, glint_slot());
            }
            let trim = trims::trim_of(stack, &world.registries, worn.asset, piece.leggings_layer());
            let layers = [worn.overlay, trim.and_then(|look| self.trims.cell(look))];
            for (layer, cell) in (1u8..).zip(layers) {
                let Some(cell) = cell else {
                    continue;
                };
                model.armour_quads(&self.part_mats.0, piece, 0.0, &mut self.armour_quads);
                armour::lay_over(&mut self.armour_quads, layer, Some(viewer));
                mesh.push(
                    &self.armour_quads,
                    false,
                    cell,
                    ARMOUR_TEX_SIZE,
                    brightness,
                    false,
                );
                if glint {
                    mesh.push_armour_glint(&self.armour_quads, glint_slot());
                }
            }
        }
        let on_head = entity.equipment.get(&worn_head::HEAD);
        if let (Some(stack), Some(part)) =
            (on_head.filter(|s| !s.is_empty()), model.part_index("head"))
        {
            let head = self.part_mats.0[part];
            self.draw_worn_head(world, entity.uuid, stack, head, brightness, mesh);
        }
        if let Some(hat) = &hat {
            self.draw_hat(hat, model, Mat4::IDENTITY, brightness, viewer, mesh);
        }
        if humanoid {
            self.draw_stuck(entity, model, viewer, brightness, mesh);
        }
        if !entity.is_invisible() {
            let shadow = Shadow {
                feet: absolute,
                radius: shadow_radius(name, baby, slime_size)
                    * if grows_shadow(name) {
                        self.attribute_scale(entity)
                    } else {
                        1.0
                    },
                strength: 1.0,
                // The skin of a slime hides what is behind it.
                covered: model.name == "minecraft:slime",
                moved: DVec3::ZERO,
            };
            push_shadow(
                shadow,
                camera,
                &Ground {
                    blocks: scene.water.as_ref(),
                    lost: self.sky_lost,
                },
                &mut self.shadow_boxes,
                mesh,
            );
        }
        if burning {
            self.push_flames(name, entity, position, camera, mesh);
        }
        if matches!(name, "minecraft:villager" | "minecraft:witch") {
            let potion = name == "minecraft:witch" && holders::is_drunk(hands[0]);
            let part = model.part_index(if potion { "nose" } else { "arms" });
            if let Some(part) = part.map(|part| self.part_mats.0[part]) {
                let place = if potion {
                    holders::under_nose(part)
                } else {
                    holders::crossed_arms(part)
                };
                let hold = holders::Hold::Ground(place);
                self.draw_hold(world, entity, MAIN_HAND, hold, false, brightness, mesh);
            }
            hands = [None; 2];
        }
        if let (Some(state), Some(body)) = (carried_block, model.part_index("body")) {
            let matrix = mako_render::v774::mob_models::carried_block(self.part_mats.0[body]);
            if !self.draw_skull_state(state, matrix, entity.uuid, brightness, mesh) {
                // Only the fronts of its sides (`1.21.11-shots-carried/ender_flowers`, oracle run
                // 52306416297).
                self.dropped
                    .draw_displayed_state(state, matrix, brightness, mesh);
            }
        }
        for (item, used) in hands.iter_mut().zip(used) {
            // Its texture may still be on the way.
            if let Some(used) = used.filter(|used| self.dropped.has(used)) {
                *item = Some(used);
            }
        }
        // On a slim arm an item sits half a pixel further in (`1.21.11-mob-items/15_players`, oracle
        // run 52146212719).
        let inward = if slim && humanoid { 0.5 / 16.0 } else { 0.0 };
        for (item, hand, left) in [
            (hands[0], MAIN_HAND, left_main),
            (hands[1], OFF_HAND, !left_main),
        ] {
            // A spyglass in use leaves the fist and sits at the eye on that side.
            if spyglass[usize::from(left)]
                && let (Some(item), Some(head)) = (item, model.part_index("head"))
            {
                let aside = if left { EYE_ASIDE } else { -EYE_ASIDE };
                let matrix = self.part_mats.0[head];
                self.dropped
                    .draw_worn(item, matrix, aside, brightness, mesh);
                continue;
            }
            let arm = if left { "left_arm" } else { "right_arm" };
            if let (Some(item), Some(part)) = (item, model.part_index(arm)) {
                let mut matrix = self.part_mats.0[part];
                // A skeleton's thin arm has the item in its middle, a model pixel further in than
                // the fist of a wider arm (`1.21.11-model-pose-piglin`, `arms_left`).
                if matches!(model.parts[part].anim, PartAnim::SkeletonArm { .. }) {
                    let inward = if left { -1.0 } else { 1.0 };
                    matrix *= Mat4::from_translation(Vec3::X * (inward / 16.0));
                }
                matrix *= Mat4::from_translation(Vec3::X * if left { -inward } else { inward });
                if name == "minecraft:vex" {
                    matrix = holders::vex_fist(matrix, left);
                }
                if humanoid || mob_spear.is_some() {
                    let stab = (mob_pose.stabs && mob_pose.swing_off_hand == left)
                        .then_some(mob_pose.swing.min(1.0));
                    let using = using::spear_in_use(world, entity, hand, pose.using);
                    matrix *= grip(using, stab, left);
                }
                if let Some(kind) = self.dropped.skull(item) {
                    if let Some(placed) = self.dropped.skull_held(item, matrix, left) {
                        let stack = entity.equipment.get(&hand);
                        self.draw_skull_item(kind, placed, entity.uuid, stack, brightness, mesh);
                    }
                } else {
                    let glint = entity
                        .equipment
                        .get(&hand)
                        .is_some_and(|stack| crate::v774_hud::glints(stack, &world.registries));
                    self.dropped
                        .draw_held(item, matrix, left, brightness, glint, mesh);
                }
            }
        }
        mesh.toggle_worn();
    }
}

fn scale_of(attribute: Option<i32>, entity: &mako_world_v774::Entity) -> f32 {
    attribute
        .and_then(|id| entity.attributes.get(&id))
        .map_or(1.0, |scale| {
            mako_physics_v774::attribute_value("scale", scale) as f32
        })
}

fn reach_of(
    range: DrawRange,
    attribute: Option<i32>,
    world: &World,
    entity: &mako_world_v774::Entity,
    name: &str,
) -> f64 {
    let scale = f64::from(scale_of(attribute, entity));
    let mean = if mako_physics_v774::pose::is_posed_player(name) {
        let size = mako_physics_v774::pose::remote_dimensions(entity, 1.0);
        f64::from(size.width * 2.0 + size.height) / 3.0
    } else if name == "minecraft:painting" {
        let ((width, height), _) = painting(&world.registries, entity);
        (f64::from(width + height) + 1.0 / 16.0) / 3.0
    } else {
        let size = entity_size(name).map_or(0.0, |s| s.width * 2.0 + s.height);
        let grown = if baby_metadata(name, entity) {
            mako_world_v774::sizes::baby_hitbox_scale(name)
        } else {
            grown_factor(name, entity)
        };
        f64::from(size * grown) / 3.0
    };
    range.of(name, mean * scale)
}

fn draws_nothing(
    world: &World,
    entity: &mako_world_v774::Entity,
    name: &str,
    scene: &EntityScene<'_>,
) -> bool {
    let own = entity.id == scene.local_id;
    name == "minecraft:armor_stand"
        && !entity.is_glowing()
        && !scene.viewer.highlights
        && entity.equipment.values().all(Slot::is_empty)
        && visibility::body_of(world, entity, name, scene.viewer, own) == Body::Hidden
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::entities::LpVec3;
    use mako_protocol::v774::entities::clientbound::SpawnEntity;

    use mako_protocol::v774::slot::Slot;

    use super::*;

    fn spawn(id: i32, uuid: u128, kind: i32, x: f64, y: f64, z: f64) -> SpawnEntity {
        SpawnEntity {
            entity_id: id,
            uuid,
            kind,
            position: [x, y, z],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        }
    }

    #[test]
    fn a_downloaded_cape_keeps_its_clear_texels_for_the_wings() {
        let texels = (0..64 * 32).flat_map(|i| [1, 2, 3, if i % 2 == 0 { 0 } else { 255 }]);
        let cape = Image {
            width: 64,
            height: 32,
            rgba: texels.collect(),
        };
        let cell = cape_cell(&cape);
        assert_eq!((cell.width, cell.height), (64, 64));
        assert_eq!(cell.rgba[..cape.rgba.len()], cape.rgba);
        assert!(cell.rgba[cape.rgba.len()..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn a_cape_swings_back_when_walking_and_stays_down_when_rising() {
        let degrees = |lag, yaw| cape_swing(lag, yaw, 0.0).map(f32::to_degrees);
        // South is yaw 0: ahead of the point along +Z swings it back.
        assert!((degrees([0.0, 0.0, 1.0], 0.0)[0] - 50.0).abs() < 1e-3);
        assert!((degrees([-1.0, 0.0, 0.0], 90.0)[0] - 50.0).abs() < 1e-3);
        assert_eq!(degrees([0.0, 0.0, -1.0], 0.0)[0], 0.0);
        assert!((degrees([0.0, 3.0, 0.0], 0.0)[0] + 6.0).abs() < 1e-3);
        assert!((degrees([0.0, -1.0, 0.0], 0.0)[0] - 10.0).abs() < 1e-3);
        // Fast enough it lies at 75 degrees, and it never goes further aside than 10.
        assert!((degrees([0.0, 0.0, 9.0], 0.0)[0] - 75.0).abs() < 1e-3);
        assert!((degrees([-3.0, 0.0, 0.0], 0.0)[1] - 10.0).abs() < 1e-3);
    }

    /// Nine mannequins moved in all directions for 20 ticks (`1.21.11-model-cape/02_cape`, oracle run
    /// 52167150875): our motion gets their recorded places, and the cape must turn like theirs.
    #[test]
    fn capes_trail_like_the_recorded_ones() {
        let trace: serde_json::Value = serde_json::from_str(include_str!(
            "../../../mako-difftest/traces/1.21.11-model-cape/moves.json"
        ))
        .unwrap();
        let mut wearers = std::collections::BTreeMap::<i64, Vec<[f64; 8]>>::new();
        let ticks = trace["ticks"].as_array().unwrap().iter();
        for frame in ticks.flat_map(|tick| tick["models"].as_array().into_iter().flatten()) {
            let state = &frame["state"];
            if state["capeLean"].is_f64() {
                let keys = [
                    "ageInTicks",
                    "x",
                    "y",
                    "z",
                    "bodyRot",
                    "capeLean",
                    "capeLean2",
                    "capeFlap",
                ];
                let values = keys.map(|key| state[key].as_f64().unwrap());
                wearers
                    .entry(frame["id"].as_i64().unwrap())
                    .or_default()
                    .push(values);
            }
        }
        assert_eq!(wearers.len(), 9);
        for frames in wearers.values() {
            let mut at = [frames[0][1], frames[0][2], frames[0][3]];
            let mut store = EntityStore::new();
            store.spawn(&spawn(7, 1, 0, at[0], at[1], at[2]));
            let mut motions = Motions::default();
            motions.track_rules(&store, |_| MotionRules {
                exact: true,
                ..motion_rules("minecraft:mannequin")
            });
            let mut compared = 0;
            for start in 1..34 {
                let start = f64::from(start);
                let inside = |f: &&[f64; 8]| f[0] >= start && f[0] < start + 1.0;
                // The place at the end of the tick, from the straight line its frames lie on. They
                // move from tick 23 on.
                if let Some(last) = frames.iter().rfind(inside) {
                    let first = frames.iter().find(inside).unwrap();
                    let whole = if last[0] - first[0] > 0.4 {
                        [first[0], first[1], first[2], first[3]]
                    } else {
                        [start, at[0], at[1], at[2]]
                    };
                    let share = (start + 1.0 - whole[0]) / (last[0] - whole[0]).max(0.25);
                    at = [1, 2, 3].map(|i| whole[i] + (last[i] - whole[i]) * share);
                } else {
                    assert!(start < 23.0, "no frame in tick {start}");
                }
                store.get_mut(7).unwrap().position = at;
                motions.advance(0.05, &store);
                for frame in frames.iter().filter(inside) {
                    let pose = motions.get(7).unwrap().sample((frame[0] - start) as f32);
                    let ours = cape_swing(pose.cape_lag, frame[4] as f32, 0.0).map(f32::to_degrees);
                    let real = [frame[5] / 2.0 + frame[7], -frame[6] / 2.0];
                    for (ours, real) in ours.into_iter().zip(real) {
                        assert!(
                            (f64::from(ours) - real).abs() < 0.6,
                            "{frame:?}: {ours}, {real}"
                        );
                    }
                    compared += 1;
                }
            }
            assert!(compared > 30, "{compared}");
        }
    }

    /// The share of a shadow left at the light levels of a room with one lamp, and in the open at noon
    /// and at night (`1.21.11-shots-shadow-light`, oracle run 52183757237).
    #[test]
    fn a_shadow_fades_with_the_light() {
        for (level, left) in [
            (15, 0.985),
            (14, 0.75),
            (13, 0.604),
            (12, 0.485),
            (10, 0.31),
            (8, 0.21),
            (6, 0.13),
            (4, 0.073),
            (3, 0.0),
            (0, 0.0),
        ] {
            let ours = shadow_light(level);
            assert!((ours - left).abs() < 0.03, "{level}: {ours}");
        }
        // At night the sky is worth 4 levels, a lamp keeps its own.
        let world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let ground = |lost| Ground { blocks: None, lost };
        assert_eq!(ground(0).light(&world, [0, 64, 0]), 1.0);
        assert_eq!(ground(11).light(&world, [0, 64, 0]), shadow_light(4));
    }

    /// Armour of a pack's own shows its trim over its layers, like the game's own
    /// (`1.21.11-pack-armour`).
    #[test]
    fn a_trim_shows_on_the_armour_of_a_pack() {
        use mako_protocol::v774::hud::SoundHolder;
        use mako_protocol::v774::slot::{ArmorTrim, Equippable, RegistryHolder};
        let registries = [
            registry("entity_type", &["zombie"]),
            registry("item", &["air", "stick"]),
            registry("trim_material", &["quartz"]),
            registry("trim_pattern", &["sentry"]),
        ];
        let quads = |asset: &str, trimmed: bool| {
            let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
            world.registries =
                mako_world_v774::RegistryLookups::from_registries(&registries, &[]).unwrap();
            world.entities.spawn(&spawn(1, 10, 0, 4.0, 64.0, 0.0));
            let mut stack = Slot {
                count: 1,
                item_id: 1,
                ..Slot::default()
            };
            stack
                .added
                .push(DataComponent::Equippable(Box::new(Equippable {
                    slot: 3,
                    sound: SoundHolder::Registry(0),
                    model: Some(asset.to_string()),
                    camera_overlay: None,
                    allowed_entities: None,
                    dispensable: true,
                    swappable: true,
                    damageable: true,
                    equip_on_interact: false,
                    shearable: false,
                    shearing_sound: SoundHolder::Registry(0),
                })));
            if trimmed {
                stack.added.push(DataComponent::Trim(Box::new(ArmorTrim {
                    material: RegistryHolder::Registry(0),
                    pattern: RegistryHolder::Registry(0),
                })));
            }
            let zombie = world.entities.get_mut(1).unwrap();
            zombie
                .equipment
                .insert(armour::equipment_slot(ArmourPiece::Chest), stack);
            let picture = mako_assets::encode_png(&Image {
                width: 64,
                height: 32,
                rgba: vec![255; 64 * 32 * 4],
            })
            .unwrap();
            let mut client = EntitiesV774Client::default();
            client.prepare_trims(&world, [0.0, 64.0, 0.0], 32.0, &mut |path| {
                if path == "assets/gems/equipment/ruby.json" {
                    let layers = br#"{"layers": {"humanoid": [{"texture": "gems:ruby"}]}}"#;
                    return Some(layers.to_vec());
                }
                path.ends_with(".png").then(|| picture.clone())
            });
            let mut mesh = EntityMeshV774::default();
            let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
            let scene = EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 2,
                viewer: Viewer::default(),
                render_distance: 8,
                water: None,
            };
            client.fill(&scene, &mut mesh);
            mesh.quad_count()
        };
        let own = quads("minecraft:diamond", true) - quads("minecraft:diamond", false);
        assert!(own > 0);
        let pack = quads("gems:ruby", true) - quads("gems:ruby", false);
        assert_eq!(pack, own);
        assert_eq!(quads("gems:none", true), quads("gems:none", false));
    }

    /// A camel, a sniffer and an armadillo, grown up and as babies, walk in circles
    /// (`1.21.11-model-animals/06_walks`, oracle run 52182148409): our motion gets their recorded places,
    /// and their legs must swing as much and as far.
    #[test]
    fn legs_walk_as_far_as_the_recorded_ones() {
        let trace: serde_json::Value = serde_json::from_str(include_str!(
            "../../../mako-difftest/traces/1.21.11-model-animals/06_walks.json"
        ))
        .unwrap();
        let mut walkers = std::collections::BTreeMap::<i64, (String, bool, Vec<[f64; 5]>)>::new();
        let ticks = trace["ticks"].as_array().unwrap().iter();
        for frame in ticks.flat_map(|tick| tick["models"].as_array().into_iter().flatten()) {
            let (kind, state) = (frame["type"].as_str().unwrap(), &frame["state"]);
            if kind == "minecraft:player" {
                continue;
            }
            let keys = [
                "ageInTicks",
                "x",
                "z",
                "walkAnimationSpeed",
                "walkAnimationPos",
            ];
            let baby = state["isBaby"].as_bool().unwrap();
            let walker = walkers.entry(frame["id"].as_i64().unwrap());
            let (.., frames) = walker.or_insert((kind.to_string(), baby, Vec::new()));
            frames.push(keys.map(|key| state[key].as_f64().unwrap()));
        }
        assert_eq!(walkers.len(), 6);
        for (kind, baby, frames) in walkers.values() {
            let mut at = [frames[0][1], frames[0][2]];
            let mut store = EntityStore::new();
            store.spawn(&spawn(7, 1, 0, at[0], 64.0, at[1]));
            let mut motions = Motions::default();
            motions.track_rules(&store, |_| MotionRules {
                exact: true,
                ..motion_rules(kind)
            });
            let mut compared = 0;
            for start in 1..60 {
                let start = f64::from(start);
                let inside = |f: &&[f64; 5]| f[0] >= start && f[0] < start + 1.0;
                // The place at the end of the tick, from the straight line its frames lie on.
                if let Some(last) = frames.iter().rfind(inside) {
                    let first = frames.iter().find(inside).unwrap();
                    let whole = if last[0] - first[0] > 0.4 {
                        [first[0], first[1], first[2]]
                    } else {
                        [start, at[0], at[1]]
                    };
                    let share = (start + 1.0 - whole[0]) / (last[0] - whole[0]).max(0.2);
                    at = [1, 2].map(|i| whole[i] + (last[i] - whole[i]) * share);
                }
                store.get_mut(7).unwrap().position = [at[0], 64.0, at[1]];
                motions.advance(0.05, &store);
                for frame in frames.iter().filter(inside) {
                    let pose = motions.get(7).unwrap().sample((frame[0] - start) as f32);
                    let swing = f64::from(pose.limb_amount) - frame[3];
                    let steps = f64::from(pose.steps(*baby)) - frame[4];
                    assert!(
                        swing.abs() < 0.001 && steps.abs() < 0.01,
                        "{kind} {baby} {frame:?}: {swing}, {steps}"
                    );
                    compared += 1;
                }
            }
            assert!(compared > 90, "{compared}");
        }
    }

    /// Where the texture of the charge stood in the recorded pictures, in texels, and the age that its
    /// even way down gives.
    #[test]
    fn the_charge_of_a_wither_moves_like_the_recorded_one() {
        for (across, down) in [
            (42.0, 15.5),
            (10.5, 24.5),
            (30.5, 33.75),
            (3.0, 60.5),
            (1.5, 96.5),
            (46.25, 123.25),
            (61.5, 150.5),
            (9.5, 176.25),
            (50.5, 230.75),
        ] {
            let [x, y] = wither_charge_shift(down / 0.64).map(|shift| shift * 64.0);
            let off = (x - across + 32.0).rem_euclid(64.0) - 32.0;
            assert!(off.abs() < 1.0, "{across} {down}: {x}");
            assert!((y - down.rem_euclid(64.0)).abs() < 0.01, "{down}: {y}");
        }
    }

    /// The recorded scales of phantoms of these sizes.
    #[test]
    fn a_phantom_grows_with_its_size() {
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.entities.spawn(&spawn(1, 10, 0, 0.0, 64.0, 0.0));
        let entity = world.entities.get_mut(1).unwrap();
        for (size, scale) in [
            (0, 1.0),
            (1, 1.15),
            (4, 1.6),
            (8, 2.2),
            (16, 3.4),
            (40, 7.0),
        ] {
            entity.metadata.insert(16, EntityDataValue::Int(size));
            let ours = grown_factor("minecraft:phantom", entity);
            assert!((ours - scale).abs() < 1e-4, "{size}");
        }
        assert!(grows_shadow("minecraft:phantom") && !grows_shadow("minecraft:slime"));
    }

    /// Large ones reach into the view from beside it, and show from farther away than small ones.
    #[test]
    fn a_large_one_shows_at_the_edge_of_the_view_and_from_far_away() {
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.entities.spawn(&spawn(1, 10, 0, 0.0, 64.0, 0.0));
        let client = EntitiesV774Client::default();
        let range = DrawRange::new(12, 1.0);
        let camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        let sight = camera.relative_view_proj_reaching(1.0, Mat4::IDENTITY, 100.0);
        let frustum = Frustum::from_view_proj(&sight);
        // The feet are this far to the side of what is seen 10 blocks ahead.
        let ahead = camera.forward() * 10.0;
        let side = ahead.cross(Vec3::Y).normalize();
        let edge = (0..400)
            .map(|step| step as f32 * 0.1)
            .find(|&out| {
                let at = ahead + side * out;
                !frustum.intersects_aabb(at, at)
            })
            .unwrap();
        for (name, size, wide) in [
            ("minecraft:phantom", 16, 3.4 * 1.35),
            ("minecraft:slime", 12, 12.0 * 0.26),
            ("minecraft:magma_cube", 12, 12.0 * 0.26),
        ] {
            let extent = Extent::of(name, range);
            let at = ahead + side * (edge + wide);
            let entity = world.entities.get_mut(1).unwrap();
            entity.metadata.insert(16, EntityDataValue::Int(1));
            let small = client.draw_reach(&world, world.entities.get(1).unwrap(), name);
            assert!(!extent.in_view(at, 1.0, &frustum), "{name}");
            let entity = world.entities.get_mut(1).unwrap();
            entity.metadata.insert(16, EntityDataValue::Int(size));
            let entity = world.entities.get(1).unwrap();
            assert!(
                extent.in_view(at, grown_factor(name, entity), &frustum),
                "{name}"
            );
            let reach = client.draw_reach(&world, entity, name);
            if name == "minecraft:phantom" {
                // It has no end at any size.
                assert_eq!((small, reach), (f64::INFINITY, f64::INFINITY));
            } else {
                assert!(reach > small, "{name}");
                assert_eq!(extent.reach, None, "{name}");
            }
        }
    }

    #[test]
    fn a_piglin_admires_only_the_gold_it_likes() {
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world
            .registries
            .set_tag("minecraft:item", "minecraft:piglin_loved", &[7]);
        world.entities.spawn(&spawn(1, 10, 1, 0.0, 0.0, 0.0));
        let mut hold = |hand, item_id| {
            let piglin = world.entities.get_mut(1).unwrap();
            piglin.equipment.clear();
            let stack = Slot {
                item_id,
                count: 1,
                ..Slot::empty()
            };
            piglin.equipment.insert(hand, stack);
            admires(&world, world.entities.get(1).unwrap())
        };
        assert!(hold(OFF_HAND, 7));
        assert!(!hold(OFF_HAND, 8));
        assert!(!hold(MAIN_HAND, 7));
    }

    #[test]
    fn a_shadow_darkens_with_strength_and_fades_with_height_and_distance() {
        let alpha = |strength, height| shadow_alpha(shadow_weight(strength, 40.0), height);
        assert!((alpha(1.0, 0.6) - 0.27).abs() < 0.02);
        assert!(alpha(0.4, 0.6) < 0.03);
        assert_eq!(alpha(5.0, 0.6), 1.0);
        assert_eq!(alpha(1.0, 2.0), 0.0);
        assert!(shadow_weight(1.0, 256.0) <= 0.0);
    }

    /// Read off the pictures of `item_shadow_heights` and `item_shadow_far` (oracle run 52339557176):
    /// where a dropped stick or stone lies, its height over the ground and how dark the middle of its
    /// shadow is, seen from (0.5, 5.62, -1.5).
    #[test]
    fn the_shadow_of_an_item_is_as_dark_as_the_real_one() {
        let real = [
            (-3.5, 0.0, 4.5, 0.286),
            (-2.5, 0.25, 4.5, 0.242),
            (-1.5, 0.5, 4.5, 0.186),
            (-0.5, 0.75, 4.5, 0.125),
            (0.5, 1.0, 4.5, 0.068),
            (1.5, 1.25, 4.5, -0.005),
            (-3.0, 0.0, 8.5, 0.205),
            (-2.0, 0.5, 8.5, 0.094),
            (-1.0, 1.0, 8.5, 0.003),
            (-2.0, 0.0, 3.5, 0.323),
            (0.0, 0.0, 7.5, 0.248),
            (3.4, 0.0, 8.5, 0.208),
            (3.5, 0.0, 10.5, 0.146),
        ];
        for (x, height, z, dark) in real {
            let feet = Vec3::new(x, 4.0 + height, z);
            let distance_squared = feet.distance_squared(Vec3::new(0.5, 5.62, -1.5));
            let weight = shadow_weight(dropped::SHADOW_STRENGTH, distance_squared);
            let ours = shadow_alpha(weight, height);
            assert!((ours - dark).abs() < 0.015, "{x} {height} {z}: {ours}");
        }
    }

    #[test]
    fn an_orb_casts_a_shadow() {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.registries = mako_world_v774::RegistryLookups::from_registries(
            &[Registry {
                id: "minecraft:entity_type".into(),
                entries: vec![RegistryEntry {
                    id: "minecraft:experience_orb".into(),
                    data: None,
                }],
            }],
            &[],
        )
        .expect("valid registry");
        world.entities.spawn(&spawn(7, 70, 0, 2.0, 64.0, 0.0));
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let scene = EntityScene {
            world: &world,
            camera: &camera,
            aspect: 16.0 / 9.0,
            dt: 0.05,
            local_id: 99,
            viewer: Viewer::default(),
            render_distance: 8,
            water: None,
        };
        let mut mesh = EntityMeshV774::default();
        EntitiesV774Client::default().fill(&scene, &mut mesh);
        assert_eq!(mesh.quad_count(), 2, "the orb and its shadow");
    }

    /// Ground of `block` up to y 3 under seven by seven chunks, dark inside when no light gets into it.
    fn shadow_ground(block: u16, dark: bool) -> (World, mako_world_v774::BlockRegistry) {
        use mako_world_v774::{Column, LightSection, Section};
        let report = br#"{"minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:barrier": {"states": [{"id": 2, "default": true}]},
            "minecraft:glass": {"states": [{"id": 3, "default": true}]}}"#;
        let registry = mako_world_v774::BlockRegistry::from_blocks_report(report).unwrap();
        let dimension = mako_world_v774::Dimension::OVERWORLD;
        let mut world = World::new(dimension);
        let (surface, layer) = dimension.light_section_index(3).unwrap();
        let mut bytes = [0xff; 2048];
        bytes[..(layer + 1) * 128].fill(0);
        let sky: Vec<LightSection> = (0..dimension.sections() + 2)
            .map(|section| match section.cmp(&surface) {
                std::cmp::Ordering::Less if dark => LightSection::Uniform(0),
                std::cmp::Ordering::Equal if dark => LightSection::from_bytes(&bytes).unwrap(),
                _ => LightSection::Uniform(15),
            })
            .collect();
        for x in -3..=3 {
            for z in -3..=3 {
                world.insert_column(
                    x,
                    z,
                    Column {
                        sections: vec![Section::Uniform(0); dimension.sections()],
                        biomes: Vec::new(),
                        sky_light: sky.clone(),
                        block_light: vec![LightSection::Uniform(0); dimension.sections() + 2],
                        block_entities: Default::default(),
                    },
                );
            }
        }
        for x in -48..64 {
            for z in -48..64 {
                for y in -16..=3 {
                    world.set_block(x, y, z, block.into());
                }
            }
        }
        (world, registry)
    }

    /// How many blocks a shadow at `feet` looks at, and how many parts it has.
    fn shadow_cost(block: u16, dark: bool, shadow: Shadow) -> (usize, usize) {
        let (world, registry) = shadow_ground(block, dark);
        let table = mako_physics_v774::BlockPhysicsTable::new(&registry);
        let ground = Ground {
            blocks: Some(
                &mako_physics_v774::WorldCollider::new(&world, &registry).with_table(&table),
            ),
            lost: 0,
        };
        let camera = Camera::new(Vec3::new(8.0, 9.0, 8.0), 0.0, 0.0);
        let mut mesh = EntityMeshV774::default();
        let looked_at = push_shadow(shadow, &camera, &ground, &mut Vec::new(), &mut mesh);
        (looked_at, mesh.quad_count())
    }

    /// The largest shadow a server can ask for, on stone, on glass all the way down and in the air.
    #[test]
    fn a_shadow_looks_at_few_blocks() {
        let widest = |height: f64| Shadow {
            feet: DVec3::new(8.5, 4.0 + height, 8.5),
            radius: f32::MAX,
            strength: f32::MAX,
            covered: false,
            moved: DVec3::ZERO,
        };
        let columns = 65 * 65;
        assert_eq!(shadow_cost(1, true, widest(0.0)), (columns, columns));
        assert!(shadow_cost(3, false, widest(0.0)).0 <= MAX_SHADOW_BLOCKS);
        assert!(shadow_cost(1, true, widest(30.0)).0 <= MAX_SHADOW_BLOCKS);
        // A mob's reaches the floor from a jump, and stops there.
        let mob = |height: f64| Shadow {
            feet: DVec3::new(8.5, 4.0 + height, 8.5),
            radius: 0.5,
            strength: 1.0,
            covered: false,
            moved: DVec3::ZERO,
        };
        assert_eq!(shadow_cost(1, true, mob(0.0)), (1, 1));
        assert_eq!(shadow_cost(1, true, mob(1.2)), (2, 1));
    }

    /// The heights in the recorded pictures at which a shadow was still on the floor, and the next at which
    /// it was gone; 0.45 is from `1.21.11-shots-shadow/shadow_height`.
    #[test]
    fn a_shadow_reaches_as_far_down_as_to_its_side() {
        for (radius, strength, there, gone) in [
            (0.25, 1.0, 1.2, 1.4),
            (0.25, 4.0, 1.2, 1.4),
            (0.45, 1.0, 1.0, 1.5),
            (0.75, 4.0, 1.6, 1.8),
        ] {
            let parts = |height: f64| {
                let shadow = Shadow {
                    feet: DVec3::new(8.0, 4.0 + height, 8.0),
                    radius,
                    strength,
                    covered: false,
                    moved: DVec3::ZERO,
                };
                shadow_cost(1, true, shadow).1
            };
            assert!(parts(there) > 0, "{radius} {strength}");
            assert_eq!(parts(gone), 0, "{radius} {strength}");
        }
    }

    /// Over a floor of stone: a barrier lets the shadow fall through, glass takes one and lets another
    /// through (`1.21.11-shots-shadow/shadow_blocks`, oracle run 52188320839).
    #[test]
    fn a_shadow_falls_on_every_full_block_that_one_sees() {
        let report = br#"{"minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:barrier": {"states": [{"id": 2, "default": true}]},
            "minecraft:glass": {"states": [{"id": 3, "default": true}]}}"#;
        let registry = mako_world_v774::BlockRegistry::from_blocks_report(report).unwrap();
        let table = mako_physics_v774::BlockPhysicsTable::new(&registry);
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let dimension = mako_world_v774::Dimension::OVERWORLD;
        world.insert_column(
            0,
            0,
            mako_world_v774::Column {
                sections: vec![mako_world_v774::Section::Uniform(0); dimension.sections()],
                biomes: Vec::new(),
                sky_light: Vec::new(),
                block_light: Vec::new(),
                block_entities: Default::default(),
            },
        );
        for (x, block) in [(1, 0), (3, 2), (5, 3)] {
            world.set_block(x, 3, 5, 1);
            world.set_block(x, 4, 5, block);
        }
        let blocks = mako_physics_v774::WorldCollider::new(&world, &registry).with_table(&table);
        let camera = Camera::new(Vec3::new(3.0, 7.0, 2.0), 0.0, 0.0);
        let parts = |x: f64| {
            let mut mesh = EntityMeshV774::default();
            let shadow = Shadow {
                feet: DVec3::new(x + 0.5, 5.0, 5.5),
                radius: 0.4,
                strength: 1.0,
                covered: false,
                moved: DVec3::ZERO,
            };
            let ground = Ground {
                blocks: Some(&blocks),
                lost: 0,
            };
            push_shadow(shadow, &camera, &ground, &mut Vec::new(), &mut mesh);
            mesh.quad_count()
        };
        assert_eq!([1.0, 3.0, 5.0].map(parts), [1, 1, 2]);
    }

    /// The flags of `1.21.11-particles-others`: 8 sprinting, 2 sneaking, 32 invisible.
    #[test]
    fn a_sprinter_kicks_up_dust_even_when_invisible_but_not_in_a_liquid() {
        let report = br#"{"minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:water": {"properties": {"level": ["0"]},
                "states": [{"id": 1, "default": true, "properties": {"level": "0"}}]},
            "minecraft:lava": {"properties": {"level": ["0"]},
                "states": [{"id": 2, "default": true, "properties": {"level": "0"}}]}}"#;
        let registry = mako_world_v774::BlockRegistry::from_blocks_report(report).unwrap();
        let dimension = mako_world_v774::Dimension::OVERWORLD;
        let mut world = mako_world_v774::World::new(dimension);
        world.insert_column(
            0,
            0,
            mako_world_v774::Column {
                sections: vec![
                    mako_world_v774::Section::Uniform(mako_world_v774::AIR);
                    dimension.sections()
                ],
                biomes: vec![mako_world_v774::BiomeSection::Uniform(0); dimension.sections()],
                sky_light: vec![mako_world_v774::LightSection::Absent; dimension.light_sections()],
                block_light: vec![
                    mako_world_v774::LightSection::Absent;
                    dimension.light_sections()
                ],
                block_entities: Default::default(),
            },
        );
        world.set_block(1, 4, 0, 1);
        world.set_block(2, 4, 0, 2);
        world.entities.spawn(&spawn(5, 1, 0, 0.5, 4.0, 0.5));
        let mut entity = world.entities.get(5).unwrap().clone();
        let blocks = mako_physics_v774::WorldCollider::new(&world, &registry);
        let mut dust = |flags: i8, x: f64| {
            entity.metadata.insert(0, EntityDataValue::Byte(flags));
            kicks_up_dust(&entity, [x, 4.0, 0.5], &blocks)
        };
        assert!(dust(8, 0.5));
        assert!(dust(8 + 32, 0.5), "an invisible player");
        assert!(dust(8 + 2, 0.5), "sneaking");
        assert!(!dust(0, 0.5));
        assert!(!dust(32, 0.5));
        assert!(!dust(8, 1.5), "in water");
        assert!(!dust(8, 2.5), "in lava");
        entity.metadata.insert(0, EntityDataValue::Byte(8 + 2));
        let crouched = mako_physics_v774::Pose::Crouching.id();
        entity.metadata.insert(6, EntityDataValue::Pose(crouched));
        assert!(!kicks_up_dust(&entity, [0.5, 4.0, 0.5], &blocks));
    }

    /// Not a test: prints how long the shadows of 200 mobs take.
    #[test]
    #[ignore = "a measurement, run with --release --ignored --nocapture"]
    fn time_the_shadows_of_200_mobs() {
        let (world, registry) = shadow_ground(1, true);
        let table = mako_physics_v774::BlockPhysicsTable::new(&registry);
        let blocks = mako_physics_v774::WorldCollider::new(&world, &registry).with_table(&table);
        let camera = Camera::new(Vec3::new(8.0, 6.0, 8.0), 0.0, 0.0);
        let mut boxes = Vec::new();
        let mut mesh = EntityMeshV774::default();
        let start = std::time::Instant::now();
        for _ in 0..1000 {
            mesh.clear();
            for mob in 0..200 {
                let feet = DVec3::new(2.3 + f64::from(mob % 14), 4.0, 2.6 + f64::from(mob / 14));
                let shadow = Shadow {
                    feet,
                    radius: 0.5,
                    strength: 1.0,
                    covered: false,
                    moved: DVec3::ZERO,
                };
                let ground = Ground {
                    blocks: Some(&blocks),
                    lost: 0,
                };
                push_shadow(shadow, &camera, &ground, &mut boxes, &mut mesh);
            }
        }
        println!("200 shadows: {:?} a frame", start.elapsed() / 1000);
        assert!(mesh.quad_count() >= 200);
        let start = std::time::Instant::now();
        for _ in 0..100 {
            mesh.clear();
            let widest = Shadow {
                feet: DVec3::new(8.5, 4.0, 8.5),
                radius: 32.0,
                strength: 100.0,
                covered: false,
                moved: DVec3::ZERO,
            };
            let ground = Ground {
                blocks: Some(&blocks),
                lost: 0,
            };
            push_shadow(widest, &camera, &ground, &mut boxes, &mut mesh);
        }
        println!("the widest of a display: {:?}", start.elapsed() / 100);
    }

    #[test]
    fn the_own_body_carries_its_pose_and_displayed_skin_parts() {
        let empty = Slot::default();
        let mut client = EntitiesV774Client::default();
        client.set_own(OwnView {
            id: 7,
            uuid: 0,
            shown: true,
            from_within: false,
            feet: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            pose: mako_physics_v774::Pose::FallFlying,
            burning: false,
            dead: false,
            invisible: false,
            glowing: false,
            left_handed: false,
            spinning: false,
            cape_step: 0.0,
            using: None,
            stuck: [0; 2],
            skin_parts: 0x7e,
            equipment: [&empty; 6],
            height: 1.8,
            riders: &[],
        });
        let entity = client.own.store.get(7).unwrap();
        assert_eq!(
            mako_physics_v774::pose::remote_pose(entity),
            mako_physics_v774::Pose::FallFlying
        );
        assert!(!skin_parts::shows_cape("minecraft:player", entity));
    }

    #[test]
    fn the_own_body_lies_for_a_second_and_is_back_with_new_health() {
        let empty = Slot::default();
        let world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        let mut client = EntitiesV774Client::default();
        let mut mesh = EntityMeshV774::default();
        let mut frame = |dead| {
            client.set_own(OwnView {
                id: 7,
                uuid: 0,
                shown: true,
                from_within: false,
                feet: [0.0, 0.0, 3.0],
                yaw: 0.0,
                pitch: 0.0,
                pose: mako_physics_v774::Pose::Standing,
                burning: false,
                dead,
                stuck: [0; 2],
                invisible: false,
                glowing: false,
                left_handed: false,
                spinning: false,
                cape_step: 0.0,
                using: None,
                skin_parts: 0x7e,
                equipment: [&empty; 6],
                height: 1.8,
                riders: &[],
            });
            let scene = EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 7,
                render_distance: 8,
                viewer: Viewer::default(),
                water: None,
            };
            client.fill(&scene, &mut mesh);
            let ticks = client.own.pose().and_then(|pose| pose.dying);
            (ticks.map(|ticks| ticks as i32), mesh.is_empty())
        };
        assert_eq!(frame(false), (None, false));
        for tick in 1..40 {
            assert_eq!(frame(true), (Some(tick), tick >= 20));
        }
        assert_eq!(frame(false), (None, false));
    }

    #[test]
    fn the_own_swimmer_is_level_and_looks_down_when_the_camera_leaves_the_head() {
        let empty = Slot::default();
        let world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        let mut client = EntitiesV774Client::default();
        let mut mesh = EntityMeshV774::default();
        for shown in [false, true] {
            for _ in 0..15 {
                client.set_own(OwnView {
                    id: 7,
                    uuid: 0,
                    shown,
                    from_within: false,
                    feet: [0.0, 0.0, 3.0],
                    yaw: 0.0,
                    pitch: if shown { 30.0 } else { 0.0 },
                    pose: mako_physics_v774::Pose::Swimming,
                    burning: false,
                    dead: false,
                    stuck: [0; 2],
                    invisible: false,
                    glowing: false,
                    left_handed: false,
                    spinning: false,
                    cape_step: 0.0,
                    using: None,
                    skin_parts: 0x7e,
                    equipment: [&empty; 6],
                    height: 0.6,
                    riders: &[],
                });
                let scene = EntityScene {
                    world: &world,
                    camera: &camera,
                    aspect: 16.0 / 9.0,
                    dt: 0.05,
                    local_id: 7,
                    render_distance: 8,
                    viewer: Viewer::default(),
                    water: None,
                };
                client.fill(&scene, &mut mesh);
                assert_eq!(mesh.is_empty(), !shown);
                if shown {
                    break;
                }
            }
        }
        let pose = client.own.pose().unwrap();
        assert_eq!((pose.swim, pose.pitch), (1.0, 30.0), "at once");
    }

    #[test]
    fn the_nearest_maps_come_first() {
        let map = |id: i32, x: f32| FrameMap {
            matrix: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
            id,
            brightness: 1.0,
        };
        let mut maps = [map(1, 40.0), map(2, -3.0), map(3, 9.0), map(4, f32::NAN)];
        nearest_first(&mut maps, Vec3::new(64.0, 64.0, 5.0));
        assert_eq!(maps.map(|map| map.id), [2, 3, 1, 4]);
    }

    /// Two users of a cell overwrite each other's texture: an item frame in view once replaced
    /// the armour textures.
    #[test]
    fn every_user_of_the_sheet_has_cells_of_its_own() {
        use super::super::sheet::Area;
        use super::super::sheet_pool::POOL_CELLS;
        use super::super::{banners, block_things, lids, maps};
        let run = |start: u16, len: usize| (start..start + len as u16).collect::<Vec<u16>>();
        let users = [
            ("fixed", texture_plan().iter().map(|plan| plan.0).collect()),
            (
                "skins",
                (0..SKIN_CELLS).map(EntityTextures::ring_slot).collect(),
            ),
            (
                "items",
                run(dropped::item_ring_start(), item_cells::ITEM_CELLS),
            ),
            (
                "armour",
                run(armour::armour_start(), armour::ARMOUR_CELLS.into()),
            ),
            (
                "arrows",
                projectile_textures().map(|(cell, _)| cell).collect(),
            ),
            ("glint", vec![glint_slot()]),
            ("shadow", vec![shadow_slot()]),
            ("fire", vec![fire_slot(0), fire_slot(1)]),
            (
                "hanging",
                run(hanging::hanging_start(), hanging::CELLS.into()),
            ),
            ("banners", run(banners::banner_start(), banners::RING_SLOTS)),
            ("pool", run(Area::Pool.start(), POOL_CELLS.into())),
            ("maps", (maps::map_start()..maps::maps_end()).collect()),
            ("lids", run(lids::lid_start(), lids::CELLS)),
            (
                "block things",
                run(block_things::start(), block_things::CELLS.into()),
            ),
            ("trims", run(trims::trim_start(), trims::TRIM_SLOTS)),
            ("crystal", vec![end_crystal::crystal_slot(), beam_slot()]),
            (
                "shot objects",
                run(shot_objects::first_cell(), shot_objects::CELLS.into()),
            ),
            (
                "hats",
                run(
                    cosmetics::hat_cells(),
                    mako_render::v774::COSMETIC_CELLS.into(),
                ),
            ),
            (
                "dragon",
                [0, 1, 16, 17].map(|cell| dragon_slot() + cell).to_vec(),
            ),
        ];
        let mut owners = vec![Vec::new(); usize::from(SHEET_SLOTS)];
        for (user, cells) in users {
            for cell in cells {
                owners[usize::from(cell)].push(user);
            }
        }
        let shared: Vec<_> = owners
            .iter()
            .enumerate()
            .filter(|(_, users)| users.len() > 1)
            .collect();
        assert!(shared.is_empty(), "{shared:?}");
    }

    #[test]
    fn texture_plan_covers_models_overlays_alex_and_the_ring() {
        let plan = texture_plan();
        let mut slots: Vec<u16> = plan.iter().map(|(slot, _, _)| *slot).collect();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), plan.len(), "slots must be unique");
        let count = model_count()
            + overlay_count()
            + eyes_count()
            + glow_count()
            + 1
            + VILLAGER_TYPES.len() as u16
            + VILLAGER_PROFESSIONS.len() as u16
            + VILLAGER_LEVELS.len() as u16
            + ZOMBIE_VILLAGER_TYPES.len() as u16
            + ZOMBIE_VILLAGER_PROFESSIONS.len() as u16
            + ZOMBIE_VILLAGER_LEVELS.len() as u16
            + EXTRA_DEFAULT_SKINS as u16;
        assert_eq!(slots.len(), usize::from(count));
        assert!(skin_ring_start() as usize + SKIN_RING_SLOTS <= usize::from(SHEET_SLOTS));
        assert!(skin_ring_start() > alex_slot());
        assert!(plan.iter().any(|(_, path, _)| *path == ALEX_TEXTURE));
    }

    #[test]
    fn default_skins_follow_the_uuid_hash_the_way_the_real_client_does() {
        // Ids and the skins the real 1.21.11 client gave them (oracle run 50471418579).
        let measured = [
            ("03ba29a1-d6bd-32ba-90b2-375e4d65abc9", "slim/efe"),
            ("faa5dca3-c3d4-354b-ae1b-dde9e5a14b3b", "slim/makena"),
            ("15e4f325-c748-36a3-8c9a-e454e9162eca", "wide/ari"),
            ("40f5db53-a47a-33ee-b1f6-db0e20deded4", "wide/steve"),
            ("4b94bf2e-50a0-3844-9e30-ef8ab8d7544b", "slim/noor"),
        ];
        for (id, skin) in measured {
            let uuid = u128::from_str_radix(&id.replace('-', ""), 16).unwrap();
            let path = default_skin_path(default_skin_index(uuid));
            assert!(path.ends_with(&format!("{skin}.png")), "{id}: {path}");
            let slim = skin.starts_with("slim");
            assert_eq!(default_skin_model(uuid) == SkinModel::Slim, slim, "{id}");
            assert_eq!(
                default_slot(uuid),
                default_skin_slot(default_skin_index(uuid)),
                "{id}"
            );
        }
    }

    fn world_with_entities() -> World {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let registries = vec![Registry {
            id: "minecraft:entity_type".into(),
            entries: MOB_MODELS
                .iter()
                .map(|m| RegistryEntry {
                    id: m.name.into(),
                    data: None,
                })
                .collect(),
        }];
        world.registries = mako_world_v774::RegistryLookups::from_registries(&registries, &[])
            .expect("valid registry");
        let zombie = MOB_MODELS
            .iter()
            .position(|m| m.name == "minecraft:zombie")
            .unwrap() as i32;
        let player = MOB_MODELS
            .iter()
            .position(|m| m.name == "minecraft:player")
            .unwrap() as i32;
        world.entities.spawn(&spawn(1, 10, zombie, 2.0, 64.0, 0.0));
        world.entities.spawn(&spawn(2, 11, player, 4.0, 64.0, 0.0));
        world
            .entities
            .spawn(&spawn(3, 12, zombie + 1000, 6.0, 64.0, 0.0));
        world
            .entities
            .spawn(&spawn(4, 13, zombie, 500.0, 64.0, 0.0));
        world
    }

    /// A player whose server has not named any skin layer: only the six parts of the body.
    fn bare_player_quads() -> usize {
        mob_model("minecraft:player").unwrap().quad_count() / 2
    }

    /// An item of one face that takes the colour of its stack.
    fn coloured_sprite() -> HeldSprite {
        use mako_assets::{HeldModel, HeldQuad, ItemDisplay};
        HeldSprite {
            textures: Default::default(),
            model: HeldModel {
                quads: vec![HeldQuad {
                    corners: [
                        [0.0, 1.0, 0.5],
                        [1.0, 1.0, 0.5],
                        [1.0, 0.0, 0.5],
                        [0.0, 0.0, 0.5],
                    ],
                    uv: [[1.0, 1.0], [17.0, 1.0], [17.0, 17.0], [1.0, 17.0]],
                    normal: [0.0, 0.0, 1.0],
                    tint: mako_assets::TINT_STACK,
                }],
                block: false,
                frame_turned: false,
                third_person: ItemDisplay::default(),
                first_person: ItemDisplay::default(),
                head: ItemDisplay::default(),
            },
            special: None,
            first_person_left: None,
            contexts: Box::default(),
            stack_colour: 0xff_ffff,
            more: Vec::new(),
            atlas: Image {
                width: mako_assets::HELD_ATLAS,
                height: mako_assets::HELD_ATLAS,
                rgba: vec![255; (mako_assets::HELD_ATLAS * mako_assets::HELD_ATLAS * 4) as usize],
            },
        }
    }

    fn registry(id: &str, names: &[&str]) -> mako_protocol::v774::configuration::Registry {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        Registry {
            id: format!("minecraft:{id}"),
            entries: names
                .iter()
                .map(|name| RegistryEntry {
                    id: format!("minecraft:{name}"),
                    data: None,
                })
                .collect(),
        }
    }

    fn own_view<'a>(empty: &'a Slot, riders: &'a [i32]) -> OwnView<'a> {
        OwnView {
            id: 99,
            uuid: 99,
            shown: false,
            from_within: false,
            feet: [2.0, 64.0, 1.0],
            yaw: 0.0,
            pitch: 0.0,
            pose: mako_physics_v774::Pose::Standing,
            burning: false,
            dead: false,
            invisible: false,
            glowing: false,
            left_handed: false,
            skin_parts: 0,
            using: None,
            stuck: [0; 2],
            spinning: false,
            cape_step: 0.0,
            equipment: [empty; 6],
            height: 1.8,
            riders,
        }
    }

    #[test]
    fn the_own_stance_is_where_the_model_is_drawn_not_a_tick_behind() {
        let empty = Slot::default();
        let mut client = EntitiesV774Client::default();
        for x in [2.0, 2.2] {
            client.set_own(OwnView {
                shown: true,
                feet: [x, 64.0, 1.0],
                yaw: 30.0,
                pitch: 10.0,
                ..own_view(&empty, &[])
            });
            let (entity, stance) = client.own_shown().unwrap();
            assert_eq!(stance.feet, [x, 64.0, 1.0]);
            assert_eq!(stance.feet, entity.position);
            assert_eq!((stance.yaw, stance.pitch), (30.0, 10.0));
        }
    }

    fn look_east<'a>(world: &'a World, camera: &'a Camera) -> EntityScene<'a> {
        EntityScene {
            world,
            camera,
            aspect: 16.0 / 9.0,
            dt: 0.05,
            local_id: 99,
            viewer: Viewer::default(),
            render_distance: 8,
            water: None,
        }
    }

    #[test]
    fn the_paper_doll_swings_and_holds_like_the_own_player() {
        let mut world = world_with_entities();
        world.registries = mako_world_v774::RegistryLookups::from_registries(
            &[registry("item", &["air", "diamond_sword"])],
            &[],
        )
        .unwrap();
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let empty = Slot::default();
        let look = mako_render::player_model::InventoryLook::new(40.0, 0.0);
        let drawn = |swings: bool, sample: bool| {
            let mut client = EntitiesV774Client::default();
            let mut sword = |_: &str| Bake::done(Some(coloured_sprite()));
            let mut mesh = EntityMeshV774::default();
            assert!(!client.fill_doll(&look_east(&world, &camera), look, 30.0, sample, &mut mesh));
            client.set_doll(true);
            for tick in 0..5 {
                if tick == 2 && swings {
                    client.own_event(MotionEvent::Swing);
                }
                client.set_own(own_view(&empty, &[]));
                client.prepare_items(&world, [0.0, 64.0, 0.0], 64.0, &mut sword);
                client.fill(&look_east(&world, &camera), &mut EntityMeshV774::default());
            }
            client.item_icon_place(DOLL_SAMPLE_ITEM, &mut |_| Some(coloured_sprite()));
            assert!(client.fill_doll(&look_east(&world, &camera), look, 30.0, sample, &mut mesh));
            let entity = client.own.store.get(99).unwrap();
            assert!(
                entity.equipment[&dropped::MAIN_HAND].is_empty(),
                "given back"
            );
            format!("{:?}", mesh.vertices())
        };
        assert_ne!(drawn(false, false), drawn(true, false));
        assert_ne!(drawn(false, false), drawn(false, true));
    }

    /// The server names no place for a passenger: whoever got on far away and was carried here is
    /// drawn here, on another player and on the own one.
    #[test]
    fn a_passenger_is_drawn_on_its_carrier() {
        let mut world = world_with_entities();
        world.entities.spawn(&spawn(5, 14, 0, 700.0, 64.0, 0.0));
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let empty = Slot::default();
        let mut client = EntitiesV774Client::default();
        let quads = |client: &mut EntitiesV774Client, world: &World, riders: &[i32]| {
            // The picture is a tick behind.
            client.set_own(own_view(&empty, riders));
            client.fill(&look_east(world, &camera), &mut EntityMeshV774::default());
            let mut mesh = EntityMeshV774::default();
            client.fill(&look_east(world, &camera), &mut mesh);
            mesh.quad_count()
        };
        let alone = quads(&mut client, &world, &[]);
        world.entities.get_mut(2).unwrap().passengers = vec![4];
        let zombie = mob_model("minecraft:zombie").unwrap().quad_count();
        assert!(quads(&mut client, &world, &[]) >= alone + zombie);
        let feet = |client: &EntitiesV774Client, world: &World, id| {
            client
                .stance("minecraft:zombie", world.entities.get(id).unwrap())
                .feet
        };
        assert_eq!(feet(&client, &world, 4)[0], 4.0);

        world.entities.get_mut(2).unwrap().passengers.clear();
        assert!(quads(&mut client, &world, &[4]) >= alone + zombie);
        let [x, y, z] = feet(&client, &world, 4);
        assert_eq!([x, z], [2.0, 1.0]);
        assert!((65.0..65.8).contains(&y), "{y}");
        assert_eq!(client.passive.mount_of(4), Some(99), "it sits");
    }

    /// The server sends the picture of a map once. It outlives the way through a portal, but not the
    /// next server.
    #[test]
    fn a_framed_map_is_still_there_after_a_portal() {
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.registries = mako_world_v774::RegistryLookups::from_registries(
            &[
                registry("entity_type", &["item_frame"]),
                registry("item", &["air", "filled_map"]),
            ],
            &[],
        )
        .unwrap();
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let mut client = EntitiesV774Client::default();
        let mut maps = |client: &mut EntitiesV774Client| {
            world.entities.clear();
            world.entities.spawn(&spawn(1, 10, 0, 3.0, 64.0, 0.0));
            let stack = Slot {
                count: 1,
                item_id: 1,
                added: vec![DataComponent::MapId(140)],
                removed: Vec::new(),
            };
            let frame = world.entities.get_mut(1).unwrap();
            let stack = EntityDataValue::ItemStack(Box::new(stack));
            frame.metadata.insert(9, stack);
            client.fill(&look_east(&world, &camera), &mut EntityMeshV774::default());
            client
                .drain_frame_maps(camera.position)
                .map(|map| map.id)
                .collect::<Vec<_>>()
        };
        assert!(maps(&mut client).is_empty(), "no picture yet");
        client.note_map(140);
        assert_eq!(maps(&mut client), [140]);
        client.clear();
        assert_eq!(maps(&mut client), [140]);
        client.forget_maps();
        assert!(maps(&mut client).is_empty());
    }

    /// Every kind of entity that shows an item the way it lies on the ground gets that model, not
    /// only the one of a hand, which a trident and a spear have as well.
    #[test]
    fn what_a_mob_carries_in_its_mouth_or_arms_is_loaded() {
        let mobs = ["fox", "dolphin", "villager", "wandering_trader", "witch"];
        let registries = [
            registry("entity_type", &mobs),
            registry("item", &["air", "trident"]),
        ];
        for (kind, name) in mobs.iter().enumerate() {
            let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
            world.registries =
                mako_world_v774::RegistryLookups::from_registries(&registries, &[]).unwrap();
            world
                .entities
                .spawn(&spawn(1, 10, kind as i32, 4.0, 64.0, 0.0));
            let stack = Slot {
                count: 1,
                item_id: 1,
                ..Slot::default()
            };
            let mob = world.entities.get_mut(1).unwrap();
            mob.equipment.insert(dropped::MAIN_HAND, stack);
            let mut asked = Vec::new();
            EntitiesV774Client::default().prepare_items(
                &world,
                [0.0, 64.0, 0.0],
                32.0,
                &mut |item| {
                    asked.push(item.to_string());
                    Bake::done(None)
                },
            );
            assert!(
                asked.iter().any(|item| item == "minecraft:trident"),
                "{name}: {asked:?}"
            );
        }
    }

    /// A pumpkin on the own head (`1.21.11-shots-own-head`) is asked for and drawn, in the world and in the
    /// inventory.
    #[test]
    fn what_is_on_the_own_head_is_loaded_and_drawn() {
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let registries = [
            registry("entity_type", &["player"]),
            registry("item", &["air", "carved_pumpkin", "skeleton_skull"]),
        ];
        world.registries =
            mako_world_v774::RegistryLookups::from_registries(&registries, &[]).unwrap();
        world.inventory.player_slots.resize(46, Slot::default());
        let mut client = EntitiesV774Client::default();
        let doll = |client: &mut EntitiesV774Client, world: &World| {
            let hands = PreviewHands {
                selected: 0,
                left_handed: false,
                hidden: false,
                layers: 0x7f,
                bare: false,
            };
            let look = mako_render::player_model::InventoryLook::new(0.0, 0.0);
            let mut mesh = EntityMeshV774::default();
            client.fill_inventory_player(world, 1, hands, look, Mat4::IDENTITY, &mut mesh);
            mesh.quad_count()
        };
        let bare = doll(&mut client, &world);
        assert_eq!(client.own_head_key(&world, 1), None);

        world.inventory.player_slots[5] = Slot {
            count: 1,
            item_id: 1,
            ..Slot::default()
        };
        assert_eq!(client.own_head_key(&world, 1), None);
        let mut asked = Vec::new();
        client.prepare_items(&world, [0.0; 3], 32.0, &mut |item| {
            asked.push(item.to_string());
            Bake::done(Some(coloured_sprite()))
        });
        assert_eq!(asked, ["minecraft:carved_pumpkin"]);
        assert!(client.own_head_key(&world, 1).is_some());
        assert_eq!(doll(&mut client, &world), bare + 1);

        world.inventory.player_slots[5].item_id = 2;
        assert!(client.own_head_key(&world, 1).is_some());
        assert_eq!(doll(&mut client, &world), bare + 6);
    }

    /// A witch drinks under her nose (`1.21.11-mob-items/03_holders_side`, oracle run 52144153204)
    /// whatever the potion's colour, and what she holds does not push others into its batch.
    #[test]
    fn a_witch_holds_a_coloured_potion_under_her_nose() {
        use mako_protocol::v774::slot::PotionContents;
        let registries = [
            registry("entity_type", &["witch"]),
            registry("item", &["air", "potion", "stick"]),
        ];
        let held = |item: i32, colour: Option<i32>| {
            let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
            world.registries =
                mako_world_v774::RegistryLookups::from_registries(&registries, &[]).unwrap();
            world.entities.spawn(&spawn(1, 10, 0, 4.0, 64.0, 0.0));
            let mut stack = Slot {
                count: i32::from(item > 0),
                item_id: item,
                ..Slot::default()
            };
            stack.added.extend(colour.map(|colour| {
                DataComponent::PotionContents(Box::new(PotionContents {
                    potion_id: None,
                    custom_color: Some(colour),
                    custom_effects: Vec::new(),
                    custom_name: None,
                }))
            }));
            let witch = world.entities.get_mut(1).unwrap();
            witch.equipment.insert(dropped::MAIN_HAND, stack);
            let mut client = EntitiesV774Client::default();
            client.prepare_items(&world, [0.0, 64.0, 0.0], 32.0, &mut |_| {
                Bake::done(Some(coloured_sprite()))
            });
            let mut mesh = EntityMeshV774::default();
            let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
            let scene = EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 2,
                viewer: Viewer::default(),
                render_distance: 8,
                water: None,
            };
            client.fill(&scene, &mut mesh);
            let body = mesh.vertices().len();
            mesh.toggle_worn();
            (body, mesh.vertices().to_vec())
        };
        let (body, nothing) = held(0, None);
        assert!(body > 0 && nothing.is_empty());
        let (with_plain, plain) = held(1, None);
        let (with_red, red) = held(1, Some(0xff_0000));
        let (with_stick, stick) = held(2, None);
        assert_eq!([with_plain, with_red, with_stick], [body; 3]);
        assert_eq!([plain.len(), red.len(), stick.len()], [4; 3]);
        let near = |a: &[mako_render::v774::EntityVertex],
                    b: &[mako_render::v774::EntityVertex]| {
            Vec3::from(a[0].pos).distance(Vec3::from(b[0].pos)) < 1e-4
        };
        assert!(near(&red, &plain) && !near(&stick, &plain));
        let [r, g, b, _] = red[0].color;
        assert!(r > 0.0 && g == 0.0 && b == 0.0, "{:?}", red[0].color);
    }

    /// A box ends where its body ends: at the range of the entity's size and at the render distance.
    #[test]
    fn a_box_is_in_reach_only_with_its_body() {
        let world = world_with_entities();
        let client = EntitiesV774Client::default();
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), 0.0, 0.0);
        let mut zombie = world.entities.get(1).unwrap().clone();
        let mut near = |server: f64, drawn: f64, render_distance| {
            let scene = EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                viewer: Viewer::default(),
                render_distance,
                water: None,
            };
            zombie.position = [server, 64.0, 0.0];
            client.in_reach(&scene, &zombie, "minecraft:zombie", [drawn, 64.0, 0.0])
        };
        assert!(near(40.0, 40.0, 2));
        assert!(!near(55.0, 55.0, 2), "beyond two chunks and the margin");
        assert!(near(55.0, 55.0, 8));
        assert!(!near(80.0, 80.0, 8), "beyond the range of its size");
        assert!(!near(80.0, 60.0, 8) && !near(40.0, 50.0, 2), "either place");
    }

    #[test]
    fn the_entity_distance_option_draws_fewer_or_more_entities() {
        let mut world = world_with_entities();
        let zombie = MOB_MODELS
            .iter()
            .position(|m| m.name == "minecraft:zombie")
            .unwrap() as i32;
        // The real client shows a zombie from 67 blocks away at 100 %.
        for (id, x) in [(5, 50.0), (6, 100.0)] {
            world.entities.spawn(&spawn(id, 14, zombie, x, 64.0, 0.0));
        }
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let mut client = EntitiesV774Client::default();
        let mut quads = |entity_distance: f32| {
            let mut mesh = EntityMeshV774::default();
            client.set_view_options(true, DrawRange::new(8, entity_distance));
            client.fill(
                &EntityScene {
                    world: &world,
                    camera: &camera,
                    aspect: 16.0 / 9.0,
                    dt: 0.05,
                    local_id: 99,
                    viewer: Viewer::default(),
                    render_distance: 8,
                    water: None,
                },
                &mut mesh,
            );
            mesh.quad_count()
        };
        let full = quads(1.0);
        let near = quads(0.5);
        assert!(near > 0 && near < full, "{near} of {full}");
        assert!(quads(5.0) > full);
        assert_eq!(quads(1.0), full);
    }

    #[test]
    fn another_player_shows_wherever_the_real_client_shows_them() {
        let player = MOB_MODELS
            .iter()
            .position(|m| m.name == "minecraft:player")
            .unwrap() as i32;
        // The camera looks at `aim`, a player stands there if `there`; Entity Distance is 50 %.
        let quads = |aim: [f64; 2], there: bool, drawn: u32| {
            let [x, y] = aim;
            let mut world = world_with_entities();
            if there {
                world.entities.spawn(&spawn(20, 20, player, x, y, 0.0));
            }
            let pitch = ((y - 64.0) / x).atan() as f32;
            let eye = Vec3::new(0.0, 64.0, 0.0);
            let camera = Camera::new(eye, -std::f32::consts::FRAC_PI_2, pitch);
            let mut client = EntitiesV774Client::default();
            client.set_view_options(true, DrawRange::new(drawn, 0.5));
            client.set_chosen_distance(8);
            let scene = EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                viewer: Viewer::default(),
                render_distance: drawn,
                water: None,
            };
            let mut mesh = EntityMeshV774::default();
            client.fill(&scene, &mut mesh);
            mesh.quad_count()
        };
        let shows = |aim, drawn| quads(aim, true, drawn) > quads(aim, false, drawn);
        assert!(shows([100.0, 64.0], 8));
        // Lowered to 4 chunks by the automatic quality mode.
        assert!(shows([100.0, 64.0], 4));
        assert!(!shows([200.0, 64.0], 8));
        // High above, farther than the render distance as the crow flies.
        assert!(shows([100.0, 264.0], 8));
    }

    /// Every type gets the range and the box that its name alone would give it each frame.
    #[test]
    fn the_range_of_a_type_is_the_one_of_its_entities() {
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.entities.spawn(&spawn(1, 10, 0, 0.0, 64.0, 0.0));
        let entity = world.entities.get(1).unwrap();
        let mut client = EntitiesV774Client::default();
        let range = DrawRange::new(12, 0.75);
        client.set_view_options(true, range);
        let models = MOB_MODELS.iter().map(|model| model.name);
        let others = [
            "minecraft:item",
            "minecraft:arrow",
            "minecraft:snowball",
            "minecraft:item_frame",
            "minecraft:leash_knot",
            "minecraft:marker",
            "minecraft:phantom",
            "minecraft:shulker_bullet",
            "minecraft:giant",
            "minecraft:ender_dragon",
            "minecraft:lightning_bolt",
        ];
        for name in models.chain(others) {
            let extent = Extent::of(name, range);
            assert_eq!((extent.low, extent.high), cull_box(name), "{name}");
            if let Some(reach) = extent.reach {
                assert_eq!(reach, client.draw_reach(&world, entity, name), "{name}");
            }
        }
        for name in [
            "minecraft:slime",
            "minecraft:armor_stand",
            "minecraft:player",
        ] {
            assert_eq!(Extent::of(name, range).reach, None, "{name}");
        }
    }

    /// What has neither a model nor a branch of its own is drawn as [`Role::Other`].
    #[test]
    fn shot_objects_bobbers_and_knots_have_no_other_role() {
        for name in [
            "fireball",
            "small_fireball",
            "dragon_fireball",
            "wither_skull",
            "wind_charge",
            "breeze_wind_charge",
            "shulker_bullet",
            "llama_spit",
            "eye_of_ender",
            "firework_rocket",
            "evoker_fangs",
            "ominous_item_spawner",
            "fishing_bobber",
            "leash_knot",
        ] {
            let role = Kind::of(&format!("minecraft:{name}")).role;
            assert!(matches!(role, Role::Other), "{name}: {role:?}");
        }
    }

    #[test]
    fn fill_skips_unknown_kinds_the_local_player_and_out_of_range_entities() {
        let world = world_with_entities();
        let zombie_quads = mob_model("minecraft:zombie").unwrap().quad_count();
        let player_quads = bare_player_quads();

        let mut client = EntitiesV774Client::default();
        let facing_entities =
            Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        assert!(facing_entities.forward().x > 0.9);
        let mut mesh = EntityMeshV774::default();
        client.fill(
            &EntityScene {
                world: &world,
                camera: &facing_entities,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                viewer: Viewer::default(),
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        // Each entity also gets its single-quad ground shadow.
        assert_eq!(mesh.quad_count(), zombie_quads + player_quads + 2);

        client.fill(
            &EntityScene {
                world: &world,
                camera: &facing_entities,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 1,
                viewer: Viewer::default(),
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), player_quads + 1);

        let facing_away = Camera::new(Vec3::new(0.0, 64.0, 0.0), std::f32::consts::FRAC_PI_2, 0.0);
        assert!(facing_away.forward().x < -0.9);
        client.fill(
            &EntityScene {
                world: &world,
                camera: &facing_away,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                viewer: Viewer::default(),
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        assert!(mesh.is_empty());
    }

    #[test]
    fn the_eighteen_default_skins_have_cells_of_their_own() {
        assert_eq!(default_skin_slot(0), alex_slot());
        assert_eq!(default_skin_slot(15), steve_slot());
        let mut slots: Vec<u16> = (0..18).map(default_skin_slot).collect();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), 18);
        let planned: Vec<u16> = texture_plan().iter().map(|(slot, _, _)| *slot).collect();
        for index in 0..18 {
            let slot = default_skin_slot(index);
            if index != 15 {
                // Steve's cell is the player model's own texture, planned with the models.
                assert!(planned.contains(&slot), "default skin {index}");
            }
            assert!(slot < skin_ring_start());
        }
    }

    #[test]
    fn dinnerbone_and_grumm_mobs_turn_upside_down_by_their_plain_name() {
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;
        let mut world = world_with_entities();
        let named = |world: &mut World, name: Nbt| {
            world.entities.apply_metadata(&SetEntityData {
                entity_id: 1,
                entries: vec![EntityDataEntry {
                    index: META_CUSTOM_NAME,
                    value: EntityDataValue::OptionalComponent(Some(Box::new(name))),
                }],
            });
        };
        let zombie = |world: &World| {
            let entity = world.entities.iter().find(|e| e.id == 1).unwrap();
            upside_down(world, entity, "minecraft:zombie")
        };
        assert!(!zombie(&world));
        named(&mut world, Nbt::String("Dinnerbone".into()));
        assert!(zombie(&world));
        let entity = world.entities.iter().find(|e| e.id == 1).unwrap();
        assert!(!upside_down(&world, entity, "minecraft:armor_stand"));
        named(&mut world, Nbt::String("Grumm".into()));
        assert!(zombie(&world));
        named(
            &mut world,
            Nbt::Compound(vec![("text".into(), Nbt::String("Grumm".into()))]),
        );
        assert!(zombie(&world));
        named(&mut world, Nbt::String("dinnerbone".into()));
        assert!(!zombie(&world));
    }

    #[test]
    fn a_burning_entity_gets_flames_when_the_fire_frames_are_there() {
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;
        let mut world = world_with_entities();
        let zombie_quads = mob_model("minecraft:zombie").unwrap().quad_count();
        let size = entity_size("minecraft:zombie").unwrap();
        let layers = mako_render::v774::layer_count(size.width, size.height);
        assert_eq!(layers, 6);
        world.entities.apply_metadata(&SetEntityData {
            entity_id: 1,
            entries: vec![EntityDataEntry {
                index: 0,
                value: EntityDataValue::Byte(0x01),
            }],
        });
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let scene = EntityScene {
            world: &world,
            camera: &camera,
            aspect: 16.0 / 9.0,
            dt: 0.05,
            local_id: 2,
            viewer: Viewer::default(),
            render_distance: 8,
            water: None,
        };
        let mut client = EntitiesV774Client::default();
        let mut mesh = EntityMeshV774::default();
        client.fill(&scene, &mut mesh);
        assert_eq!(mesh.quad_count(), zombie_quads + 1);
        client.set_flames(true);
        client.fill(&scene, &mut mesh);
        assert_eq!(mesh.quad_count(), zombie_quads + 1 + layers);
    }

    fn burning_zombie_quads(entries: Vec<(u8, EntityDataValue)>) -> (usize, usize) {
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;
        let mut world = world_with_entities();
        world.entities.apply_metadata(&SetEntityData {
            entity_id: 1,
            entries: entries
                .into_iter()
                .map(|(index, value)| EntityDataEntry { index, value })
                .collect(),
        });
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let scene = EntityScene {
            world: &world,
            camera: &camera,
            aspect: 16.0 / 9.0,
            dt: 0.05,
            local_id: 2,
            viewer: Viewer::default(),
            render_distance: 8,
            water: None,
        };
        let mut client = EntitiesV774Client::default();
        client.set_flames(true);
        let mut mesh = EntityMeshV774::default();
        client.fill(&scene, &mut mesh);
        (
            mesh.quad_count(),
            mob_model("minecraft:zombie").unwrap().quad_count(),
        )
    }

    /// From the packet to the picture: a mob with a spear stabs, for as long as the spear takes. Two clients
    /// see the same mob, one of them its blow too; the arm of the two differs by the stab alone. The angles
    /// are those of the curve of a stab at whole ticks of 19; 500 recorded frames of mobs lie on it within
    /// 0.1 degrees (`1.21.11-shots-mob-spears`, oracle run 52307558600).
    #[test]
    fn a_mobs_blow_with_a_spear_is_drawn_as_a_stab() {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        let registry = |id: &str, names: &[&str]| Registry {
            id: id.into(),
            entries: names
                .iter()
                .map(|name| RegistryEntry {
                    id: (*name).into(),
                    data: None,
                })
                .collect(),
        };
        for name in ["minecraft:zombie", "minecraft:piglin"] {
            let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
            world.registries = mako_world_v774::RegistryLookups::from_registries(
                &[
                    registry("minecraft:entity_type", &[name]),
                    registry("minecraft:item", &["minecraft:air", "minecraft:iron_spear"]),
                ],
                &[],
            )
            .expect("valid registry");
            world.entities.spawn(&spawn(1, 10, 0, 2.0, 64.0, 0.0));
            let spear = Slot {
                item_id: 1,
                count: 1,
                ..Slot::empty()
            };
            let mob = world.entities.get_mut(1).unwrap();
            mob.equipment.insert(MAIN_HAND, spear);
            let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
            let scene = EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 2,
                viewer: Viewer::default(),
                render_distance: 8,
                water: None,
            };
            let arm = mob_model(name)
                .unwrap()
                .quads(&MobPose::default())
                .iter()
                .filter(|quad| !quad.overlay)
                .position(|quad| quad.part == "right_arm")
                .unwrap();
            let mut clients = [(); 2].map(|()| {
                let mut client = EntitiesV774Client::default();
                client.prepare_items(&world, [0.0; 3], 100.0, &mut |_| Bake::done(None));
                client
            });
            let mut mesh = EntityMeshV774::default();
            let mut angles = Vec::new();
            for tick in 0..40 {
                if tick == 3 {
                    Arc::make_mut(&mut clients[1].motions)
                        .event(1, MotionEvent::from_animation(0).unwrap());
                }
                let [still, struck] = clients.each_mut().map(|client| {
                    client.fill(&scene, &mut mesh);
                    let side = &mesh.vertices()[arm * 4..][..4];
                    (Vec3::from(side[3].pos) - Vec3::from(side[0].pos)).normalize()
                });
                angles.push(still.dot(struck).clamp(-1.0, 1.0).acos().to_degrees());
            }
            let first = angles.iter().position(|angle| *angle > 1.0).unwrap();
            for (tick, angle) in [(1, 90.0), (2, 73.7), (4, 30.0), (12, 26.9), (15, 1.9)] {
                let ours = angles[first + tick - 1];
                assert!((ours - angle).abs() < 0.5, "{name} tick {tick}: {ours}");
            }
            assert!(angles[first + 18..].iter().all(|angle| *angle < 0.5));
        }
    }

    /// A player walks 0.2 blocks a tick (`walk`, oracle run 52181329928): the box goes with the
    /// body, not ahead to the place the server gave last.
    #[test]
    fn the_box_stands_where_the_body_is_drawn() {
        let mut store = mako_world_v774::entities::EntityStore::new();
        store.spawn(&mako_protocol::v774::entities::clientbound::SpawnEntity {
            entity_id: 1,
            uuid: 1,
            kind: 0,
            position: [0.0; 3],
            velocity: mako_protocol::v774::entities::LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
        let mut client = EntitiesV774Client::default();
        for tick in 1..=6 {
            store.place(1, [0.2 * f64::from(tick), 0.0, 0.0], 0.0);
            Arc::make_mut(&mut client.motions).track_rules(&store, |_| {
                mako_world_v774::motion_rules("minecraft:player")
            });
            Arc::make_mut(&mut client.motions).advance(0.05, &store);
        }
        Arc::make_mut(&mut client.motions).advance(0.0125, &store);
        let entity = store.get(1).unwrap();
        let (server, shown) = (
            entity.position[0],
            client.stance("minecraft:player", entity).feet[0],
        );
        assert_eq!(shown, client.motions.sample(1).unwrap().position[0]);
        assert!(server - shown > 0.2, "{server} {shown}");
        Arc::make_mut(&mut client.motions).advance(0.0125, &store);
        assert!(client.stance("minecraft:player", entity).feet[0] > shown);
        assert_eq!(
            client.stance("minecraft:interaction", entity).feet[0],
            server
        );

        // A boat has no head: its arrow goes with its own yaw (`vehicles`, `others`).
        for _ in 0..8 {
            store.place(1, [1.2, 0.0, 0.0], 90.0);
            Arc::make_mut(&mut client.motions).advance(0.05, &store);
        }
        let entity = store.get(1).unwrap();
        for kind in ["minecraft:oak_boat", "minecraft:interaction"] {
            assert_eq!(client.stance(kind, entity).yaw.rem_euclid(360.0), 90.0);
        }
        assert_eq!(client.stance("minecraft:player", entity).yaw, 0.0);
    }

    /// `heads_both` and `kinds_wall`, oracle runs 52172422578 and 52170127559, for worn, dropped,
    /// framed and displayed heads.
    #[test]
    fn a_worn_head_without_a_skin_wears_the_default_one_of_its_id() {
        use mako_protocol::v774::slot::{PlayerSkinPatch, ResolvableProfile};
        let mut client = EntitiesV774Client::default();
        let mut worn = |body: Option<&str>, uuid| {
            let profile = ResolvableProfile {
                profile: ProfileKind::Partial {
                    name: None,
                    uuid,
                    properties: Vec::new(),
                },
                skin_patch: PlayerSkinPatch {
                    body: body.map(str::to_string),
                    ..Default::default()
                },
            };
            let stack = Slot {
                count: 1,
                added: vec![DataComponent::Profile(Box::new(profile))],
                ..Slot::default()
            };
            client.profile_skin_slot(1, &stack)
        };
        let alex = Some("minecraft:entity/player/slim/alex");
        assert_eq!(worn(alex, Some(5)), default_skin_slot(0));
        assert_eq!(worn(None, Some(5)), default_skin_slot(5));
        assert_eq!(worn(None, None), steve_slot());
    }

    #[test]
    fn an_invisible_burning_entity_shows_only_its_flames() {
        let (quads, _) = burning_zombie_quads(vec![(0, EntityDataValue::Byte(0x21))]);
        let size = entity_size("minecraft:zombie").unwrap();
        assert_eq!(
            quads,
            mako_render::v774::layer_count(size.width, size.height)
        );
        let (quads, _) = burning_zombie_quads(vec![(0, EntityDataValue::Byte(0x20))]);
        assert_eq!(quads, 0);
    }

    /// Neither a shadow nor the eyes of an awake creaking give an invisible mob away
    /// (`1.21.11-shots-invisible`, `04_mobs_a` to `10_mobs_g` and `35_more_eyes`).
    #[test]
    fn an_invisible_mob_without_gear_draws_nothing() {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;
        let kinds = [
            "zombie",
            "creaking",
            "horse",
            "wolf",
            "snow_golem",
            "armor_stand",
        ];
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let entries = kinds.map(|kind| RegistryEntry {
            id: format!("minecraft:{kind}"),
            data: None,
        });
        let registry = Registry {
            id: "minecraft:entity_type".into(),
            entries: entries.into(),
        };
        world.registries =
            mako_world_v774::RegistryLookups::from_registries(&[registry], &[]).unwrap();
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let mut given_away = Vec::new();
        for (kind, name) in kinds.iter().enumerate() {
            let quads = [0x00, 0x20].map(|flags| {
                world.entities.clear();
                world
                    .entities
                    .spawn(&spawn(1, 10, kind as i32, 4.0, 64.0, 0.0));
                let mut entries = vec![EntityDataEntry {
                    index: 0,
                    value: EntityDataValue::Byte(flags),
                }];
                if *name == "creaking" {
                    entries.push(EntityDataEntry {
                        index: 17,
                        value: EntityDataValue::Boolean(true),
                    });
                }
                world.entities.apply_metadata(&SetEntityData {
                    entity_id: 1,
                    entries,
                });
                let scene = EntityScene {
                    world: &world,
                    camera: &camera,
                    aspect: 16.0 / 9.0,
                    dt: 0.05,
                    local_id: 2,
                    viewer: Viewer::default(),
                    render_distance: 8,
                    water: None,
                };
                let mut mesh = EntityMeshV774::default();
                EntitiesV774Client::default().fill(&scene, &mut mesh);
                mesh.quad_count()
            });
            // Without loaded textures a horse is its shadow alone.
            assert!(quads[0] > 0, "{name}");
            if quads[1] > 0 {
                given_away.push((*name, quads[1]));
            }
        }
        assert!(given_away.is_empty(), "{given_away:?}");
    }

    #[test]
    fn an_invisible_armour_stand_still_shows_what_it_wears_and_its_glow() {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        let registry = |id: &str, names: &[&str]| Registry {
            id: id.into(),
            entries: names
                .iter()
                .map(|name| RegistryEntry {
                    id: (*name).into(),
                    data: None,
                })
                .collect(),
        };
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let drawn = |flags: u8, helmet: bool| {
            let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
            world.registries = mako_world_v774::RegistryLookups::from_registries(
                &[
                    registry("minecraft:entity_type", &["minecraft:armor_stand"]),
                    registry(
                        "minecraft:item",
                        &["minecraft:air", "minecraft:diamond_helmet"],
                    ),
                ],
                &[],
            )
            .unwrap();
            world.entities.spawn(&spawn(1, 10, 0, 4.0, 64.0, 0.0));
            let entity = world.entities.get_mut(1).unwrap();
            entity
                .metadata
                .insert(0, EntityDataValue::Byte(flags as i8));
            if helmet {
                let stack = Slot {
                    item_id: 1,
                    count: 1,
                    ..Slot::empty()
                };
                entity.equipment.insert(5, stack);
            }
            let scene = EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 2,
                viewer: Viewer::default(),
                render_distance: 8,
                water: None,
            };
            let mut mesh = EntityMeshV774::default();
            EntitiesV774Client::default().fill(&scene, &mut mesh);
            let entity = world.entities.get(1).unwrap();
            let skipped = draws_nothing(&world, entity, "minecraft:armor_stand", &scene);
            (mesh.quad_count() > 0, skipped)
        };
        assert_eq!(drawn(0x20, false), (false, true));
        assert_eq!(drawn(0x20, true), (true, false));
        assert!(!drawn(0x60, false).1);
        assert_eq!(drawn(0x00, false), (true, false));
    }

    /// What the real client shows of an invisible entity: `1.21.11-shots-invisible`.
    #[test]
    fn only_the_own_team_and_spectators_see_an_invisible_body() {
        use mako_protocol::v774::hud::clientbound::{SetPlayerTeam, TeamAction, TeamParameters};
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;
        let mut world = world_with_entities();
        world.entities.apply_metadata(&SetEntityData {
            entity_id: 1,
            entries: vec![EntityDataEntry {
                index: 0,
                value: EntityDataValue::Byte(0x20),
            }],
        });
        let member = {
            let zombie = world.entities.get(1).unwrap();
            crate::v774_server_hud::uuid_string(zombie.uuid)
        };
        let body = |world: &World, kind: &str, viewer: Viewer<'_>| {
            let zombie = world.entities.get(1).unwrap();
            visibility::body_of(world, zombie, kind, viewer, false)
        };
        let me = Viewer {
            name: "me",
            spectator: false,
            highlights: false,
        };
        let spectator = Viewer {
            spectator: true,
            ..me
        };
        let zombie = "minecraft:zombie";
        assert_eq!(body(&world, zombie, me), Body::Hidden);
        assert_eq!(body(&world, zombie, spectator), Body::SeeThrough);
        assert_eq!(body(&world, "minecraft:illusioner", me), Body::Shown);
        for (flags, seen) in [(1, Body::Hidden), (3, Body::SeeThrough)] {
            world.ui.scoreboard.apply_team(&SetPlayerTeam {
                name: "mates".into(),
                action: TeamAction::Create {
                    parameters: Box::new(TeamParameters {
                        display_name: Nbt::String("mates".into()),
                        flags,
                        name_tag_visibility: 0,
                        collision_rule: 0,
                        color: 21,
                        prefix: Nbt::String(String::new()),
                        suffix: Nbt::String(String::new()),
                    }),
                    players: vec!["me".into(), member.clone()],
                },
            });
            assert_eq!(body(&world, zombie, me), seen);
        }
        let stranger = Viewer {
            name: "other",
            spectator: false,
            highlights: false,
        };
        assert_eq!(body(&world, zombie, stranger), Body::Hidden);
    }

    #[test]
    fn a_baby_burns_with_the_flames_of_its_own_hitbox() {
        let (adult, _) = burning_zombie_quads(vec![(0, EntityDataValue::Byte(0x01))]);
        let (adult_unlit, _) = burning_zombie_quads(Vec::new());
        let (baby, _) = burning_zombie_quads(vec![
            (0, EntityDataValue::Byte(0x01)),
            (16, EntityDataValue::Boolean(true)),
        ]);
        // Each against itself unlit: the flames are the only difference.
        let (baby_unlit, _) = burning_zombie_quads(vec![(16, EntityDataValue::Boolean(true))]);
        let size = entity_size("minecraft:zombie").unwrap();
        let half = mako_world_v774::sizes::baby_hitbox_scale("minecraft:zombie");
        assert_eq!(
            adult - adult_unlit,
            mako_render::v774::layer_count(size.width, size.height)
        );
        assert_eq!(
            baby - baby_unlit,
            mako_render::v774::layer_count(size.width * half, size.height * half)
        );
    }

    fn strip(frames: u32, fill: u8) -> Image {
        Image {
            width: 16,
            height: 16 * frames,
            rgba: vec![fill; (16 * 16 * 4 * frames) as usize],
        }
    }

    #[test]
    fn the_fire_animation_writes_a_frame_only_when_it_changes() {
        assert!(FireAnimation::new([(strip(4, 1), 1), (strip(3, 2), 1)]).is_some());
        let mut lopsided = strip(4, 1);
        lopsided.height += 1;
        assert!(FireAnimation::new([(lopsided, 1), (strip(3, 2), 1)]).is_none());
        let mut fire = FireAnimation::new([(strip(4, 1), 2), (strip(3, 2), 1)]).unwrap();
        let log = std::cell::RefCell::new(Vec::new());
        let record = |slot, size: [u32; 2], rgba: &[u8]| {
            log.borrow_mut().push((slot, size, rgba.len()));
            true
        };
        fire.update(0.0, &record);
        fire.update(0.9, &record);
        assert_eq!(log.borrow().len(), 2);
        fire.update(1.0, &record);
        let writes = log.borrow();
        assert_eq!(writes.len(), 3);
        assert_eq!(writes[2].0, fire_slot(1));
        assert_eq!(writes[0], (fire_slot(0), [16, 16], 16 * 16 * 4));
        assert_eq!(fire.overlay_frame(4.0), 1);
        assert_eq!(fire.overlay_frame(5.0), 2);
        assert_eq!(fire.overlay_frame(6.0), 0);
    }

    #[test]
    fn fill_culls_beyond_render_distance_and_tracks_spawns_and_removes() {
        let mut world = world_with_entities();
        let zombie_quads = mob_model("minecraft:zombie").unwrap().quad_count();
        let player_quads = bare_player_quads();
        let mut client = EntitiesV774Client::default();
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let mut mesh = EntityMeshV774::default();
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                viewer: Viewer::default(),
                render_distance: 1,
                water: None,
            },
            &mut mesh,
        );
        assert_eq!(
            mesh.quad_count(),
            zombie_quads + player_quads + 2,
            "render distance 1 keeps the close zombie and player but culls the one 500 blocks away"
        );

        let zombie = MOB_MODELS
            .iter()
            .position(|m| m.name == "minecraft:zombie")
            .unwrap() as i32;
        world.entities.spawn(&spawn(5, 14, zombie, 8.0, 64.0, 0.0));
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                viewer: Viewer::default(),
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), zombie_quads * 2 + player_quads + 3);
        world.entities.remove(
            &mako_protocol::v774::entities::clientbound::RemoveEntities {
                entity_ids: vec![5],
            },
        );
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                viewer: Viewer::default(),
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), zombie_quads + player_quads + 2);
    }

    /// `1.21.11-item-models/place_head`: husks with and without `LeftHanded`, oracle run 52188722072.
    #[test]
    fn a_hand_knows_its_arm() {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        let entry = |id: &str| RegistryEntry {
            id: id.into(),
            data: None,
        };
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.registries = mako_world_v774::RegistryLookups::from_registries(
            &[Registry {
                id: "minecraft:entity_type".into(),
                entries: vec![
                    entry("minecraft:husk"),
                    entry("minecraft:armor_stand"),
                    entry("minecraft:player"),
                ],
            }],
            &[],
        )
        .expect("valid registry");
        for (id, kind, arm, left) in [
            (1, 0, None, false),
            (2, 0, Some(EntityDataValue::Byte(1)), false),
            (3, 0, Some(EntityDataValue::Byte(2)), true),
            (4, 1, Some(EntityDataValue::Byte(6)), false),
            (5, 2, Some(EntityDataValue::HumanoidArm(1)), false),
            (6, 2, Some(EntityDataValue::HumanoidArm(0)), true),
        ] {
            world
                .entities
                .spawn(&spawn(id, id as u128, kind, 0.0, 64.0, 0.0));
            let mut entity = world.entities.get(id).expect("spawned").clone();
            entity
                .metadata
                .extend(arm.map(|arm| (AVATAR_MAIN_HAND, arm)));
            let places = [Place::ThirdPersonRight, Place::ThirdPersonLeft];
            let hands = [dropped::MAIN_HAND, dropped::OFF_HAND];
            let held = hands.map(|hand| arm_place(&world, &entity, hand));
            assert_eq!(
                held,
                if left { [places[1], places[0]] } else { places },
                "{id}"
            );
        }
    }

    #[test]
    fn dropped_items_fill_the_mesh_once_prepared() {
        use mako_assets::{HELD_ATLAS, HeldModel, HeldQuad, ItemDisplay};
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::EntityDataValue;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;

        let entry = |id: &str| RegistryEntry {
            id: id.into(),
            data: None,
        };
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.registries = mako_world_v774::RegistryLookups::from_registries(
            &[
                Registry {
                    id: "minecraft:entity_type".into(),
                    entries: vec![entry("minecraft:player"), entry("minecraft:item")],
                },
                Registry {
                    id: "minecraft:item".into(),
                    entries: vec![entry("minecraft:air"), entry("minecraft:stone")],
                },
            ],
            &[],
        )
        .expect("valid registry");
        world.entities.spawn(&spawn(7, 70, 1, 2.0, 64.0, 0.0));
        let mut sprite_for = |_: &str| {
            Bake::done(Some(HeldSprite {
                textures: Default::default(),
                model: HeldModel {
                    quads: vec![HeldQuad {
                        corners: [
                            [0.0, 1.0, 0.5],
                            [1.0, 1.0, 0.5],
                            [1.0, 0.0, 0.5],
                            [0.0, 0.0, 0.5],
                        ],
                        uv: [[1.0, 1.0], [17.0, 1.0], [17.0, 17.0], [1.0, 17.0]],
                        normal: [0.0, 0.0, 1.0],
                        tint: 255,
                    }],
                    block: false,
                    frame_turned: false,
                    third_person: ItemDisplay::default(),
                    first_person: ItemDisplay::default(),
                    head: ItemDisplay::default(),
                },
                special: None,
                first_person_left: None,
                contexts: Box::default(),
                stack_colour: 0xff_ffff,
                more: Vec::new(),
                atlas: Image {
                    width: HELD_ATLAS,
                    height: HELD_ATLAS,
                    rgba: vec![255; (HELD_ATLAS * HELD_ATLAS * 4) as usize],
                },
            }))
        };
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        fn scene<'a>(world: &'a World, camera: &'a Camera) -> EntityScene<'a> {
            EntityScene {
                world,
                camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                viewer: Viewer::default(),
                render_distance: 8,
                water: None,
            }
        }
        let mut client = EntitiesV774Client::default();
        let mut mesh = EntityMeshV774::default();
        client.prepare_items(&world, [0.0, 64.0, 0.0], 64.0, &mut sprite_for);
        client.fill(&scene(&world, &camera), &mut mesh);
        assert!(mesh.is_empty(), "no stack yet");

        world.entities.apply_metadata(&SetEntityData {
            entity_id: 7,
            entries: vec![EntityDataEntry {
                index: 8,
                value: EntityDataValue::ItemStack(Box::new(Slot {
                    count: 20,
                    item_id: 1,
                    ..Default::default()
                })),
            }],
        });
        client.prepare_items(&world, [0.0, 64.0, 0.0], 64.0, &mut sprite_for);
        assert_eq!(client.drain_item_uploads().count(), 1);
        client.fill(&scene(&world, &camera), &mut mesh);
        assert_eq!(
            mesh.quad_count(),
            4,
            "twenty items are drawn as three copies and a shadow"
        );
        client.prepare_items(&world, [0.0, 64.0, 0.0], 64.0, &mut sprite_for);
        assert_eq!(client.drain_item_uploads().count(), 0, "baked only once");
    }

    struct OpenAir;

    impl CollisionWorld for OpenAir {
        fn block_physics(&self, _: i32, _: i32, _: i32) -> mako_physics_v774::BlockPhysics {
            mako_physics_v774::BlockPhysics::AIR
        }

        fn block_boxes(&self, _: i32, _: i32, _: i32, _: &mut Vec<mako_physics_v774::Aabb>) {}

        fn is_loaded(&self, _: i32, _: i32) -> bool {
            true
        }
    }

    #[test]
    fn projectiles_fly_between_updates_and_draw_their_models() {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        use mako_protocol::v774::entities::LpVec3;

        let entry = |id: &str| RegistryEntry {
            id: id.into(),
            data: None,
        };
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.registries = mako_world_v774::RegistryLookups::from_registries(
            &[Registry {
                id: "minecraft:entity_type".into(),
                entries: vec![entry("minecraft:arrow"), entry("minecraft:trident")],
            }],
            &[],
        )
        .expect("valid registry");
        let mut arrow = spawn(1, 10, 0, 4.0, 64.0, 0.0);
        arrow.velocity = LpVec3([1.0, 0.0, 0.0]);
        world.entities.spawn(&arrow);
        world.entities.spawn(&spawn(2, 11, 1, 6.0, 64.0, 2.0));
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let mut client = EntitiesV774Client::default();
        let mut mesh = EntityMeshV774::default();
        let local = (99, [0.0, 65.62, 0.0]);
        client.advance_projectiles(0.0, &world, &OpenAir, local);
        for _ in 0..4 {
            client.advance_projectiles(0.05, &world, &OpenAir, local);
        }
        let (kind, pose) = client.projectiles.sample(1).expect("the arrow is tracked");
        assert_eq!(kind, mako_physics_v774::ProjectileKind::Arrow);
        assert!(pose.position[0] > 6.9, "it flew on: {:?}", pose.position);
        assert!(pose.position[1] < 64.0, "and fell");
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                viewer: Viewer::default(),
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), 6 + 5 * 6, "an arrow and a trident");
        world.entities.remove(
            &mako_protocol::v774::entities::clientbound::RemoveEntities {
                entity_ids: vec![1],
            },
        );
        client.advance_projectiles(0.05, &world, &OpenAir, local);
        assert!(client.projectiles.sample(1).is_none());
    }

    #[test]
    fn arrows_leave_the_trails_the_real_client_showed() {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        use mako_protocol::v774::metadata::EntityDataValue;

        // `1.21.11-arrow-particles`: a tipped arrow sheds two effect particles a tick in the air
        // and one on every fifth tick it sits stuck, from the first; a
        // critical arrow throws four crit particles a tick.
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.registries = mako_world_v774::RegistryLookups::from_registries(
            &[Registry {
                id: "minecraft:entity_type".into(),
                entries: vec![RegistryEntry {
                    id: "minecraft:arrow".into(),
                    data: None,
                }],
            }],
            &[],
        )
        .expect("valid registry");
        world.entities.spawn(&spawn(1, 10, 0, 4.0, 64.0, 0.0));
        let arrow = world.entities.get_mut(1).expect("spawned");
        arrow.metadata.insert(11, EntityDataValue::Int(-13_374_465));
        arrow.metadata.insert(8, EntityDataValue::Byte(1));
        let mut client = EntitiesV774Client::default();
        let local = (99, [0.0, 65.62, 0.0]);
        client.advance_projectiles(0.0, &world, &OpenAir, local);
        for _ in 0..3 {
            client.advance_projectiles(0.05, &world, &OpenAir, local);
        }
        let trails: Vec<_> = client.drain_arrow_trails().collect();
        let crits = trails
            .iter()
            .filter(|t| matches!(t, projectiles::Trail::Crit { .. }))
            .count();
        let tipped: Vec<u8> = trails
            .iter()
            .filter_map(|t| match t {
                projectiles::Trail::Tipped { count, colour, .. } => {
                    assert_eq!(*colour, -13_374_465);
                    Some(*count)
                }
                _ => None,
            })
            .collect();
        assert_eq!(crits, 3);
        assert_eq!(tipped, vec![2, 2, 2]);
        // Stuck: one particle on the first tick and the fifth after.
        world
            .entities
            .get_mut(1)
            .expect("spawned")
            .metadata
            .insert(10, EntityDataValue::Boolean(true));
        let mut stuck = Vec::new();
        for age in 4..=13 {
            client.advance_projectiles(0.05, &world, &OpenAir, local);
            let counts: Vec<u8> = client
                .drain_arrow_trails()
                .filter_map(|t| match t {
                    projectiles::Trail::Tipped { count, .. } => Some(count),
                    _ => None,
                })
                .collect();
            if !counts.is_empty() {
                stuck.push((age, counts));
            }
        }
        assert_eq!(stuck, vec![(4, vec![1]), (9, vec![1])]);
    }

    /// `09_spectral` in `1.21.11-arrow-particles`: a ring a tick right where the arrow has come to,
    /// and none once it is stuck.
    #[test]
    fn a_spectral_arrow_leaves_a_ring_where_it_is_each_tick() {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        use mako_protocol::v774::metadata::EntityDataValue;

        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.registries = mako_world_v774::RegistryLookups::from_registries(
            &[Registry {
                id: "minecraft:entity_type".into(),
                entries: vec![RegistryEntry {
                    id: "minecraft:spectral_arrow".into(),
                    data: None,
                }],
            }],
            &[],
        )
        .expect("valid registry");
        world.entities.spawn(&spawn(1, 10, 0, 4.0, 64.0, 0.0));
        let mut client = EntitiesV774Client::default();
        let local = (99, [0.0, 65.62, 0.0]);
        client.advance_projectiles(0.0, &world, &OpenAir, local);
        for _ in 0..8 {
            client.advance_projectiles(0.05, &world, &OpenAir, local);
            let at = client.projectiles.flight_position(1).expect("it flies");
            let trails: Vec<_> = client.drain_arrow_trails().collect();
            assert_eq!(trails, [projectiles::Trail::Spectral(at)]);
        }
        let arrow = world.entities.get_mut(1).expect("spawned");
        arrow.metadata.insert(10, EntityDataValue::Boolean(true));
        client.advance_projectiles(0.05, &world, &OpenAir, local);
        assert_eq!(client.drain_arrow_trails().count(), 0);
    }

    #[test]
    fn projectile_textures_sit_after_the_armour_inside_the_sheet() {
        let cells: Vec<u16> = projectile_textures().map(|(cell, _)| cell).collect();
        assert_eq!(cells.len(), 5);
        assert_eq!(cells[0], armour::armour_start() + armour::ARMOUR_CELLS);
        assert!(usize::from(*cells.last().unwrap()) < usize::from(SHEET_SLOTS));
    }

    #[test]
    fn the_glint_cell_follows_the_projectile_textures_and_the_shadow_follows_it() {
        assert_eq!(
            glint_slot(),
            projectile_start() + projectiles::GLINT_CELL,
            "draw_model finds the glint from the projectile start"
        );
        assert_eq!(shadow_slot(), glint_slot() + 1);
        assert!(usize::from(fire_slot(1)) < usize::from(SHEET_SLOTS));
    }

    #[test]
    fn night_dims_entities_against_full_daylight() {
        let world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let mut client = EntitiesV774Client::default();
        let mut lighting = mako_render::Lighting::FULL;
        lighting.sky_light = Some([1.0; 3]);
        client.set_lighting(lighting);
        let day = client.brightness(&world, Vec3::new(0.0, 64.0, 0.0));
        lighting.sky_light = Some([0.115, 0.115, 0.24]);
        client.set_lighting(lighting);
        let night = client.brightness(&world, Vec3::new(0.0, 64.0, 0.0));
        assert_eq!(day, 1.0);
        assert!(night < 0.5, "{night}");
    }

    #[test]
    fn the_mobs_that_shine_are_those_the_real_client_lights_fully() {
        let trace: serde_json::Value = serde_json::from_str(include_str!(
            "../../../mako-difftest/traces/1.21.11-mob-items/turned.json"
        ))
        .unwrap();
        let ticks = trace["ticks"].as_array().unwrap().iter();
        let mut seen = [0; 2];
        for model in ticks.filter_map(|tick| tick["models"].as_array()).flatten() {
            let (Some(name), Some(light)) = (
                model["type"].as_str(),
                model["state"]["lightCoords"].as_u64(),
            ) else {
                continue;
            };
            let block = light >> 4 & 15;
            assert_eq!(shines(name), block == 15, "{name}: {block}");
            seen[usize::from(block == 15)] += 1;
        }
        assert!(seen[0] > 500 && seen[1] > 200, "{seen:?}");
    }

    #[test]
    fn block_light_tints_an_entity_warm_until_it_is_bright() {
        let client = EntitiesV774Client::default();
        let mut lighting = mako_render::Lighting::FULL;
        lighting.sky_light = Some([0.115, 0.115, 0.24]);
        let low = lighting.light(0, 6);
        let high = lighting.light(0, 13);
        assert!(low[2] / low[0] < 0.7, "{low:?}");
        assert!(high[2] / high[0] > low[2] / low[0], "{high:?}");
        let _ = client;
    }

    #[test]
    fn warden_heart_beats_every_forty_ticks_and_fades_in_ten() {
        let beat = HEART_BEAT_AGE;
        assert!((glow_alpha(GlowKind::Heart, beat) - 1.0).abs() < 1e-5);
        assert!((glow_alpha(GlowKind::Heart, beat + 5.0) - 0.5).abs() < 1e-5);
        assert_eq!(glow_alpha(GlowKind::Heart, beat + 20.0), 0.0);
        assert!((glow_alpha(GlowKind::Heart, beat + 40.0) - 1.0).abs() < 1e-4);
        let peak = glow_alpha(GlowKind::Spots(1), 44.5);
        let trough = glow_alpha(GlowKind::Spots(1), 44.5 + 31.4159);
        assert!((peak - 0.06).abs() < 1e-4 && (trough - 0.01).abs() < 1e-3);
        assert_eq!(glow_alpha(GlowKind::Spots(0), 12.0), 0.02);
    }

    #[test]
    fn glow_and_zombie_villager_cells_do_not_overlap_the_rest() {
        let plan = texture_plan();
        let mut slots: Vec<u16> = plan.iter().map(|(slot, _, _)| *slot).collect();
        let total = slots.len();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), total, "every texture has its own cell");
        assert!(zombie_villager_start() > alex_slot());
        assert!(skin_ring_start() > zombie_villager_level_slot(1, 1).unwrap());
        assert!(mob_glow_slot(model_index_of("minecraft:warden"), 3).is_some());
    }

    fn model_index_of(name: &str) -> usize {
        MOB_MODELS.iter().position(|m| m.name == name).unwrap()
    }

    #[test]
    fn brightness_uses_the_better_of_sky_and_block_light() {
        let world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let client = EntitiesV774Client::default();
        let bright = client.brightness(&world, Vec3::new(0.0, 64.0, 0.0));
        assert_eq!(bright, 1.0);
    }

    fn textures_property(json: &str) -> Vec<ProfileProperty> {
        use base64::Engine;
        vec![ProfileProperty {
            name: "textures".into(),
            value: base64::engine::general_purpose::STANDARD.encode(json),
            signature: None,
        }]
    }

    const SKIN_URL: &str = "http://textures.minecraft.net/texture/aa11";

    fn world_with_player(uuid: u128, properties: Vec<ProfileProperty>) -> World {
        use mako_protocol::v774::entities::clientbound::{
            ACTION_ADD_PLAYER, PlayerInfoEntry, PlayerInfoUpdate,
        };
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.players.apply_update(&PlayerInfoUpdate {
            actions: ACTION_ADD_PLAYER,
            entries: vec![PlayerInfoEntry {
                uuid,
                name: Some("Npc".into()),
                properties,
                ..Default::default()
            }],
        });
        world
    }

    #[test]
    fn an_npc_keeps_its_skin_after_the_server_removes_it_from_the_list() {
        use mako_protocol::v774::entities::clientbound::PlayerInfoRemove;
        let uuid = 77;
        let mut world = world_with_player(
            uuid,
            textures_property(&format!(
                r#"{{"textures":{{"SKIN":{{"url":"{SKIN_URL}","metadata":{{"model":"slim"}}}}}}}}"#
            )),
        );
        let (mut skins, mut own) = (SkinProperties::default(), OwnProfile::default());
        let listed = player_skin_of(&mut skins, &mut own, &world, uuid).expect("listed");
        assert_eq!(listed.url.as_deref(), Some(SKIN_URL));
        world.players.apply_remove(&PlayerInfoRemove {
            players: vec![uuid],
        });
        let kept = player_skin_of(&mut skins, &mut own, &world, uuid).expect("kept");
        assert_eq!(kept.url.as_deref(), Some(SKIN_URL));
        assert_eq!(kept.model, SkinModel::Slim);
        assert!(player_skin_of(&mut skins, &mut own, &world, 78).is_none());
    }

    #[test]
    fn the_own_skin_comes_from_the_account_profile_when_the_server_gives_none() {
        let uuid = 0x1234_5678_9abc_4def_8123_4567_89ab_cdefu128;
        let world = world_with_player(uuid, Vec::new());
        let (mut skins, mut own) = (SkinProperties::default(), OwnProfile::default());
        own.set(uuid, |_| {
            Some(ParsedSkin {
                value: String::new(),
                url: Some(SKIN_URL.into()),
                cape_url: None,
                model: SkinModel::Slim,
            })
        });
        let mut found = None;
        for _ in 0..200 {
            found = player_skin_of(&mut skins, &mut own, &world, uuid).map(|p| p.model);
            if found.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(found, Some(SkinModel::Slim));
        // Other players never take the own profile.
        assert!(player_skin_of(&mut skins, &mut own, &world, uuid + 1).is_none());
    }

    #[test]
    fn offline_and_dev_ids_are_not_looked_up_at_mojang() {
        assert!(fetch_own_profile(0xe6fe4328f87735aa9a4415294b77b1e6).is_none());
    }

    #[test]
    fn a_failed_texture_is_requested_again_after_a_while() {
        let mut textures = EntityTextures::default();
        let hash = "aa11";
        textures
            .states
            .insert(hash.into(), SkinState::Missing(Instant::now()));
        assert!(textures.skin_slot(SKIN_URL).is_none());
        assert!(matches!(
            textures.states.get(hash),
            Some(SkinState::Missing(_))
        ));
        let Some(old) = Instant::now().checked_sub(RETRY_AFTER * 2) else {
            return;
        };
        textures.states.insert(hash.into(), SkinState::Missing(old));
        // Cache off so the test stays off the network: the worker has no cache and the download
        // fails by itself, but the state must have left "Missing(old)" for a new request.
        textures.cache = None;
        let _ = textures.skin_slot(SKIN_URL);
        assert!(!matches!(
            textures.states.get(hash),
            Some(SkinState::Missing(at)) if *at == old
        ));
    }

    fn url(index: usize) -> String {
        format!("http://textures.minecraft.net/texture/{index:04x}")
    }

    fn offline_textures() -> (EntityTextures, Receiver<Job>) {
        let mut textures = EntityTextures::default();
        let (jobs, rx) = channel();
        textures.jobs = Some(jobs);
        (textures, rx)
    }

    fn answer(textures: &EntityTextures, jobs: &Receiver<Job>) -> usize {
        let mut answered = 0;
        while let Ok(job) = jobs.try_recv() {
            let done = Done {
                hash: job.hash,
                image: Some(Image {
                    width: 64,
                    height: 64,
                    rgba: vec![255; 64 * 64 * 4],
                }),
                cape: job.cape,
            };
            assert!(textures.done_tx.send(done).is_ok());
            answered += 1;
        }
        answered
    }

    fn fill_cells(textures: &mut EntityTextures, jobs: &Receiver<Job>) {
        for index in 0..SKIN_CELLS {
            assert!(textures.skin_slot(&url(index)).is_none());
        }
        assert_eq!(answer(textures, jobs), SKIN_CELLS);
        assert_eq!(textures.drain_uploads().count(), SKIN_CELLS);
    }

    #[test]
    fn the_skin_cells_are_apart_from_every_other_cell() {
        let cells: std::collections::HashSet<u16> =
            (0..SKIN_CELLS).map(EntityTextures::ring_slot).collect();
        assert_eq!(cells.len(), SKIN_CELLS);
        let dragon = [0, 1, 16, 17].map(|offset| dragon_slot() + offset);
        for cell in cells {
            assert!(cell < SHEET_SLOTS);
            assert!(!dragon.contains(&cell));
            assert!(cell != end_crystal::crystal_slot() && cell != end_crystal::beam_slot());
            assert!(cell < trims::trim_start() || cell > end_crystal::beam_slot());
        }
    }

    #[test]
    fn more_skins_than_cells_settle() {
        let (mut textures, jobs) = offline_textures();
        let wanted = SKIN_CELLS + 20;
        let mut sent = 0;
        for _ in 0..50 {
            textures.drain_uploads();
            let ready = (0..wanted)
                .filter(|&index| textures.skin_slot(&url(index)).is_some())
                .count();
            assert!(sent == 0 || ready == SKIN_CELLS);
            sent += answer(&textures, &jobs);
        }
        assert_eq!(sent, SKIN_CELLS);
    }

    #[test]
    fn a_waiting_skin_gets_the_cell_used_longest_ago() {
        let (mut textures, jobs) = offline_textures();
        fill_cells(&mut textures, &jobs);
        for frame in 0..10 {
            textures.drain_uploads();
            for index in 0..SKIN_CELLS {
                if index != 7 && (index != 3 || frame < 3) {
                    assert!(textures.skin_slot(&url(index)).is_some());
                }
            }
        }
        assert!(textures.skin_slot(&url(SKIN_CELLS)).is_none());
        assert_eq!(answer(&textures, &jobs), 1);
        let slots: Vec<u16> = textures.drain_uploads().map(|(slot, _)| slot).collect();
        assert_eq!(slots, vec![EntityTextures::ring_slot(7)]);
    }

    #[test]
    fn a_face_takes_no_cell_and_loads_once() {
        let (mut textures, jobs) = offline_textures();
        textures.request_face(&url(1));
        textures.request_face(&url(1));
        assert_eq!(answer(&textures, &jobs), 1);
        assert_eq!(textures.drain_uploads().count(), 0);
        assert!(textures.ring.iter().all(Option::is_none));
        assert_eq!(textures.faces.drain(..).count(), 1);
        textures.request_face(&url(1));
        assert_eq!(textures.faces.drain(..).count(), 1);
        assert_eq!(answer(&textures, &jobs), 0);
        assert!(textures.skin_slot(&url(1)).is_none());
        assert_eq!(answer(&textures, &jobs), 1);
        assert_eq!(textures.drain_uploads().count(), 1);
        assert!(textures.skin_slot(&url(1)).is_some());
    }

    #[test]
    fn a_body_takes_over_a_face_still_loading() {
        let (mut textures, jobs) = offline_textures();
        textures.request_face(&url(1));
        assert!(textures.skin_slot(&url(1)).is_none());
        assert_eq!(answer(&textures, &jobs), 1);
        assert_eq!(textures.drain_uploads().count(), 1);
        assert_eq!(textures.faces.len(), 1);
    }

    #[test]
    fn the_own_skin_gets_a_cell_when_all_are_in_use() {
        let (mut textures, jobs) = offline_textures();
        fill_cells(&mut textures, &jobs);
        let own = url(SKIN_CELLS);
        assert!(textures.own_skin_slot(&own).is_none());
        assert_eq!(answer(&textures, &jobs), 1);
        assert_eq!(textures.drain_uploads().count(), 1);
        for _ in 0..10 {
            textures.drain_uploads();
        }
        for index in SKIN_CELLS + 1..3 * SKIN_CELLS {
            let _ = textures.skin_slot(&url(index));
        }
        answer(&textures, &jobs);
        textures.drain_uploads();
        assert!(textures.own_skin_slot(&own).is_some());
    }

    #[test]
    fn the_scale_attribute_scales_the_model_within_its_range() {
        let mut store = mako_world_v774::EntityStore::new();
        store.spawn(&spawn(1, 1, 0, 0.0, 0.0, 0.0));
        let mut client = EntitiesV774Client::default();
        let scale = |client: &EntitiesV774Client, store: &mako_world_v774::EntityStore| {
            client.attribute_scale(store.get(1).unwrap())
        };
        assert_eq!(scale(&client, &store), 1.0, "no attribute known");
        client.set_scale_attribute(Some(25));
        assert_eq!(scale(&client, &store), 1.0, "none set on the entity");
        for (base, wanted) in [(3.0, 3.0), (0.0, 0.0625), (100.0, 16.0), (f64::NAN, 0.0625)] {
            store.get_mut(1).unwrap().attributes.insert(
                25,
                mako_world_v774::AttributeInstance {
                    base,
                    modifiers: Default::default(),
                },
            );
            assert_eq!(scale(&client, &store), wanted, "{base}");
        }
    }

    #[test]
    fn skin_properties_are_decoded_once_and_again_when_they_change() {
        let mut skins = SkinProperties::default();
        let classic = textures_property(
            r#"{"textures":{"SKIN":{"url":"http://textures.minecraft.net/texture/aa11"}}}"#,
        );
        let parsed = skins.get(5, &classic).expect("decoded");
        assert_eq!(
            parsed.url.as_deref(),
            Some("http://textures.minecraft.net/texture/aa11")
        );
        assert_eq!(parsed.model, SkinModel::Classic);
        // A stale entry would keep the old url: the cache must follow the value.
        let slim = textures_property(
            r#"{"textures":{"SKIN":{"url":"http://textures.minecraft.net/texture/bb22","metadata":{"model":"slim"}}}}"#,
        );
        let parsed = skins.get(5, &slim).expect("decoded");
        assert_eq!(
            parsed.url.as_deref(),
            Some("http://textures.minecraft.net/texture/bb22")
        );
        assert_eq!(parsed.model, SkinModel::Slim);
        assert_eq!(skins.parsed.len(), 1);
        let again = skins.get(5, &slim).expect("cached");
        assert_eq!(again.model, SkinModel::Slim);
        assert!(skins.get(6, &[]).is_none(), "no textures property");
        let broken = vec![ProfileProperty {
            name: "textures".into(),
            value: "not base64".into(),
            signature: None,
        }];
        let parsed = skins
            .get(7, &broken)
            .expect("kept so it is not parsed again");
        assert_eq!(parsed.url, None);
    }

    #[test]
    fn slime_armor_stand_mannequin_and_villager_metadata_wire_to_mesh() {
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;

        let mut world = world_with_entities();
        let kind_of =
            |name: &str| MOB_MODELS.iter().position(|m| m.name == name).expect(name) as i32;
        let slime_id = 10;
        let stand_id = 11;
        let mannequin_id = 12;
        let villager_id = 13;
        world.entities.spawn(&spawn(
            slime_id,
            100,
            kind_of("minecraft:slime"),
            4.0,
            64.0,
            0.0,
        ));
        world.entities.apply_metadata(&SetEntityData {
            entity_id: slime_id,
            entries: vec![EntityDataEntry {
                index: 16,
                value: EntityDataValue::Int(2),
            }],
        });
        world.entities.spawn(&spawn(
            stand_id,
            101,
            kind_of("minecraft:armor_stand"),
            4.0,
            64.0,
            2.0,
        ));
        world.entities.spawn(&spawn(
            mannequin_id,
            102,
            kind_of("minecraft:mannequin"),
            4.0,
            64.0,
            -2.0,
        ));
        world.entities.apply_metadata(&SetEntityData {
            entity_id: mannequin_id,
            entries: vec![EntityDataEntry {
                index: 6,
                value: EntityDataValue::Pose(5),
            }],
        });
        world.entities.spawn(&spawn(
            villager_id,
            103,
            kind_of("minecraft:villager"),
            6.0,
            64.0,
            0.0,
        ));
        world.entities.apply_metadata(&SetEntityData {
            entity_id: villager_id,
            entries: vec![EntityDataEntry {
                index: 18,
                value: EntityDataValue::VillagerData {
                    kind: 2,
                    profession: 5,
                    level: 2,
                },
            }],
        });

        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let mut client = EntitiesV774Client::default();
        let mut mesh = EntityMeshV774::default();
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                viewer: Viewer::default(),
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        // Existing zombie(36+1) + player without layers(36+1) + slime(36, its skin from both sides, which hides the shadow) + stand(48+0) + mannequin(72+1) + villager(54 + 3*60 + 1)
        assert_eq!(
            mesh.quad_count(),
            (36 + 1) + (36 + 1) + 36 + 48 + (72 + 1) + (54 + 180 + 1)
        );
        assert_eq!(shadow_radius("minecraft:slime", false, 2), 0.5);
        assert_eq!(shadow_radius("minecraft:husk", true, 1), 0.25);
    }

    #[test]
    fn the_layer_cells_are_numbered_like_the_model_table() {
        let mut next = MOB_MODELS.len() as u16;
        let mut number = |has: bool| {
            has.then(|| {
                next += 1;
                next - 1
            })
        };
        for (index, model) in MOB_MODELS.iter().enumerate() {
            assert_eq!(
                mob_overlay_slot(index),
                number(model.overlay_texture.is_some())
            );
        }
        for (index, model) in MOB_MODELS.iter().enumerate() {
            assert_eq!(mob_eyes_slot(index), number(model.eyes_texture.is_some()));
        }
        for (index, model) in MOB_MODELS.iter().enumerate() {
            for layer in 0..model.glow.len() {
                assert_eq!(mob_glow_slot(index, layer), number(true));
            }
            assert_eq!(mob_glow_slot(index, model.glow.len()), None);
        }
        assert_eq!(number(true), Some(alex_slot()));
        assert_eq!(mob_overlay_slot(MOB_MODELS.len()), None);
        assert_eq!(MOB_MODELS[PLAYER_MODEL].name, "minecraft:player");
        assert_eq!(MOB_MODELS[SLIM_MODEL].name, "minecraft:player_slim");
        assert_eq!(
            sheet_texture("entity/equipment/wings/elytra"),
            Some(ELYTRA_CELL)
        );
    }

    #[test]
    fn a_light_level_is_the_same_the_second_time_and_after_the_lighting_changed() {
        let mut state = LightingState::default();
        let night = mako_render::Lighting {
            sun: 0.2,
            ..mako_render::Lighting::FULL
        };
        let modern = mako_render::Lighting {
            sky_light: Some([0.115, 0.115, 0.24]),
            ..night
        };
        for lighting in [mako_render::Lighting::FULL, modern, night, night] {
            state.set(lighting);
            for (sky, block) in [(15, 0), (0, 0), (7, 14), (15, 15), (0, 15), (20, 3)] {
                let first = state.levels(sky, block);
                assert_eq!(first, state.levels(sky, block));
                assert_eq!(first, lighting.against_day(sky, block), "{sky} {block}");
            }
        }
        assert!(state.levels(15, 0).0 < LightingState::default().levels(15, 0).0);
    }
}
