//! Arrows, tridents and thrown items (snowballs, eggs, ender pearls, bottles
//! o' enchanting, splash potions): each tracked projectile flies on the
//! client between server updates ([`mako_physics_v774::Projectile`]) and is
//! drawn from its texture in the player's jar.

use std::borrow::Cow;

use glam::Vec3;
use mako_assets::Place;
use mako_physics_v774::{
    Aabb, CollisionWorld, Projectile, ProjectileKind, ProjectilePose, ServerState,
};
use mako_protocol::v774::metadata::EntityDataValue;
use mako_render::v774::{
    EntityMeshV774, MobQuad, PROJECTILE_TEX_SIZE, arrow_quads, flight_rotation, shake_tilt,
    trident_quads,
};
use mako_world_v774::{Entity, TICK_SECONDS, World};
use rustc_hash::FxHashMap;

use super::dropped::stack_of;
use super::item_look;
use super::kinds::ById;

/// Abstract Arrow metadata (Minecraft Wiki, "Java Edition protocol/Entity
/// metadata"): index 8 flags (0x02 no-clip), index 10 in ground.
const ARROW_FLAGS_INDEX: u8 = 8;
const ARROW_NO_CLIP: i8 = 0x02;
/// Flags bit 1: a critical arrow.
const ARROW_CRIT: i8 = 0x01;
/// A stuck tipped arrow sheds one effect particle on every fifth tick, on the ticks of age 3 (the
/// recordings' first particles come 8 and 13 ticks after the arrow appears).
const STUCK_TRAIL_EVERY: u32 = 5;
/// A flying tipped arrow sheds two effect particles each tick.
const FLYING_TRAIL_COUNT: u8 = 2;
const ARROW_IN_GROUND_INDEX: u8 = 10;
/// Entity metadata index 5: no gravity.
const NO_GRAVITY_INDEX: u8 = 5;
/// Thrown Trident metadata (same wiki page): index 11 loyalty level (0 to 127),
/// index 12 enchantment glint.
const TRIDENT_LOYALTY_INDEX: u8 = 11;
const TRIDENT_GLINT_INDEX: u8 = 12;
const MAX_CATCH_UP_TICKS: u32 = 10;
/// Eye height of a standing player (Minecraft Wiki, "Player"), to steer a
/// returning loyalty trident at its thrower.
const PLAYER_EYE: f64 = 1.62;

/// The textures of the arrow-like projectiles, in texture-cell order.
pub const PROJECTILE_TEXTURES: [&str; 5] = [
    "assets/minecraft/textures/entity/projectiles/arrow.png",
    "assets/minecraft/textures/entity/projectiles/spectral_arrow.png",
    "assets/minecraft/textures/entity/projectiles/tipped_arrow.png",
    "assets/minecraft/textures/entity/trident.png",
    STING_TEXTURE,
];
pub const STING_TEXTURE: &str = "assets/minecraft/textures/entity/bee/bee_stinger.png";
const ARROW_CELL: u16 = 0;
const SPECTRAL_CELL: u16 = 1;
const TIPPED_CELL: u16 = 2;
const TRIDENT_CELL: u16 = 3;
pub const STING_CELL: u16 = 4;
/// The cell of the glint texture, right after the projectile textures (`entities::glint_slot`).
pub const GLINT_CELL: u16 = PROJECTILE_TEXTURES.len() as u16;
/// Arrow metadata index 11: the potion colour, -1 for a plain arrow.
pub(crate) const ARROW_COLOR_INDEX: u8 = 11;

/// The item a thrown-item projectile shows when its metadata has no stack
/// (Minecraft Wiki, "Java Edition protocol/Entity metadata": Thrown Item
/// Projectile, empty means the default item).
pub fn default_item(entity_name: &str) -> Option<&'static str> {
    Some(
        match entity_name
            .strip_prefix("minecraft:")
            .unwrap_or(entity_name)
        {
            "snowball" => "minecraft:snowball",
            "egg" => "minecraft:egg",
            "ender_pearl" => "minecraft:ender_pearl",
            "experience_bottle" => "minecraft:experience_bottle",
            "splash_potion" => "minecraft:splash_potion",
            "lingering_potion" => "minecraft:lingering_potion",
            _ => return None,
        },
    )
}

/// The item a thrown-item projectile shows, a potion in the colour of its effects.
pub fn thrown_item<'a>(world: &'a World, entity: &Entity, name: &str) -> Option<Cow<'a, str>> {
    stack_of(entity)
        .and_then(|stack| item_look(world, stack, Place::Ground))
        .or_else(|| {
            let item = default_item(name)?;
            // Hand back the registry's own string, so the caller may keep it.
            world
                .registries
                .item_id(item)
                .and_then(|id| world.item_name(id as i32))
                .map(Cow::Borrowed)
        })
}

/// The loyalty level of a thrown trident's metadata, 0 when absent or out of range.
fn trident_loyalty(entity: &Entity) -> u8 {
    match entity.metadata.get(&TRIDENT_LOYALTY_INDEX) {
        Some(EntityDataValue::Byte(level)) => (*level).clamp(0, 127) as u8,
        _ => 0,
    }
}

/// Whether a thrown trident shows the enchantment glint.
pub fn trident_glints(entity: &Entity) -> bool {
    matches!(
        entity.metadata.get(&TRIDENT_GLINT_INDEX),
        Some(EntityDataValue::Boolean(true))
    )
}

pub(crate) fn server_state(entity: &Entity) -> ServerState {
    let flags = match entity.metadata.get(&ARROW_FLAGS_INDEX) {
        Some(EntityDataValue::Byte(flags)) => *flags,
        _ => 0,
    };
    let in_ground = matches!(
        entity.metadata.get(&ARROW_IN_GROUND_INDEX),
        Some(EntityDataValue::Boolean(true))
    );
    ServerState {
        position: entity.position,
        velocity: entity.velocity,
        in_ground,
        no_clip: flags & ARROW_NO_CLIP != 0,
        no_gravity: matches!(
            entity.metadata.get(&NO_GRAVITY_INDEX),
            Some(EntityDataValue::Boolean(true))
        ),
        loyalty: trident_loyalty(entity),
    }
}

/// The particles one tick of this arrow leaves: crit particles while a critical arrow flies (from
/// where the tick began, along its motion), and for a tipped arrow two effect particles a tick in
/// the air or one on every fifth tick it sits stuck, from the first. A spectral arrow leaves one ring
/// a tick in the air, where it has come to (`09_spectral`: 8 rings in 8 ticks, none once it is stuck).
fn arrow_trails(
    entity: &Entity,
    spectral: bool,
    projectile: &Projectile,
    stuck_ticks: u32,
    before: ([f64; 3], [f64; 3]),
    out: &mut Vec<Trail>,
) {
    let stuck = projectile.is_stuck();
    let flags = match entity.metadata.get(&ARROW_FLAGS_INDEX) {
        Some(EntityDataValue::Byte(flags)) => *flags,
        _ => 0,
    };
    if flags & ARROW_CRIT != 0 && !stuck {
        out.push(Trail::Crit {
            from: before.0,
            motion: before.1,
        });
    }
    if spectral && !stuck {
        out.push(Trail::Spectral(projectile.position()));
    }
    if let Some(EntityDataValue::Int(colour)) = entity.metadata.get(&ARROW_COLOR_INDEX)
        && *colour != -1
    {
        let count = if !stuck {
            FLYING_TRAIL_COUNT
        } else if stuck_ticks.is_multiple_of(STUCK_TRAIL_EVERY) {
            1
        } else {
            0
        };
        if count > 0 {
            out.push(Trail::Tipped {
                feet: projectile.position(),
                colour: *colour,
                count,
            });
        }
    }
}

/// The texture cell offset of an arrow: plain, spectral, or tipped (a potion
/// colour in its metadata).
fn arrow_cell(name: &str, entity: &Entity) -> u16 {
    if name.ends_with("spectral_arrow") {
        return SPECTRAL_CELL;
    }
    match entity.metadata.get(&ARROW_COLOR_INDEX) {
        Some(EntityDataValue::Int(color)) if *color != -1 => TIPPED_CELL,
        _ => ARROW_CELL,
    }
}

struct Flight {
    uuid: u128,
    projectile: Projectile,
    /// How often the server had named its place.
    places: u32,
    ticks: u32,
    /// Ticks the arrow has sat in the ground (0 on the first), which a stuck arrow's trail runs on.
    stuck_ticks: u32,
}

/// What a flying arrow leaves behind in one tick (`1.21.11-arrow-particles`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Trail {
    /// A critical arrow's four crit particles, from where it was along the way it went.
    Crit { from: [f64; 3], motion: [f64; 3] },
    /// A tipped arrow's potion-coloured swirl: `count` effect particles inside its box.
    Tipped {
        feet: [f64; 3],
        colour: i32,
        count: u8,
    },
    /// A spectral arrow's white ring.
    Spectral([f64; 3]),
}

#[derive(Default)]
pub struct Projectiles {
    kinds: ById<Option<ProjectileKind>>,
    flights: FxHashMap<i32, Flight>,
    accumulator: f64,
    scratch: Vec<Aabb>,
    quads: Vec<MobQuad>,
    /// Where loyalty tridents started back since the game last took the list.
    return_sounds: Vec<[f64; 3]>,
    /// The particles arrows left since the game last took the list.
    trails: Vec<Trail>,
}

impl Projectiles {
    pub fn clear(&mut self) {
        self.flights.clear();
        self.accumulator = 0.0;
    }

    /// Starts tracking new projectiles and drops removed ones.
    fn track(&mut self, world: &World) {
        self.flights.retain(|id, flight| {
            world
                .entities
                .get(*id)
                .is_some_and(|e| e.uuid == flight.uuid)
        });
        self.kinds.begin();
        for entity in world.entities.iter() {
            let name = || world.entity_kind_name(entity.kind);
            let kind = self.kinds.get(entity.kind, name, ProjectileKind::of_entity);
            let Some(Some(kind)) = kind else {
                continue;
            };
            if self.flights.contains_key(&entity.id) {
                continue;
            }
            let projectile = Projectile::new(kind, server_state(entity), entity.yaw, entity.pitch);
            self.flights.insert(
                entity.id,
                Flight {
                    uuid: entity.uuid,
                    projectile,
                    places: entity.places,
                    ticks: 0,
                    stuck_ticks: 0,
                },
            );
        }
    }

    /// Advances every projectile by the whole ticks in `dt` (seconds).
    /// `local` is the local player's entity id and eye position.
    pub fn advance(
        &mut self,
        dt: f32,
        world: &World,
        blocks: &impl CollisionWorld,
        local: (i32, [f64; 3]),
    ) {
        self.track(world);
        self.accumulator += f64::from(dt.max(0.0));
        let mut ticks = 0;
        while self.accumulator >= TICK_SECONDS {
            self.accumulator -= TICK_SECONDS;
            ticks += 1;
            if ticks > MAX_CATCH_UP_TICKS {
                self.accumulator = 0.0;
                break;
            }
            for (id, flight) in &mut self.flights {
                let Some(entity) = world.entities.get(*id) else {
                    continue;
                };
                flight.ticks = flight.ticks.saturating_add(1);
                flight.projectile.sync(server_state(entity));
                if std::mem::replace(&mut flight.places, entity.places) != entity.places {
                    flight.projectile.turn(entity.yaw, entity.pitch);
                }
                let owner = entity.data;
                let owner_eye = if owner == local.0 {
                    Some(local.1)
                } else {
                    world.entities.get(owner).map(|e| {
                        let [x, y, z] = e.position;
                        [x, y + PLAYER_EYE, z]
                    })
                };
                let before = (flight.projectile.position(), flight.projectile.velocity());
                flight.projectile.tick(blocks, owner_eye, &mut self.scratch);
                if flight.projectile.kind() == ProjectileKind::Arrow && self.trails.len() < 64 {
                    let name = world.registries.entity_type_name(entity.kind);
                    arrow_trails(
                        entity,
                        name.is_some_and(|name| name.ends_with("spectral_arrow")),
                        &flight.projectile,
                        flight.stuck_ticks,
                        before,
                        &mut self.trails,
                    );
                }
                flight.stuck_ticks = if flight.projectile.is_stuck() {
                    flight.stuck_ticks + 1
                } else {
                    0
                };
                if flight.projectile.take_return_sound() && self.return_sounds.len() < 16 {
                    self.return_sounds.push(flight.projectile.position());
                }
            }
        }
    }

    /// The particles arrows left since the last call.
    pub fn drain_trails(&mut self) -> std::vec::Drain<'_, Trail> {
        self.trails.drain(..)
    }

    /// The places loyalty tridents started back since the last call.
    pub fn drain_return_sounds(&mut self) -> std::vec::Drain<'_, [f64; 3]> {
        self.return_sounds.drain(..)
    }

    fn partial(&self) -> f32 {
        super::partial_tick(self.accumulator)
    }

    /// The pose of a tracked projectile this frame.
    pub fn sample(&self, id: i32) -> Option<(ProjectileKind, ProjectilePose)> {
        let flight = self.flights.get(&id)?;
        Some((
            flight.projectile.kind(),
            flight.projectile.sample(self.partial()),
        ))
    }

    #[cfg(test)]
    pub fn flight_position(&self, id: i32) -> Option<[f64; 3]> {
        Some(self.flights.get(&id)?.projectile.position())
    }

    /// Ticks a tracked projectile has lived.
    pub fn age(&self, id: i32) -> f32 {
        let ticks = self.flights.get(&id).map_or(0, |flight| flight.ticks);
        ticks as f32 + self.partial()
    }

    /// Draws an arrow or trident at `position` (relative to the render
    /// origin). `first_cell` is the texture cell of [`PROJECTILE_TEXTURES`]'s
    /// first entry.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_model(
        &mut self,
        kind: ProjectileKind,
        name: &str,
        entity: &Entity,
        pose: &ProjectilePose,
        position: Vec3,
        first_cell: u16,
        brightness: f32,
        mesh: &mut EntityMeshV774,
    ) {
        let rotation = flight_rotation(pose.yaw, pose.pitch + shake_tilt(pose.shake));
        let cell = match kind {
            ProjectileKind::Arrow => {
                arrow_quads(position, rotation, &mut self.quads);
                arrow_cell(name, entity)
            }
            ProjectileKind::Trident => {
                trident_quads(position, rotation, &mut self.quads);
                if trident_glints(entity) {
                    // The glint is drawn after the trident, lying on it.
                    mesh.push(
                        &self.quads,
                        false,
                        first_cell + TRIDENT_CELL,
                        PROJECTILE_TEX_SIZE,
                        brightness,
                        false,
                    );
                    mesh.push_entity_glint(&self.quads, first_cell + GLINT_CELL);
                    return;
                }
                TRIDENT_CELL
            }
            ProjectileKind::Thrown | ProjectileKind::Potion | ProjectileKind::ExperienceBottle => {
                return;
            }
        };
        mesh.push(
            &self.quads,
            false,
            first_cell + cell,
            PROJECTILE_TEX_SIZE,
            brightness,
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `1.21.11-shots-thrown/01_thrown`, oracle run 52169992188.
    #[test]
    fn a_thrown_potion_has_the_colour_of_its_effects() {
        use mako_protocol::v774::entities::LpVec3;
        use mako_protocol::v774::entities::clientbound::SpawnEntity;
        use mako_protocol::v774::slot::{DataComponent, PotionContents, Slot};
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let kinds = ["minecraft:splash_potion", "minecraft:lingering_potion"];
        let names: Vec<String> = kinds.map(String::from).into();
        world.registries.set_names("minecraft:item", &names);
        for (item, kind) in kinds.into_iter().enumerate() {
            let id = item as i32 + 1;
            world.entities.spawn(&SpawnEntity {
                entity_id: id,
                uuid: id as u128,
                kind: 0,
                position: [0.0; 3],
                velocity: LpVec3([0.0; 3]),
                pitch: 0,
                yaw: 0,
                head_yaw: 0,
                data: 0,
            });
            let shown = |world: &World| {
                let entity = world.entities.get(id).unwrap();
                thrown_item(world, entity, kind).map(Cow::into_owned)
            };
            assert_eq!(shown(&world).as_deref(), Some(kind));
            let stack = Slot {
                count: 1,
                item_id: item as i32,
                added: vec![DataComponent::PotionContents(Box::new(PotionContents {
                    potion_id: None,
                    custom_color: Some(0xf8_2423),
                    custom_effects: Vec::new(),
                    custom_name: None,
                }))],
                ..Slot::default()
            };
            let entity = world.entities.get_mut(id).unwrap();
            let stack = EntityDataValue::ItemStack(Box::new(stack));
            entity.metadata.insert(8, stack);
            assert_eq!(shown(&world), Some(format!("{kind}|tint:f82423")));
        }
    }

    #[test]
    fn default_items_cover_the_thrown_projectiles() {
        assert_eq!(
            default_item("minecraft:snowball"),
            Some("minecraft:snowball")
        );
        assert_eq!(default_item("ender_pearl"), Some("minecraft:ender_pearl"));
        assert_eq!(default_item("minecraft:arrow"), None);
        for name in [
            "snowball",
            "egg",
            "ender_pearl",
            "experience_bottle",
            "splash_potion",
        ] {
            assert!(
                ProjectileKind::of_entity(name).is_some_and(ProjectileKind::is_item),
                "{name}"
            );
            assert!(default_item(name).is_some(), "{name}");
        }
    }
}
