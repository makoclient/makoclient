//! The passive and neutral mobs (horses, cats, fish, golems, ...): models from
//! `mako_render::v774::passive_models`, drawn with layered, variant-dependent textures that are
//! loaded from the player's jar on demand into the shared rows of the entity sheet (`sheet_pool`).

use glam::{Mat4, Vec3};
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_render::v774::farm_animals;
use mako_render::v774::passive_models::{BASE, CAT_NAMES, PModel, WOLF_NAMES};
use mako_render::v774::{
    AxolotlLook, DragonPose, EntityMeshV774, Look, MAX_PARTS, MobPose, MobQuad, PandaLook,
    drop_lower_lip, is_dragon, keep_dragon_eyes, pose_dragon, state_model,
};
use mako_world_v774::Entity;
use mako_world_v774::World;
use mako_world_v774::flight::dragon_sits;
use rustc_hash::FxHashMap;

use super::kinds::ById;
use super::mob_textures::{DISSOLVED, Textures};
use super::visibility::Body;
use super::{EntitiesV774Client, EntityScene, entity_in_water, holders};
use crate::v774_game::sheet_pool::{DECORATION, SheetPool, Upload};

/// The name that lets the wool of a sheep go through all colours.
const RAINBOW: &str = "jeb_";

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
    /// The whole ticks of its age when the server last said how long it rocks after a blow.
    told: f32,
}

/// The ticks a boat or a minecart still rocks after a blow, the way of it and the damage, in the
/// entity data.
const META_ROCKS: u8 = 8;
const META_ROCKS_TO: u8 = 9;
const META_ROCK_DAMAGE: u8 = 10;

/// How far a blow has rocked a vehicle `past` ticks after the server said so. Both numbers go down
/// by one a tick until the server says others.
fn rock_of(entity: &Entity, past: f32) -> f32 {
    let number = |index: u8| match entity.metadata.get(&index) {
        Some(EntityDataValue::Int(value)) => *value,
        _ => 0,
    };
    let damage = match entity.metadata.get(&META_ROCK_DAMAGE) {
        Some(EntityDataValue::Float(value)) if value.is_finite() => *value,
        _ => return 0.0,
    };
    let left = number(META_ROCKS) as f32 - past;
    mako_render::v774::vehicles::rock_angle(left, damage - past, number(META_ROCKS_TO))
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
    pub(super) textures: Textures,
    models: ById<Option<&'static PModel>>,
    /// The mount of each rider this frame.
    riders: FxHashMap<i32, i32>,
    quads: Vec<MobQuad>,
    mats: Option<Box<[Mat4; MAX_PARTS]>>,
}

impl Passive {
    /// Where the textures of the mobs and the pictures of paintings lie on the sheet.
    pub fn textures(&mut self) -> &mut Textures {
        &mut self.textures
    }

    /// Lists who rides what; call once per frame (the list is reused). `aboard` ride the own player,
    /// who is not among the entities.
    pub fn collect_riders(&mut self, world: &World, own: i32, aboard: &[i32]) {
        self.riders.clear();
        self.riders.extend(aboard.iter().map(|rider| (*rider, own)));
        for entity in world.entities.iter() {
            for &rider in &entity.passengers {
                self.riders.entry(rider).or_insert(entity.id);
            }
        }
    }

    /// The server sent data of an entity that is `age` ticks old.
    pub fn data_changed(&mut self, data: &SetEntityData, age: impl FnOnce() -> f32) {
        if data.entries.iter().any(|entry| entry.index == META_ROCKS)
            && let Some(vehicle) = self.rowing.get_mut(&data.entity_id)
        {
            vehicle.told = age().floor();
        }
    }

    /// The mount of `rider`, when it has one this frame.
    pub fn mount_of(&self, rider: i32) -> Option<i32> {
        self.riders.get(&rider).copied()
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, Upload> {
        self.textures.drain_uploads()
    }

    /// Forgets the textures, which come from other packs now.
    pub fn forget_textures(&mut self) {
        self.textures = Textures::default();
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
    // An asset named by the stack itself is called `diamond`, not `diamond_horse_armor`.
    if let Some(i) = armour
        .iter()
        .position(|a| *a == item || a.split_once('_').is_some_and(|(metal, _)| metal == item))
    {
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
pub(super) fn wounds(world: &World, entity: &Entity) -> f32 {
    use mako_protocol::v774::metadata::EntityDataValue;
    let most = world
        .registries
        .id("minecraft:attribute", "minecraft:max_health")
        .and_then(|id| entity.attributes.get(&(id as i32)))
        .map(|health| mako_physics_v774::attribute_value("max_health", health) as f32);
    match (entity.metadata.get(&9), most) {
        (Some(EntityDataValue::Float(health)), Some(most)) if most > 0.0 && health.is_finite() => {
            (1.0 - health / most).clamp(0.0, 1.0)
        }
        _ => 0.0,
    }
}

/// What the entity data of `entity` says about its look at this age of the world. The indices are those
/// of the 1.21.11 entity data of each type, read from the real client's synced data (checklist row).
pub fn look_of(name: &str, world: &World, entity: &Entity, world_age: i64) -> Look {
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
    // The server says until when bees and wolves are angry (`1.21.11-shots-anger`, oracle run 52362720135).
    let angry = |index: u8| matches!(meta(index), Some(V::Long(end)) if *end > world_age);
    let registry_name = |registry: &str, index: u8| -> Option<&str> {
        let id = match meta(index) {
            Some(
                V::CatVariant(id)
                | V::WolfVariant(id)
                | V::FrogVariant(id)
                | V::PigVariant(id)
                | V::CowVariant(id)
                | V::ChickenVariant(id)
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
        look.body_item =
            super::armour::body_item(item, stack).map_or(0, |item| body_item_of(short, &item));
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
            look.angry = angry(18);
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
        "dolphin" => {
            let [x, _, z] = entity.velocity;
            // The real one swims at a motion of 0.01 and rests at 0.001; up and down does not count
            // (`1.21.11-model-dolphin/dolphin_motion`, oracle run 52185968192).
            look.swims = x.hypot(z) > 0.003;
        }
        "wolf" => {
            if let Some(name) = registry_name("minecraft:wolf_variant", 22) {
                let short = name.strip_prefix("minecraft:").unwrap_or(name);
                look.variant = WOLF_NAMES.iter().position(|n| *n == short).unwrap_or(3) as u8;
            } else {
                look.variant = 3;
            }
            look.tame = byte(17) & 4 != 0;
            look.sitting = byte(17) & 1 != 0;
            look.angry = angry(21);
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
        // The kinds are entries of a registry; one this client does not know looks like the common one.
        "cow" | "chicken" => {
            let registry = if short == "cow" {
                "minecraft:cow_variant"
            } else {
                "minecraft:chicken_variant"
            };
            look.variant = match registry_name(registry, 17) {
                Some(kind) if kind.ends_with("cold") => 0,
                Some(kind) if kind.ends_with("warm") => 2,
                _ => 1,
            };
        }
        "sheep" => {
            let wool = byte(17);
            look.variant = wool as u8 & 0x0f;
            look.flag = wool & 0x10 != 0;
            // In motion its colours follow its age (`draw_passive`).
            look.wool = match super::plain_name(entity) {
                Some(RAINBOW) => farm_animals::rainbow_wool(1.0),
                _ => farm_animals::wool(look.variant),
            };
        }
        "shulker" => {
            look.variant = match meta(18) {
                Some(V::Byte(colour @ 0..=15)) => *colour as u8,
                _ => 16,
            };
            if let Some(V::Direction(side @ 0..=5)) = meta(16) {
                look.side = *side as u8;
            }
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
    /// Loads the textures the passive mobs within `range` of `center` need, and the pictures that
    /// [`Self::prepare_hanging`] asked for in this frame.
    pub fn prepare_passive(
        &mut self,
        world: &World,
        center: [f64; 3],
        range: f64,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        let textures = &mut self.passive.textures;
        self.passive.models.begin();
        for entity in world.entities.iter().chain(self.cages.mobs.iter()) {
            let name = || world.entity_kind_name(entity.kind);
            let Some(Some(model)) = self.passive.models.get(entity.kind, name, model_of) else {
                continue;
            };
            let away = entity.position.iter().zip(center);
            let distance: f64 = away.map(|(a, b)| (a - b) * (a - b)).sum();
            if distance > range * range {
                continue;
            }
            // Near mobs keep their textures when there is no room for all.
            let rank = (distance as u32).min(DECORATION - 1);
            let Some(name) = name() else {
                continue;
            };
            let look = look_of(name, world, entity, self.world_age);
            let model = state_model(model, &look, is_baby(name, entity));
            for layer in model.layers_of(&look).as_slice() {
                textures.want(layer.path, layer.tex_size, rank);
            }
            if is_dragon(model)
                && let Some(age) = self.motions.dying(entity.id)
            {
                textures.want_dissolved(age, rank);
            }
        }
        self.want_fine_cells();
        self.passive.textures.load(read);
    }

    /// Loads the textures of the mobs again, from the packs the game has now.
    pub fn forget_passive_textures(&mut self) {
        self.passive.forget_textures();
    }

    /// The part of the sheet where the hands pin their item textures.
    pub fn hand_sheet(&mut self) -> &mut SheetPool {
        &mut self.passive.textures.pool
    }

    pub fn drain_passive_uploads(&mut self) -> std::vec::Drain<'_, Upload> {
        self.passive.drain_uploads()
    }

    /// The game time that animals are drawn at, for those that tell when they began something.
    pub fn set_game_time_of_animals(&mut self, ticks: f64) {
        std::sync::Arc::make_mut(&mut self.motions).set_game_time(ticks);
        self.leashes.game_time = ticks;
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
        let world = scene.world;
        let eye = self.eye(scene);
        let mut look = look_of(name, world, entity, self.world_age);
        let swimming_water = scene
            .water
            .as_ref()
            .is_some_and(|blocks| entity_in_water(blocks, motion.position));
        let mood = self.motions.mood(entity.id);
        (look.creep, look.ask, look.ram, look.hop) = (mood.creep, mood.ask, mood.ram, mood.hop);
        look.flap = mood.flap;
        (look.arms, look.tilt, look.roll) = (mood.arms, mood.tilt, mood.roll);
        (look.idle, look.dash, look.tired) = (mood.idle, mood.dash, mood.tired);
        (look.rears, look.grazes, look.wags) = (mood.rears, mood.grazes, mood.wags);
        look.chews = mood.chews;
        let panda = mood.panda;
        look.panda = PandaLook {
            sits: panda.sits,
            lies: panda.lies,
            curls: panda.curls,
            roll: panda.roll,
            sneeze: panda.sneeze,
            eats: panda.eats,
            sulks: panda.sulks,
        };
        look.axolotl = AxolotlLook {
            dead: mood.axolotl.dead,
            water: mood.axolotl.water,
            ground: mood.axolotl.ground,
            moving: mood.axolotl.moving,
        };
        look.holds = mood.holds;
        if name == "minecraft:copper_golem" {
            let item = entity.equipment.get(&super::dropped::MAIN_HAND);
            look.holds = f32::from(u8::from(item.is_some_and(|stack| !stack.is_empty())));
        }
        if matches!(name, "minecraft:camel" | "minecraft:camel_husk") {
            (look.sitting, look.since_change) = self.motions.camel_rest(entity);
        }
        look.lid = mood.lid;
        look.paddle = self.pictures as f32 * 0.937;
        (look.lie, look.lie_tail, look.relax) = (mood.lie, mood.lie_tail, mood.relax);
        if name == "minecraft:sheep" && super::plain_name(entity) == Some(RAINBOW) {
            look.wool = farm_animals::rainbow_wool(motion.age);
        }
        let baby = is_baby(name, entity);
        let model = state_model(model, &look, baby);
        let upside_down = super::upside_down(world, entity, name);
        let pose = MobPose {
            position,
            body_yaw: if matches!(name, "minecraft:squid" | "minecraft:glow_squid") {
                mood.yaw
            } else {
                motion.body_yaw
            },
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
            fall: motion
                .dying
                .and_then(|ticks| mako_render::v774::death_fall(name, ticks)),
            limb_swing: motion.steps(baby),
            limb_amount: motion.limb_amount,
            age: motion.age,
            swing: motion.swing,
            swing_off_hand: motion.swing_off_hand,
            on_ground: entity.on_ground,
            swim_in_water: swimming_water,
            baby,
            scale: self.attribute_scale(entity)
                * if name == "minecraft:salmon" {
                    mako_physics_v774::grown_factor(name, entity)
                } else {
                    1.0
                },
            ..MobPose::default()
        };
        let vehicle = mako_render::v774::is_vehicle(model).then(|| {
            let flag = |index: u8| {
                matches!(
                    entity.metadata.get(&index),
                    Some(EntityDataValue::Boolean(true))
                )
            };
            let rowing = self.passive.rowing.entry(entity.id).or_insert(Rowing {
                told: motion.age.floor(),
                ..Rowing::default()
            });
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
                // An id is given away again, to one that is younger.
                rock: rock_of(entity, (motion.age - rowing.told).max(0.0)),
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
                let flight = flight.sample(self.motions.partial_of(entity.id));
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
        if holders::has_items(entity) {
            let part = |part: &str| model.part_index(part).map(|i| mats[i]);
            let hold = holders::passive_hold(name, part, &pose, &look);
            if let Some(hold) = hold {
                mesh.toggle_worn();
                self.draw_passive_hold(world, entity, name, hold, brightness, mesh);
                mesh.toggle_worn();
            }
        }
        if let Some(vehicle) = &vehicle
            && let Some(content) = super::vehicles::content(name, entity)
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
                let skull = matches!(content, super::vehicles::Content::State(state)
                    if self.draw_skull_state(state, matrix, entity.uuid, brightness, mesh));
                if !skull {
                    self.dropped.draw_content(content, matrix, brightness, mesh);
                }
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
                // The size of a salmon leaves its shadow as it is.
                radius: if super::grows_shadow(name) {
                    radius * self.attribute_scale(entity)
                } else {
                    radius
                },
                strength: 1.0,
                covered: false,
                moved: glam::DVec3::ZERO,
            };
            super::push_shadow(
                shadow,
                scene.camera,
                &super::Ground {
                    blocks: scene.water.as_ref(),
                    lost: self.sky_lost,
                },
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
    use mako_assets::Image;

    use super::*;
    use crate::v774_game::entities::mob_textures::fixed_placement;
    use crate::v774_game::sheet::Area;
    use crate::v774_game::sheet_pool::{POOL_CELLS, SheetPool};

    const WOODS: [&str; 10] = [
        "oak", "spruce", "birch", "jungle", "acacia", "cherry", "dark_oak", "pale_oak", "mangrove",
        "bamboo",
    ];

    /// The four values the recording gives them, at the world's age of its pictures (`1.21.11-shots-anger`,
    /// oracle run 52362720135). A bee's other flags were once taken for its anger.
    #[test]
    fn bees_and_wolves_are_angry_until_the_time_the_server_names() {
        use mako_protocol::v774::entities::{LpVec3, clientbound::SpawnEntity};
        use mako_protocol::v774::metadata::clientbound::SetEntityData;
        use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};

        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.entities.spawn(&SpawnEntity {
            entity_id: 1,
            uuid: 1,
            kind: 0,
            position: [0.0; 3],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
        let mut angry = |name: &str, index: u8, value: EntityDataValue, world_age: i64| {
            let entries = vec![EntityDataEntry { index, value }];
            let entity_id = 1;
            world
                .entities
                .apply_metadata(&SetEntityData { entity_id, entries });
            look_of(name, &world, world.entities.get(1).unwrap(), world_age).angry
        };
        for (name, index) in [("minecraft:bee", 18), ("minecraft:wolf", 21)] {
            let mut until =
                |end: i64, age: i64| angry(name, index, EntityDataValue::Long(end), age);
            assert!(!until(-1, 62), "{name}");
            assert!(!until(5, 96), "{name}");
            assert!(until(110, 96), "{name}");
            assert!(!until(110, 116), "{name}");
            assert!(until(1_000_000_000, 186), "{name}");
        }
        assert!(!angry("minecraft:bee", 18, EntityDataValue::Long(-1), 0));
        assert!(!angry("minecraft:bee", 17, EntityDataValue::Byte(2), 0));
    }

    /// The server says how long a boat rocks and the client counts on from there
    /// (`1.21.11-vehicle-blows`, oracle run 52878000948).
    #[test]
    fn a_boat_rocks_from_the_tick_of_the_blow() {
        use mako_protocol::v774::entities::{LpVec3, clientbound::SpawnEntity};
        use mako_protocol::v774::metadata::EntityDataEntry;
        let mut store = mako_world_v774::EntityStore::new();
        store.spawn(&SpawnEntity {
            entity_id: 1,
            uuid: 1,
            kind: 0,
            position: [0.0; 3],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
        assert_eq!(rock_of(store.get(1).unwrap(), 0.0), 0.0);
        let data = |entries: &[(u8, EntityDataValue)]| SetEntityData {
            entity_id: 1,
            entries: entries
                .iter()
                .cloned()
                .map(|(index, value)| EntityDataEntry { index, value })
                .collect(),
        };
        let blow = data(&[
            (META_ROCKS, EntityDataValue::Int(10)),
            (META_ROCKS_TO, EntityDataValue::Int(-1)),
            (META_ROCK_DAMAGE, EntityDataValue::Float(10.0)),
        ]);
        store.apply_metadata(&blow);
        let boat = store.get(1).unwrap();
        assert!((rock_of(boat, 1.68) + 6.184).abs() < 0.01);
        assert_eq!(rock_of(boat, 10.0), 0.0);

        let mut passive = Passive::default();
        passive.data_changed(&blow, || panic!("nobody has seen this boat"));
        passive.rowing.insert(1, Rowing::default());
        passive.data_changed(&blow, || 20.4);
        assert_eq!(passive.rowing[&1].told, 20.0);
        let paddles = data(&[(11, EntityDataValue::Boolean(true))]);
        passive.data_changed(&paddles, || 25.0);
        assert_eq!(passive.rowing[&1].told, 20.0);
    }

    /// Every texture that a mob or vehicle can show, with its size.
    fn all_textures() -> Vec<(&'static str, [u32; 2])> {
        let mut looks = vec![Look::default()];
        let each = |set: &dyn Fn(&mut Look, u8), count: u8| {
            (0..count)
                .map(|n| {
                    let mut look = Look::default();
                    set(&mut look, n);
                    look
                })
                .collect::<Vec<_>>()
        };
        looks.extend(each(&|look, n| look.marking = n, 8));
        looks.extend(each(&|look, n| look.body_item = n, 32));
        looks.extend(each(&|look, n| look.puff = n, 3));
        looks.extend(each(&|look, n| look.wounds = f32::from(n) / 10.0, 11));
        for n in 0..16 * 32 {
            let bit = |bit: usize| n >> (bit + 4) & 1 != 0;
            looks.push(Look {
                variant: n as u8 & 15,
                tame: bit(0),
                angry: bit(1),
                flag: bit(2),
                sleeping: bit(3),
                stung: bit(4),
                saddled: bit(3),
                chested: bit(1),
                ridden: bit(2),
                collar: if bit(0) { 14 } else { -1 },
                ..Look::default()
            });
        }
        for marking in 0..8 {
            for variant in 0..16 {
                looks.push(Look {
                    variant,
                    marking,
                    ..Look::default()
                });
            }
        }
        let boats = WOODS.iter().flat_map(|wood| {
            ["boat", "chest_boat", "raft", "chest_raft"]
                .map(|kind| format!("minecraft:{wood}_{kind}"))
        });
        let carts = ["minecraft:minecart", "minecraft:chest_minecart"].map(String::from);
        let mut textures = Vec::new();
        let mut meet = |model: &'static PModel, look: &Look| {
            for baby in [false, true] {
                for layer in state_model(model, look, baby).layers_of(look).as_slice() {
                    textures.push((layer.path, layer.tex_size));
                }
            }
        };
        for name in boats.chain(carts) {
            if let Some((model, variant)) = mako_render::v774::vehicle_model(&name) {
                meet(
                    model,
                    &Look {
                        variant,
                        ..Look::default()
                    },
                );
            }
        }
        for model in mako_render::v774::passive_models::models() {
            for look in &looks {
                meet(model, look);
            }
        }
        textures.sort_unstable();
        textures.dedup_by_key(|(path, _)| *path);
        textures.retain(|(path, _)| fixed_placement(path).is_none());
        textures
    }

    /// All kinds and variants in view at once, in whatever order they come, and then again after others
    /// have been there.
    #[test]
    fn every_kind_and_variant_finds_room_at_once() {
        let textures = all_textures();
        assert!(textures.len() > 170, "{}", textures.len());
        let mut pool = SheetPool::new(Area::Pool.start(), POOL_CELLS);
        let mut state = 7u64;
        for _ in 0..200 {
            let mut order: Vec<usize> = (0..textures.len()).collect();
            for i in (1..order.len()).rev() {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                order.swap(i, (state >> 33) as usize % (i + 1));
            }
            // A few leave, others come, then all are there.
            for shown in [
                &order[..order.len() / 3],
                &order[order.len() / 2..],
                &order[..],
            ] {
                pool.begin();
                for &i in shown {
                    pool.touch(textures[i].0, 0);
                }
                for &i in shown {
                    let (path, size) = textures[i];
                    let there = pool.touch(path, 0) || pool.insert(path, size, 0).is_some();
                    assert!(there, "{path} of {} textures", shown.len());
                }
            }
        }
    }

    fn flat(size: [u32; 2]) -> Vec<u8> {
        let [width, height] = size;
        let rgba = vec![200; (width * height * 4) as usize];
        mako_assets::encode_png(&Image {
            width,
            height,
            rgba,
        })
        .unwrap()
    }

    /// Packs with every texture in one, two, four or eight times the size, everything in view.
    #[test]
    fn no_pack_takes_a_mob_its_body() {
        let all = all_textures();
        let files: FxHashMap<&str, Vec<u8>> = all
            .iter()
            .enumerate()
            .map(|(i, &(path, size))| {
                let times = [1, 2, 4, 3, 2, 4, 8][i % 7];
                (path, flat(size.map(|side| (side * times).min(1024))))
            })
            .collect();
        let mut textures = Textures::default();
        let mut reads = 0;
        let mut last = 0;
        let mut there = vec![false; all.len()];
        for frame in 0..900 {
            textures.begin();
            for (i, &(path, size)) in all.iter().enumerate() {
                textures.want(path, size, (i * i) as u32);
            }
            textures.load(&mut |path| {
                (reads, last) = (reads + 1, frame);
                files.get(path).cloned()
            });
            for (there, &(path, _)) in there.iter_mut().zip(&all) {
                let now = textures.get(path).is_some();
                assert!(now || !*there, "{path} is gone in frame {frame}");
                *there = now;
            }
        }
        let lost: Vec<_> = all
            .iter()
            .zip(&there)
            .filter(|(_, there)| !**there)
            .collect();
        assert!(lost.is_empty(), "{lost:?}");
        assert!(last < 800, "still reading in frame {last}, {reads} reads");
        // The nearest are as fine as the pack has them, up to the largest size there is.
        for (i, &(path, size)) in all.iter().enumerate().take(4) {
            let times = [1, 2, 4, 3][i];
            assert_eq!(
                textures.get(path).unwrap().size,
                size.map(|side| side * times)
            );
        }
        // Then only a few are left in view, and get finer.
        for _ in 0..600 {
            textures.begin();
            for &(path, size) in all.iter().skip(100).take(7) {
                textures.want(path, size, 9);
            }
            textures.load(&mut |path| files.get(path).cloned());
        }
        for (i, &(path, size)) in all.iter().enumerate().skip(100).take(7) {
            let times = [1, 2, 4, 3, 2, 4, 8][i % 7];
            let file = size.map(|side| (side * times).min(1024));
            let shrunk = file[0].max(file[1]).div_ceil(256);
            assert_eq!(
                textures.get(path).unwrap().size,
                file.map(|side| side / shrunk)
            );
        }
    }

    /// The finer copies for the mobs with cells of their own get what room is left, and no more.
    #[test]
    fn finer_copies_take_no_mob_its_body() {
        let all = all_textures();
        // Another name would be taken for a painting.
        assert!(all.iter().all(|(path, _)| path.starts_with("assets/")));
        let copies: Vec<String> = (0..150).map(|n| format!("assets/zombie {n}")).collect();
        let sizes: FxHashMap<&str, [u32; 2]> =
            all.iter().map(|&(path, size)| (path, size)).collect();
        let mut textures = Textures::default();
        let mut last = 0;
        // Everything is in view, then only the copies are, then all of it again.
        for frame in 0..2400 {
            textures.begin();
            let bodies = !(900..1500).contains(&frame);
            if bodies {
                for (i, &(path, size)) in all.iter().enumerate() {
                    textures.want(path, size, (i * i) as u32);
                }
            }
            for (i, path) in copies.iter().enumerate() {
                textures.want_copy(path, [64, 64], (i * i) as u32);
            }
            textures.load(&mut |path| {
                last = frame;
                Some(match sizes.get(path) {
                    Some(size) => flat(size.map(|side| side * 2)),
                    None => flat([256, 256]),
                })
            });
            if bodies && (frame == 899 || frame > 1520) {
                let lost = all.iter().filter(|(path, _)| textures.get(path).is_none());
                assert_eq!(lost.count(), 0, "frame {frame}");
            }
            if frame == 899 || frame == 2399 {
                assert!(last < frame - 50, "still reading in frame {last}");
            }
            if frame == 1499 {
                let there = copies.iter().filter(|path| textures.copy(path).is_some());
                // 28 have room in the pack's size, 112 in half of it. The near ones get the first.
                let there = there.count();
                assert!((29..=112).contains(&there), "{there}");
                assert_eq!(textures.copy(&copies[0]).unwrap().scale, [4.0, 4.0]);
            }
        }
    }
}
