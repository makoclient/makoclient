//! The passive and neutral mobs (horses, cats, fish, golems, ...): models from
//! `mako_render::v774::passive_models`, drawn with layered, variant-dependent textures that are
//! loaded from the player's jar on demand into a small region of the entity sheet.
//!
//! The region sits behind every other cell (banners last) and starts on a row, so the sniffer's
//! 192 x 192 texture can take a 2 x 2 block of cells; everything else shares the other cells:
//! textures up to 64 x 64 take a quarter of a cell, bigger ones a whole cell. A texture stays
//! while it was used within the last frames; the cell with the oldest use is replaced.

use glam::{Mat4, Vec3};
use mako_assets::{Image, decode_png};
use mako_render::v774::passive_models::{BASE, CAT_NAMES, PModel, WOLF_NAMES};
use mako_render::v774::{
    DRAGON_DISSOLVE, DRAGON_EYES, DRAGON_EYES_AT, DRAGON_TEX_SIZE, DRAGON_TEXTURE, DragonPose,
    EntityMeshV774, Look, MAX_PARTS, MobPose, MobQuad, SHEET_SLOTS, drop_lower_lip, is_dragon,
    keep_dragon_eyes, pose_dragon, state_model,
};
use mako_world_v774::Entity;
use mako_world_v774::World;
use mako_world_v774::flight::dragon_sits;
use rustc_hash::{FxHashMap, FxHashSet};

use super::visibility::Body;
use super::{EntitiesV774Client, EntityScene, dragon_slot, entity_in_water};
use crate::v774_game::banners::{RING_SLOTS as BANNER_SLOTS, banner_start};

/// Cells with four 64 x 64 quarters each.
const SMALL_CELLS: usize = 8;
/// Cells that hold one texture of up to 128 x 128.
const BIG_CELLS: usize = 20;
const CELL: u32 = 128;
const QUARTER: u32 = 64;
/// Slots of the region: two sheet rows.
const REGION_SLOTS: u16 = 32;
const COLUMNS: u16 = 16;

/// The first cell of the region, a row start behind the banner ring.
pub fn region_start() -> u16 {
    (banner_start() + BANNER_SLOTS as u16).div_ceil(COLUMNS) * COLUMNS
}

/// The first cell after the region.
pub fn region_end() -> u16 {
    region_start() + REGION_SLOTS
}

/// Whether the region fits in the sheet (it is switched off when other cells grew into it).
pub fn region_fits() -> bool {
    usize::from(region_start() + REGION_SLOTS) <= usize::from(SHEET_SLOTS)
}

/// The slot of the `index`-th cell outside the sniffer block.
fn pool_slot(index: usize) -> u16 {
    let start = region_start();
    if index < 14 {
        start + 2 + index as u16
    } else {
        start + COLUMNS + 2 + (index - 14) as u16
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Placement {
    slot: u16,
    /// Where the texture starts inside its cell, in texels; before it for the dragon's eyes, of
    /// which only a part is loaded.
    shift: [i32; 2],
    size: [u32; 2],
}

/// The dragon's texture has cells of its own, which dragon heads use too.
fn fixed_placement(path: &str) -> Option<Placement> {
    (path == DRAGON_TEXTURE).then(|| Placement {
        slot: dragon_slot(),
        shift: [0, 0],
        size: DRAGON_TEX_SIZE,
    })
}

/// The dragon's texture and the one whose alpha says when each of its texels goes.
struct Dissolving {
    skin: Image,
    order: Image,
}

/// Stands for the dragon's texture with holes, in the sniffer's cells.
const DISSOLVED: &str = "dissolved dragon";
/// How long a dragon dies, in ticks: a texel is gone once its alpha in `dragon_exploding.png` is
/// under the share of this that has passed. Drawn over two real frames with every other limit, 62
/// and 126 of 255 fit best at 48.8 and 98.7 ticks (`1.21.11-shots-newmobs/dragon_die`).
const DYING_TICKS: f32 = 200.0;

#[derive(Default)]
struct Textures {
    resident: FxHashMap<&'static str, Placement>,
    small: Vec<Option<(&'static str, u64)>>,
    small_pixels: Vec<Vec<u8>>,
    big: Vec<Option<(&'static str, u64)>>,
    sniffer: Option<(&'static str, u64)>,
    dissolving: Option<Dissolving>,
    /// How much of the dragon in the sniffer's cells is gone, of 255.
    dissolved: u8,
    failed: FxHashSet<&'static str>,
    uploads: Vec<(u16, Image)>,
    frame: u64,
}

impl Textures {
    fn begin(&mut self) {
        self.frame += 1;
        if self.small.is_empty() {
            self.small = vec![None; SMALL_CELLS * 4];
            self.small_pixels = vec![Vec::new(); SMALL_CELLS];
            self.big = vec![None; BIG_CELLS];
        }
    }

    fn touch(&mut self, path: &'static str, placement: Placement) {
        let frame = self.frame;
        let entry = if placement.size == [192, 192] {
            Some(&mut self.sniffer)
        } else if placement.size[0] <= QUARTER && placement.size[1] <= QUARTER {
            let cell = usize::from(placement.slot - pool_slot(0));
            let _ = cell;
            self.small
                .iter_mut()
                .find(|e| e.as_ref().is_some_and(|(p, _)| *p == path))
        } else {
            self.big
                .iter_mut()
                .find(|e| e.as_ref().is_some_and(|(p, _)| *p == path))
        };
        if let Some(Some((_, used))) = entry {
            *used = frame;
        }
    }

    /// Puts the dragon's texture without the texels that are gone into the sniffer's cells, unless a
    /// sniffer is in view.
    fn dissolve(&mut self, share: f32, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) {
        let frame = self.frame;
        let gone = (share.clamp(0.0, 1.0) * 255.0) as u8;
        let held = self.sniffer.is_some_and(|(path, _)| path == DISSOLVED);
        if held && self.dissolved == gone {
            self.sniffer = Some((DISSOLVED, frame));
            return;
        }
        if self.failed.contains(DISSOLVED)
            || !held && self.sniffer.is_some_and(|(_, used)| used >= frame)
        {
            return;
        }
        if self.dissolving.is_none() {
            let mut load = |path| {
                read(path)
                    .and_then(|bytes| decode_png(&bytes).ok())
                    .filter(|image| [image.width, image.height] == DRAGON_TEX_SIZE)
            };
            let (Some(skin), Some(order)) = (load(DRAGON_TEXTURE), load(DRAGON_DISSOLVE)) else {
                self.failed.insert(DISSOLVED);
                return;
            };
            self.dissolving = Some(Dissolving { skin, order });
        }
        let Some(Dissolving { skin, order }) = &self.dissolving else {
            return;
        };
        let mut left = skin.clone();
        let (texels, _) = left.rgba.as_chunks_mut::<4>();
        let (orders, _) = order.rgba.as_chunks::<4>();
        for (texel, order) in texels.iter_mut().zip(orders) {
            if order[3] < gone {
                texel[3] = 0;
            }
        }
        let start = region_start();
        for (slot, x, y) in [
            (start, 0, 0),
            (start + 1, CELL, 0),
            (start + COLUMNS, 0, CELL),
            (start + COLUMNS + 1, CELL, CELL),
        ] {
            self.uploads.push((slot, crop(&left, x, y, CELL, CELL)));
        }
        if let Some((old, _)) = self.sniffer.replace((DISSOLVED, frame)) {
            self.resident.remove(old);
        }
        self.dissolved = gone;
        self.resident.insert(
            DISSOLVED,
            Placement {
                slot: start,
                shift: [0, 0],
                size: DRAGON_TEX_SIZE,
            },
        );
    }

    fn get(&self, path: &'static str) -> Option<Placement> {
        fixed_placement(path).or_else(|| self.resident.get(path).copied())
    }

    /// Makes `path` resident, loading it with `read` when it is not.
    fn ensure(
        &mut self,
        path: &'static str,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Option<Placement> {
        if let Some(placement) = fixed_placement(path) {
            return Some(placement);
        }
        if let Some(placement) = self.resident.get(path).copied() {
            self.touch(path, placement);
            return Some(placement);
        }
        if self.failed.contains(path) {
            return None;
        }
        let image = read(path).and_then(|bytes| decode_png(&bytes).ok());
        let Some(mut image) = image else {
            self.failed.insert(path);
            return None;
        };
        let eyes = path == DRAGON_EYES;
        if eyes {
            if [image.width, image.height] != DRAGON_TEX_SIZE {
                self.failed.insert(path);
                return None;
            }
            let [x, y] = DRAGON_EYES_AT;
            image = crop(&image, x, y, CELL, CELL);
        }
        let size = [image.width, image.height];
        let frame = self.frame;
        if size == [192, 192] {
            if self.sniffer.is_some_and(|(_, used)| used >= frame) {
                return None;
            }
            if let Some((old, _)) = self.sniffer.take() {
                self.resident.remove(old);
            }
            let start = region_start();
            // The four tiles of the texture: 128 x 128, 64 x 128, 128 x 64 and 64 x 64.
            for (slot, x, y, w, h) in [
                (start, 0, 0, 128, 128),
                (start + 1, 128, 0, 64, 128),
                (start + COLUMNS, 0, 128, 128, 64),
                (start + COLUMNS + 1, 128, 128, 64, 64),
            ] {
                self.uploads.push((slot, crop(&image, x, y, w, h)));
            }
            self.sniffer = Some((path, frame));
            let placement = Placement {
                slot: start,
                shift: [0, 0],
                size,
            };
            self.resident.insert(path, placement);
            return Some(placement);
        }
        if size[0] == 0 || size[1] == 0 || size[0] > CELL || size[1] > CELL {
            self.failed.insert(path);
            return None;
        }
        let placement = if size[0] <= QUARTER && size[1] <= QUARTER {
            let index = (0..self.small.len())
                .filter(|&i| self.small[i].is_none_or(|(_, used)| used < frame))
                .min_by_key(|&i| self.small[i].map_or(0, |(_, used)| used))?;
            if let Some((old, _)) = self.small[index].take() {
                self.resident.remove(old);
            }
            let cell = index / 4;
            let shift = [
                (index % 2) as u32 * QUARTER,
                (index / 2 % 2) as u32 * QUARTER,
            ];
            let pixels = &mut self.small_pixels[cell];
            if pixels.is_empty() {
                pixels.resize((CELL * CELL * 4) as usize, 0);
            }
            for row in 0..QUARTER {
                let at = (((shift[1] + row) * CELL + shift[0]) * 4) as usize;
                pixels[at..at + (QUARTER * 4) as usize].fill(0);
            }
            for row in 0..size[1] {
                let from = (row * size[0] * 4) as usize;
                let to = (((shift[1] + row) * CELL + shift[0]) * 4) as usize;
                let len = (size[0] * 4) as usize;
                pixels[to..to + len].copy_from_slice(&image.rgba[from..from + len]);
            }
            let slot = pool_slot(cell);
            self.uploads.push((
                slot,
                Image {
                    width: CELL,
                    height: CELL,
                    rgba: pixels.clone(),
                },
            ));
            self.small[index] = Some((path, frame));
            Placement {
                slot,
                shift: shift.map(|v| v as i32),
                size,
            }
        } else {
            let index = (0..self.big.len())
                .filter(|&i| self.big[i].is_none_or(|(_, used)| used < frame))
                .min_by_key(|&i| self.big[i].map_or(0, |(_, used)| used))?;
            if let Some((old, _)) = self.big[index].take() {
                self.resident.remove(old);
            }
            let slot = pool_slot(SMALL_CELLS + index);
            self.uploads.push((slot, image));
            self.big[index] = Some((path, frame));
            if eyes {
                Placement {
                    slot,
                    shift: DRAGON_EYES_AT.map(|v| -(v as i32)),
                    size: DRAGON_TEX_SIZE,
                }
            } else {
                Placement {
                    slot,
                    shift: [0, 0],
                    size,
                }
            }
        };
        self.resident.insert(path, placement);
        Some(placement)
    }
}

fn crop(image: &Image, x: u32, y: u32, w: u32, h: u32) -> Image {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h {
        let at = (((y + row) * image.width + x) * 4) as usize;
        rgba.extend_from_slice(&image.rgba[at..at + (w * 4) as usize]);
    }
    Image {
        width: w,
        height: h,
        rgba,
    }
}

/// The passive or vehicle model of the entity type `name`.
pub fn model_of(name: &str) -> Option<&'static PModel> {
    mako_render::v774::passive_model(name)
        .or_else(|| mako_render::v774::vehicle_model(name).map(|(model, _)| model))
}

/// How far each paddle of a boat has rowed, in radians, and the age it was last advanced at.
#[derive(Debug, Clone, Copy, Default)]
struct Rowing {
    time: [f32; 2],
    age: f32,
}

/// The rowing time gained a tick while a paddle is in the water.
const ROW_STEP: f32 = std::f32::consts::PI / 8.0;

/// How far a minecart leans (degrees, nose up positive) on the rail under it: the real client
/// tilts a cart with the rail's slope (the entity's own pitch stays 0), 45 degrees on an
/// ascending rail, toward the way the cart faces.
fn rail_lean(view: Option<&mako_physics_v774::WorldCollider<'_>>, at: [f64; 3], yaw: f32) -> f32 {
    let Some(view) = view else {
        return 0.0;
    };
    let (x, z) = (at[0].floor() as i32, at[2].floor() as i32);
    let y = at[1].floor() as i32;
    for y in [y, y - 1] {
        let Some(state) = view.world.block(x, y, z) else {
            continue;
        };
        if !view
            .registry
            .short_name(state)
            .is_some_and(|name| name.ends_with("rail"))
        {
            continue;
        }
        let uphill = match view.registry.property(state, "shape") {
            Some("ascending_east") => [1.0, 0.0],
            Some("ascending_west") => [-1.0, 0.0],
            Some("ascending_north") => [0.0, -1.0],
            Some("ascending_south") => [0.0, 1.0],
            _ => return 0.0,
        };
        let (sin, cos) = yaw.to_radians().sin_cos();
        let facing = -sin * uphill[0] + cos * uphill[1];
        return if facing >= 0.0 { 45.0 } else { -45.0 };
    }
    0.0
}

#[derive(Default)]
pub struct Passive {
    rowing: FxHashMap<i32, Rowing>,
    textures: Textures,
    /// (rider, mount) pairs of this frame.
    riders: Vec<(i32, i32)>,
    quads: Vec<MobQuad>,
    mats: Option<Box<[Mat4; MAX_PARTS]>>,
}

impl Passive {
    /// Lists who rides what; call once per frame (the list is reused).
    pub fn collect_riders(&mut self, world: &World) {
        self.riders.clear();
        for entity in world.entities.iter() {
            for &rider in &entity.passengers {
                self.riders.push((rider, entity.id));
            }
        }
    }

    /// The mount of `rider`, when it has one this frame.
    pub fn mount_of(&self, rider: i32) -> Option<i32> {
        self.riders
            .iter()
            .find(|(r, _)| *r == rider)
            .map(|&(_, vehicle)| vehicle)
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.textures.uploads.drain(..)
    }
}

/// The equipment slot of body armour, carpets and harnesses.
const BODY_SLOT: u8 = 6;

/// The `body_item` of a body item worn by the mob `short`: horse armour 1 (leather) to 6 (copper),
/// nautilus armour 1 (iron) to 5 (copper), or a llama's carpet or happy ghast's harness 8 plus the
/// dye index.
fn body_item_of(short: &str, item: &str) -> u8 {
    const NAUTILUS_ARMOUR: [&str; 5] = [
        "iron_nautilus_armor",
        "golden_nautilus_armor",
        "diamond_nautilus_armor",
        "netherite_nautilus_armor",
        "copper_nautilus_armor",
    ];
    const ARMOUR: [&str; 6] = [
        "leather_horse_armor",
        "iron_horse_armor",
        "golden_horse_armor",
        "diamond_horse_armor",
        "netherite_horse_armor",
        "copper_horse_armor",
    ];
    const DYES: [&str; 16] = [
        "white",
        "orange",
        "magenta",
        "light_blue",
        "yellow",
        "lime",
        "pink",
        "gray",
        "light_gray",
        "cyan",
        "purple",
        "blue",
        "brown",
        "green",
        "red",
        "black",
    ];
    let armour: &[&str] = match short {
        "nautilus" | "zombie_nautilus" => &NAUTILUS_ARMOUR,
        _ => &ARMOUR,
    };
    if short == "wolf" {
        return u8::from(item == "wolf_armor");
    }
    if let Some(i) = armour.iter().position(|a| *a == item) {
        return i as u8 + 1;
    }
    let dyed = if short == "happy_ghast" {
        "_harness"
    } else {
        "_carpet"
    };
    item.strip_suffix(dyed)
        .and_then(|dye| DYES.iter().position(|d| *d == dye))
        .map_or(0, |i| i as u8 + 8)
}

/// The share of its health a living entity has lost, 0 while the server says nothing of it.
fn wounds(world: &World, entity: &Entity) -> f32 {
    use mako_protocol::v774::metadata::EntityDataValue;
    let most = world
        .registries
        .id("minecraft:attribute", "minecraft:max_health")
        .and_then(|id| entity.attributes.get(&(id as i32)))
        .map(|attribute| attribute.value() as f32);
    match (entity.metadata.get(&9), most) {
        (Some(EntityDataValue::Float(health)), Some(most)) if most > 0.0 && health.is_finite() => {
            (1.0 - health / most).clamp(0.0, 1.0)
        }
        _ => 0.0,
    }
}

/// What the entity data of `entity` says about its look. The indices are those of the 1.21.11
/// entity data of each type, read from the real client's synced data (checklist row).
pub fn look_of(name: &str, world: &World, entity: &Entity) -> Look {
    use mako_protocol::v774::metadata::EntityDataValue as V;
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    let meta = |index: u8| entity.metadata.get(&index);
    let int = |index: u8| match meta(index) {
        Some(V::Int(v)) => Some(*v),
        _ => None,
    };
    let byte = |index: u8| match meta(index) {
        Some(V::Byte(v)) => *v,
        _ => 0,
    };
    let flag = |index: u8| matches!(meta(index), Some(V::Boolean(true)));
    let registry_name = |registry: &str, index: u8| -> Option<&str> {
        let id = match meta(index) {
            Some(
                V::CatVariant(id)
                | V::WolfVariant(id)
                | V::FrogVariant(id)
                | V::PigVariant(id)
                | V::ZombieNautilusVariant(id),
            ) => *id,
            _ => return None,
        };
        world.registries.name(registry, id)
    };
    let mut look = Look::default();
    if let Some((_, wood)) = mako_render::v774::vehicle_model(name) {
        look.variant = wood;
        return look;
    }
    // Equipment slots 6 (body armour or carpet) and 7 (saddle), as the real client sends them.
    let worn = |slot: u8| {
        entity
            .equipment
            .get(&slot)
            .filter(|stack| stack.count > 0 && stack.item_id != 0)
            .and_then(|stack| world.item_name(stack.item_id).map(|name| (name, stack)))
    };
    look.saddled = worn(7).is_some();
    look.ridden = !entity.passengers.is_empty();
    let mut dyed = false;
    if let Some((item, stack)) = worn(BODY_SLOT) {
        let item = item.strip_prefix("minecraft:").unwrap_or(item);
        look.body_item = body_item_of(short, item);
        if let Some(rgb) = stack.added.iter().find_map(|c| match c {
            mako_protocol::v774::slot::DataComponent::DyedColor(rgb) => {
                Some(*rgb as u32 & 0xff_ffff)
            }
            _ => None,
        }) {
            look.body_rgb = rgb;
            dyed = true;
        }
    }
    look.chested = matches!(short, "llama" | "trader_llama" | "donkey" | "mule") && flag(18);
    match short {
        "cat" => {
            // A cat whose variant was never sent has the default one: black (measured).
            look.variant = 1;
            if let Some(name) = registry_name("minecraft:cat_variant", 19) {
                let short = name.strip_prefix("minecraft:").unwrap_or(name);
                look.variant = CAT_NAMES.iter().position(|n| *n == short).unwrap_or(0) as u8;
            }
            let flags = byte(17);
            look.sitting = flags & 1 != 0;
            look.tame = flags & 4 != 0;
            if look.tame {
                look.collar = int(22).unwrap_or(14).clamp(0, 15) as i8;
            }
        }
        "rabbit" => {
            look.variant = match int(17) {
                Some(99) => 7,
                Some(v) => v.clamp(0, 6) as u8,
                None => 0,
            };
        }
        "fox" => {
            look.variant = u8::from(int(17) == Some(1));
            look.sleeping = byte(18) & 0x20 != 0;
            look.sitting = byte(18) & 0x01 != 0;
            look.creeps = byte(18) & 0x04 != 0;
            look.dives = byte(18) & 0x10 != 0;
            look.stuck = byte(18) & 0x40 != 0;
        }
        "bee" => {
            let flags = byte(17);
            look.angry = flags & 0x02 != 0;
            look.flag = flags & 0x08 != 0;
            look.stung = flags & 0x04 != 0;
        }
        "horse" => {
            let v = int(18).unwrap_or(0);
            look.variant = (v & 0xff).clamp(0, 6) as u8;
            look.marking = ((v >> 8) & 0xff).clamp(0, 4) as u8;
        }
        "llama" | "trader_llama" => {
            look.variant = int(20).unwrap_or(0).clamp(0, 3) as u8;
        }
        "camel" | "camel_husk" => {
            // Negative last pose change tick: the camel sits (measured with `LastPoseTick`).
            look.sitting = matches!(meta(19), Some(V::Long(t)) if *t < 0);
        }
        // The pumpkin bit is set by default (measured: the default byte is 0x10).
        "snow_golem" => {
            look.flag = meta(16).is_none_or(|v| matches!(v, V::Byte(b) if b & 0x10 != 0))
        }
        "bat" => look.hanging = byte(16) & 1 != 0,
        "goat" => {
            look.flag = flag(17);
            // Entity data 18 and 19 say which horns the goat still has (both set by default).
            look.horns = u8::from(!matches!(meta(18), Some(V::Boolean(false))))
                | u8::from(!matches!(meta(19), Some(V::Boolean(false)))) << 1;
        }
        "turtle" => look.flag = flag(17),
        "wolf" => {
            if let Some(name) = registry_name("minecraft:wolf_variant", 22) {
                let short = name.strip_prefix("minecraft:").unwrap_or(name);
                look.variant = WOLF_NAMES.iter().position(|n| *n == short).unwrap_or(3) as u8;
            } else {
                look.variant = 3;
            }
            look.tame = byte(17) & 4 != 0;
            look.sitting = byte(17) & 1 != 0;
            look.angry = matches!(meta(21), Some(V::Long(t)) if *t > 0);
            look.flag = dyed;
            look.wounds = wounds(world, entity);
            if look.tame {
                look.collar = int(20).unwrap_or(14).clamp(0, 15) as i8;
            }
        }
        "frog" => {
            // Measured: the variant ids are 0 cold, 1 temperate (default), 2 warm.
            look.variant = match registry_name("minecraft:frog_variant", 17) {
                Some(n) if n.ends_with("cold") => 0,
                Some(n) if n.ends_with("warm") => 2,
                Some(_) => 1,
                None => match meta(17) {
                    Some(V::FrogVariant(0)) => 0,
                    Some(V::FrogVariant(2)) => 2,
                    _ => 1,
                },
            };
        }
        "axolotl" => look.variant = int(17).unwrap_or(0).clamp(0, 4) as u8,
        "pufferfish" => look.puff = int(17).unwrap_or(0).clamp(0, 2) as u8,
        "tropical_fish" => {
            let v = int(17).unwrap_or(0);
            look.variant = u8::from(v & 0xff != 0);
            look.marking = ((v >> 8) & 0xff).clamp(0, 5) as u8;
            look.body_colour = ((v >> 16) & 0xff).clamp(0, 15) as u8;
            look.pattern_colour = ((v >> 24) & 0xff).clamp(0, 15) as u8;
        }
        "mooshroom" => look.variant = u8::from(int(17).unwrap_or(0) != 0),
        "panda" => {
            let main = byte(20);
            let hidden = byte(21);
            let recessive = |g: i8| g == 4 || g == 5;
            look.variant = if recessive(main) && main != hidden {
                0
            } else {
                main.clamp(0, 6) as u8
            };
        }
        "pig" => {
            // Measured: 18 holds the pig variant id (0 cold, 1 temperate, 2 warm).
            look.variant = match registry_name("minecraft:pig_variant", 18) {
                Some(n) if n.ends_with("cold") => 0,
                Some(n) if n.ends_with("warm") => 2,
                Some(_) => 1,
                None => match meta(18) {
                    Some(V::PigVariant(0)) => 0,
                    Some(V::PigVariant(2)) => 2,
                    _ => 1,
                },
            };
        }
        "zombie_nautilus" => {
            // Measured: 1 is `warm`, the one with corals.
            look.variant = match registry_name("minecraft:zombie_nautilus_variant", 20) {
                Some(n) => u8::from(n.ends_with("warm")),
                None => u8::from(matches!(meta(20), Some(V::ZombieNautilusVariant(1)))),
            };
        }
        "copper_golem" => {
            look.variant = match meta(16) {
                Some(V::WeatheringCopperGolemState(v)) => (*v).clamp(0, 3) as u8,
                _ => 0,
            };
        }
        "strider" => look.flag = flag(18),
        "armadillo" => {
            look.flag = matches!(meta(17), Some(V::ArmadilloState(1 | 2)));
        }
        "parrot" => {
            look.variant = int(19).unwrap_or(0).clamp(0, 4) as u8;
            look.sitting = byte(17) & 1 != 0;
        }
        _ => {}
    }
    look
}

fn is_baby(name: &str, entity: &Entity) -> bool {
    mako_world_v774::sizes::baby_metadata_index(name).is_some_and(|index| {
        matches!(
            entity.metadata.get(&index),
            Some(mako_protocol::v774::metadata::EntityDataValue::Boolean(
                true
            ))
        )
    })
}

impl EntitiesV774Client {
    /// Loads the textures the passive mobs within `range` of `center` need.
    pub fn prepare_passive(
        &mut self,
        world: &World,
        center: [f64; 3],
        range: f64,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        if !region_fits() {
            return;
        }
        self.passive.textures.begin();
        for entity in world.entities.iter() {
            let Some(name) = world.entity_name(entity.id) else {
                continue;
            };
            let Some(model) = model_of(name) else {
                continue;
            };
            let distance: f64 = entity
                .position
                .iter()
                .zip(center)
                .map(|(a, b)| (a - b) * (a - b))
                .sum();
            if distance > range * range {
                continue;
            }
            if is_dragon(model)
                && let Some(age) = self.motions.dying(entity.id)
            {
                self.passive.textures.dissolve(age / DYING_TICKS, read);
            }
            let look = look_of(name, world, entity);
            let model = state_model(model, &look, is_baby(name, entity));
            for layer in model.layers_of(&look).as_slice() {
                let _ = self.passive.textures.ensure(layer.path, read);
            }
        }
    }

    pub fn drain_passive_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.passive.drain_uploads()
    }

    /// Draws one passive mob; false when its textures are not loaded yet.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_passive(
        &mut self,
        scene: &EntityScene<'_>,
        entity: &Entity,
        name: &str,
        model: &'static PModel,
        motion: &mako_world_v774::EntityPose,
        position: Vec3,
        brightness: f32,
        body: Body,
        mesh: &mut EntityMeshV774,
    ) {
        if !region_fits() {
            return;
        }
        let world = scene.world;
        let mut look = look_of(name, world, entity);
        let swimming_water = scene
            .water
            .as_ref()
            .is_some_and(|blocks| entity_in_water(blocks, motion.position));
        let mood = self.motions.mood(entity.id);
        (look.creep, look.ask, look.ram, look.hop) = (mood.creep, mood.ask, mood.ram, mood.hop);
        look.flap = mood.flap;
        look.paddle = self.pictures as f32 * 0.937;
        (look.lie, look.lie_tail, look.relax) = (mood.lie, mood.lie_tail, mood.relax);
        let baby = is_baby(name, entity);
        let model = state_model(model, &look, baby);
        let upside_down = super::upside_down(world, entity, name);
        let pose = MobPose {
            position,
            body_yaw: motion.body_yaw,
            // The head turns the other way on an upside-down body.
            head_yaw: if upside_down {
                -motion.head_yaw
            } else {
                motion.head_yaw
            },
            head_pitch: if upside_down {
                -motion.pitch
            } else {
                motion.pitch
            },
            upside_down: if upside_down {
                crate::v774_server_hud::entity_height(name, entity) as f32 + 0.1
            } else {
                0.0
            },
            limb_swing: motion.limb_swing,
            limb_amount: motion.limb_amount,
            age: motion.age,
            swing: motion.swing,
            swing_off_hand: motion.swing_off_hand,
            on_ground: entity.on_ground,
            swim_in_water: swimming_water,
            baby,
            scale: self.attribute_scale(entity),
            ..MobPose::default()
        };
        let vehicle = mako_render::v774::is_vehicle(model).then(|| {
            let flag = |index: u8| {
                matches!(
                    entity.metadata.get(&index),
                    Some(mako_protocol::v774::metadata::EntityDataValue::Boolean(
                        true
                    ))
                )
            };
            let rowing = self.passive.rowing.entry(entity.id).or_default();
            let ticks = (motion.age - rowing.age).clamp(0.0, 4.0);
            rowing.age = motion.age;
            for (time, paddled) in rowing.time.iter_mut().zip([flag(11), flag(12)]) {
                *time = if paddled {
                    *time + ticks * row_step()
                } else {
                    0.0
                };
            }
            mako_render::v774::VehiclePose {
                position,
                yaw: self
                    .motions
                    .sample_yaw(entity.id)
                    .unwrap_or(motion.body_yaw),
                pitch: if model.name.ends_with("minecart") {
                    rail_lean(scene.water.as_ref(), motion.position, motion.body_yaw)
                } else {
                    motion.pitch
                },
                rowing: rowing.time,
                offset: super::vehicles::display_offset(name, entity),
            }
        });
        if name.ends_with("mooshroom") {
            // A baby mooshroom grows no mushrooms.
            look.flag = baby;
        }
        let mats = self
            .passive
            .mats
            .get_or_insert_with(|| Box::new([Mat4::IDENTITY; MAX_PARTS]));
        let flight = self.motions.flight(entity.id).filter(|_| is_dragon(model));
        match (&vehicle, flight) {
            (Some(vehicle), _) => mako_render::v774::pose_vehicle(model, vehicle, mats),
            (None, Some(flight)) => {
                let flight = flight.sample(self.motions.partial());
                let pose = DragonPose {
                    position,
                    flap: flight.flap,
                    sitting: dragon_sits(entity),
                    trail: flight.trail,
                };
                pose_dragon(&pose, mats);
            }
            (None, None) => model.pose_parts(&pose, &look, mats),
        }
        if vehicle.is_some()
            && let Some(opening) = mako_render::v774::hull_opening(model, mats)
        {
            mesh.push_water_mask(opening);
        }
        // A dying dragon does not turn red (`1.21.11-shots-newmobs/dragon_die`).
        let hurt = if is_dragon(model) {
            self.motions
                .get(entity.id)
                .is_some_and(|m| m.hurt_time() > 0)
        } else {
            motion.hurt
        };
        let dying = is_dragon(model) && self.motions.dying(entity.id).is_some();
        let layers = model.layers_of(&look);
        // Only recorded on a wolf (`1.21.11-shots-wolf-armour`).
        let glints = name == "minecraft:wolf"
            && entity.equipment.get(&BODY_SLOT).is_some_and(|stack| {
                !stack.is_empty() && crate::v774_hud::glints(stack, &world.registries)
            });
        for (index, layer) in layers.as_slice().iter().enumerate() {
            // A dying dragon's eyes no longer glow (`1.21.11-shots-dragon2/die_front`).
            if dying && layer.emissive {
                continue;
            }
            let see_through = body == Body::SeeThrough && index == 0;
            // Not drawn, but part of the outline: a mooshroom's mushrooms, a snow golem's pumpkin.
            let bare = body != Body::Shown && !layer.is_worn();
            if bare && !see_through && !mesh.has_outline() {
                continue;
            }
            let textures = &self.passive.textures;
            let dissolved = if dying { textures.get(DISSOLVED) } else { None };
            let Some(placement) = dissolved.or_else(|| textures.get(layer.path)) else {
                continue;
            };
            model.emit(
                mats,
                layer.mask,
                layer.grow,
                layer.tex_size,
                &mut self.passive.quads,
            );
            let eye = scene.camera.eye_offset();
            if model.two_sided {
                drop_lower_lip(&mut self.passive.quads, eye);
            }
            // A thin part (a fin, a wing, a bristle) is lit as the side that is seen
            // (`1.21.11-model-moves/a_fish_*`, oracle run 52124889723).
            PModel::face_eye(&mut self.passive.quads, eye);
            if glints && layer.is_worn() {
                mesh.push_armour_glint(&self.passive.quads, super::glint_slot());
            }
            let shift = [
                placement.shift[0] as f32 / placement.size[0] as f32,
                placement.shift[1] as f32 / placement.size[1] as f32,
            ];
            if shift != [0.0, 0.0] {
                for quad in &mut self.passive.quads {
                    for uv in &mut quad.uvs {
                        uv[0] += shift[0];
                        uv[1] += shift[1];
                    }
                }
            }
            if see_through {
                let light = if layer.emissive { 1.0 } else { brightness };
                mesh.push_see_through(&self.passive.quads, placement.slot, placement.size, light);
            }
            if bare {
                mesh.push_outline_only(&self.passive.quads, false, placement.slot, placement.size);
            } else if layer.emissive {
                if is_dragon(model) {
                    keep_dragon_eyes(&mut self.passive.quads);
                }
                mesh.push_emissive(&self.passive.quads, placement.slot, placement.size);
            } else {
                if layer.is_hidden_by_see_through() {
                    mesh.toggle_worn();
                }
                mesh.push_tinted(
                    &self.passive.quads,
                    false,
                    placement.slot,
                    placement.size,
                    brightness,
                    hurt && !layer.is_worn(),
                    layer.tint,
                );
                if layer.is_hidden_by_see_through() {
                    mesh.toggle_worn();
                }
            }
        }
        let _ = BASE;
        if let Some(vehicle) = &vehicle
            && let Some(block) = super::vehicles::content(name, entity)
        {
            let matrix = mako_render::v774::vehicles::content_matrix(vehicle);
            if let Some(left) = self.falling.cart_fuse(entity.id) {
                // A lit cart's TNT grows from the block's corner, not around its middle
                // (`1.21.11-shots-tnt-falling/t04_cart_lit`).
                let grown =
                    matrix * Mat4::from_scale(Vec3::splat(mako_render::v774::primed::swell(left)));
                let white = mako_render::v774::primed::flashes(left);
                self.dropped
                    .draw_primed(None, grown, [brightness; 3], white, mesh);
            } else {
                self.dropped.draw_sprite(&block, matrix, brightness, mesh);
            }
        }
        // A leaning cart would show its flat shadow in mid-air.
        if !entity.is_invisible() && vehicle.as_ref().is_none_or(|v| v.pitch == 0.0) {
            let short = name.strip_prefix("minecraft:").unwrap_or(name);
            let radius = match super::shadow_size::recorded(short, baby) {
                Some(radius) => radius,
                None if short == "pufferfish" => super::shadow_size::pufferfish(look.puff),
                None if baby => model.shadow * 0.5,
                None => model.shadow,
            };
            let shadow = super::Shadow {
                feet: position.as_dvec3() + scene.camera.render_origin().as_dvec3(),
                radius: radius * pose.scale,
                strength: 1.0,
            };
            super::push_shadow(
                shadow,
                scene.camera,
                scene.water.as_ref(),
                &mut self.shadow_boxes,
                mesh,
            );
        }
    }
}

/// The rowing time gained a tick; the dev builds read `MAKO_ROW_STEP` to fit it to real frames.
fn row_step() -> f32 {
    #[cfg(feature = "dev")]
    if let Some(step) = std::env::var("MAKO_ROW_STEP")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        return step;
    }
    ROW_STEP
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_passive_region_fits_in_the_entity_sheet() {
        // The region switches itself off when other cells grow into it; that must not happen
        // silently, or every passive mob disappears.
        assert!(
            region_fits(),
            "region {}..{} past {SHEET_SLOTS}",
            region_start(),
            region_start() + REGION_SLOTS
        );
    }
}
