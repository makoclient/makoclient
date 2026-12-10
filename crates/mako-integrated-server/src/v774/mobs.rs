//! Mobs of the integrated server: cows, pigs, sheep and chickens that wander,
//! zombies, skeletons, creepers and spiders that hunt the player at night,
//! their physics, natural spawning, damage, death drops and the packets that
//! show them to clients. Numbers come from the Minecraft Wiki.

use mako_physics_v774::entity_dimensions;
use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::{
    EntityEvent, HurtAnimation, MoveEntityPosRot, RemoveEntities, RotateHead, SpawnEntity,
    TeleportEntity,
};
use mako_protocol::v774::hud::clientbound::{Animate, Sound};
use mako_protocol::v774::hud::{CustomSound, SoundHolder};
use mako_protocol::v774::slot::Slot;
use mako_world_v774::{BlockRegistry, BlockRenderClass, ItemRegistry};

use super::items::{BLOCK_PICKUP_DELAY, ItemDrop, Rng, clip, is_solid, slipperiness};
use super::registries::FIRST_MOB_KIND;
use super::save::SavedMobV774;
use super::server::{MAX_QUANTIZED_DELTA, angle_byte, quantized};
use super::world::ServerWorld;

const ID_BASE: i32 = 0x2000_0000;
const UUID_PREFIX: u128 = 0x6d61_6b6f_6d6f_6200 << 64;
const MAX_SAVED_MOBS: usize = 512;

const GRAVITY: f64 = 0.08;
const AIR_DRAG: f64 = 0.98;
const AIR_FRICTION: f64 = 0.91;
const JUMP_SPEED: f64 = 0.42;
const FLOAT_SPEED: f64 = 0.08;
const VOID_DEPTH: f64 = 64.0;
const TURN_SPEED: f32 = 25.0;

const WANDER_SPEED: f64 = 0.05;
const PANIC_SPEED: f64 = 0.11;
const PANIC_TICKS: u32 = 80;
const IDLE_CHANCE: f64 = 1.0 / 90.0;
const WALK_TICKS: (u32, u32) = (30, 100);

const HURT_INVULNERABLE_TICKS: u32 = 10;
const STUN_TICKS: u32 = 8;
const DEATH_TICKS: u32 = 20;
const KNOCKBACK_LIFT: f64 = 0.4;

const MELEE_REACH: f64 = 1.7;
const MELEE_HEIGHT: f64 = 1.6;
const MELEE_COOLDOWN: u32 = 20;
const MELEE_STOP: f64 = 0.9;
const SWIM_SPEED: f64 = 0.1;
const SEPARATION: f64 = 0.5;
const SEPARATION_PUSH: f64 = 0.04;
const MELEE_KNOCKBACK: f64 = 0.4;
const SKELETON_KEEP_AWAY: f64 = 5.0;
const CREEPER_TRIGGER: f64 = 3.0;
const CREEPER_ABORT: f64 = 7.0;
const CREEPER_FUSE: u32 = 30;
const EXPLOSION_POWER: f64 = 3.0;
const EXPLOSION_REACH: f64 = EXPLOSION_POWER * 2.0;

const PASSIVE_CAP: usize = 10;
const HOSTILE_CAP: usize = 12;
const PASSIVE_EVERY: u64 = 100;
const HOSTILE_EVERY: u64 = 20;
const CAP_RADIUS: f64 = 64.0;
const HOSTILE_RING: (f64, f64) = (24.0, 48.0);
const PASSIVE_RING: (f64, f64) = (12.0, 40.0);
const GROUND_SEARCH: i32 = 20;
const ROOF_SEARCH: i32 = 48;
const DESPAWN_FAR: f64 = 64.0;
const DESPAWN_AGE: u32 = 600;
const DAY_DESPAWN_CHANCE: f64 = 1.0 / 200.0;
const NIGHT_START: i64 = 13_000;
const NIGHT_END: i64 = 23_000;
const DAY_LENGTH: i64 = 24_000;

const SOURCE_HOSTILE: i32 = 5;
const SOURCE_NEUTRAL: i32 = 6;
pub(super) const SOURCE_PLAYERS: i32 = 7;
const ANIMATION_CRIT: u8 = 4;
const STATUS_DEATH: i8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MobKind {
    Cow,
    Pig,
    Sheep,
    Chicken,
    Zombie,
    Skeleton,
    Creeper,
    Spider,
}

impl MobKind {
    pub const ALL: [Self; 8] = [
        Self::Cow,
        Self::Pig,
        Self::Sheep,
        Self::Chicken,
        Self::Zombie,
        Self::Skeleton,
        Self::Creeper,
        Self::Spider,
    ];
    const PASSIVE: [Self; 4] = [Self::Cow, Self::Pig, Self::Sheep, Self::Chicken];
    const HOSTILE: [Self; 7] = [
        Self::Zombie,
        Self::Zombie,
        Self::Zombie,
        Self::Skeleton,
        Self::Skeleton,
        Self::Creeper,
        Self::Spider,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Cow => "minecraft:cow",
            Self::Pig => "minecraft:pig",
            Self::Sheep => "minecraft:sheep",
            Self::Chicken => "minecraft:chicken",
            Self::Zombie => "minecraft:zombie",
            Self::Skeleton => "minecraft:skeleton",
            Self::Creeper => "minecraft:creeper",
            Self::Spider => "minecraft:spider",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    pub fn registry_id(self) -> i32 {
        FIRST_MOB_KIND + Self::ALL.iter().position(|kind| *kind == self).unwrap_or(0) as i32
    }

    pub fn hostile(self) -> bool {
        matches!(
            self,
            Self::Zombie | Self::Skeleton | Self::Creeper | Self::Spider
        )
    }

    pub fn max_health(self) -> f32 {
        match self {
            Self::Cow | Self::Pig => 10.0,
            Self::Sheep => 8.0,
            Self::Chicken => 4.0,
            Self::Zombie | Self::Skeleton | Self::Creeper => 20.0,
            Self::Spider => 16.0,
        }
    }

    fn size(self) -> (f64, f64) {
        let (width, height) = entity_dimensions(self.name()).unwrap_or((0.6, 1.8));
        (f64::from(width), f64::from(height))
    }

    fn chase_speed(self) -> f64 {
        match self {
            Self::Zombie => 0.13,
            Self::Skeleton => 0.12,
            Self::Creeper => 0.11,
            Self::Spider => 0.17,
            _ => WANDER_SPEED,
        }
    }

    fn detect_range(self) -> f64 {
        match self {
            Self::Zombie => 35.0,
            _ => 16.0,
        }
    }

    fn melee_damage(self) -> f32 {
        match self {
            Self::Zombie => 3.0,
            Self::Spider => 2.0,
            _ => 0.0,
        }
    }

    fn sound_source(self) -> i32 {
        if self.hostile() {
            SOURCE_HOSTILE
        } else {
            SOURCE_NEUTRAL
        }
    }

    fn sound(self, event: &str) -> String {
        let animal = match self {
            Self::Cow => "cow",
            Self::Pig => "pig",
            Self::Sheep => "sheep",
            Self::Chicken => "chicken",
            Self::Zombie => "zombie",
            Self::Skeleton => "skeleton",
            Self::Creeper => "creeper",
            Self::Spider => "spider",
        };
        format!("minecraft:entity.{animal}.{event}")
    }

    /// What the mob drops when a player kills it: item and the lowest and
    /// highest count, from the wiki drop tables.
    fn loot(self) -> &'static [(&'static str, i32, i32)] {
        match self {
            Self::Cow => &[("leather", 0, 2), ("beef", 1, 3)],
            Self::Pig => &[("porkchop", 1, 3)],
            Self::Sheep => &[("mutton", 1, 2), ("white_wool", 1, 1)],
            Self::Chicken => &[("feather", 0, 2), ("chicken", 1, 1)],
            Self::Zombie => &[("rotten_flesh", 0, 2)],
            Self::Skeleton => &[("bone", 0, 2), ("arrow", 0, 2)],
            Self::Creeper => &[("gunpowder", 0, 2)],
            Self::Spider => &[("string", 0, 2), ("spider_eye", 0, 1)],
        }
    }
}

/// A player the mobs can see and hurt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerTarget {
    pub peer: u64,
    pub position: [f64; 3],
    pub vulnerable: bool,
}

/// Damage a mob does to a player this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerHit {
    pub peer: u64,
    pub damage: f32,
    pub source: [f64; 3],
    pub knockback: f64,
}

#[derive(Debug, Default)]
pub struct MobTick {
    pub payloads: Vec<Vec<u8>>,
    pub hits: Vec<PlayerHit>,
}

#[derive(Debug, Default)]
pub struct Strike {
    pub payloads: Vec<Vec<u8>>,
    pub drops: Vec<ItemDrop>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Sent {
    position: [f64; 3],
    yaw: i8,
    head: i8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mob {
    pub id: i32,
    pub kind: MobKind,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub health: f32,
    pub on_ground: bool,
    pub age: u32,
    pub dying: Option<u32>,
    pub panic: u32,
    pub fuse: Option<u32>,
    swim_to: Option<f64>,
    invulnerable: u32,
    last_damage: f32,
    stun: u32,
    panic_from: [f64; 2],
    walk: u32,
    walk_yaw: f32,
    cooldown: u32,
    sent: Sent,
}

fn turn(current: f32, target: f32, step: f32) -> f32 {
    let mut delta = (target - current).rem_euclid(360.0);
    if delta > 180.0 {
        delta -= 360.0;
    }
    current + delta.clamp(-step, step)
}

fn yaw_toward(dx: f64, dz: f64) -> f32 {
    (-dx).atan2(dz).to_degrees() as f32
}

fn horizontal(from: [f64; 3], to: [f64; 3]) -> (f64, f64, f64) {
    let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
    (dx, dz, (dx * dx + dz * dz).sqrt())
}

fn is_night(time_of_day: i64) -> bool {
    (NIGHT_START..NIGHT_END).contains(&time_of_day.rem_euclid(DAY_LENGTH))
}

pub(super) fn sound_payload(
    name: &str,
    source: i32,
    at: [f64; 3],
    volume: f32,
    pitch: f32,
) -> Option<Vec<u8>> {
    let eighth = |v: f64| (v * 8.0).floor() as i32;
    (Sound {
        sound: SoundHolder::Direct(CustomSound {
            name: name.to_string(),
            fixed_range: None,
        }),
        source,
        x: eighth(at[0]),
        y: eighth(at[1]),
        z: eighth(at[2]),
        volume,
        pitch,
        seed: 0,
    })
    .encode()
    .ok()
}

impl Mob {
    fn new(id: i32, kind: MobKind, position: [f64; 3], yaw: f32) -> Self {
        Self {
            id,
            kind,
            position,
            velocity: [0.0; 3],
            yaw,
            health: kind.max_health(),
            on_ground: false,
            age: 0,
            dying: None,
            panic: 0,
            fuse: None,
            swim_to: None,
            invulnerable: 0,
            last_damage: 0.0,
            stun: 0,
            panic_from: [0.0; 2],
            walk: 0,
            walk_yaw: yaw,
            cooldown: 0,
            sent: Sent {
                position,
                yaw: angle_byte(yaw),
                head: angle_byte(yaw),
            },
        }
    }

    fn uuid(&self) -> u128 {
        UUID_PREFIX | self.id as u128
    }

    /// The distance from `point` to the nearest point of the mob's box.
    pub fn reach_from(&self, point: [f64; 3]) -> f64 {
        let (width, height) = self.kind.size();
        let outside = |value: f64, low: f64, high: f64| (low - value).max(value - high).max(0.0);
        let dx = outside(
            point[0],
            self.position[0] - width / 2.0,
            self.position[0] + width / 2.0,
        );
        let dy = outside(point[1], self.position[1], self.position[1] + height);
        let dz = outside(
            point[2],
            self.position[2] - width / 2.0,
            self.position[2] + width / 2.0,
        );
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    fn centre(&self) -> [f64; 3] {
        let (_, height) = self.kind.size();
        [
            self.position[0],
            self.position[1] + height / 2.0,
            self.position[2],
        ]
    }

    fn spawn_payloads(&self) -> Vec<Vec<u8>> {
        (SpawnEntity {
            entity_id: self.id,
            uuid: self.uuid(),
            kind: self.kind.registry_id(),
            position: self.position,
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: angle_byte(self.yaw),
            head_yaw: angle_byte(self.yaw),
            data: 0,
        })
        .encode()
        .into_iter()
        .collect()
    }

    fn move_payloads(&mut self) -> Vec<Vec<u8>> {
        let yaw = angle_byte(self.yaw);
        let before = quantized(self.sent.position);
        let after = quantized(self.position);
        let mut payloads = Vec::new();
        if before != after || yaw != self.sent.yaw {
            let overflow = after
                .iter()
                .zip(before)
                .any(|(a, b)| (a - b).abs() > MAX_QUANTIZED_DELTA);
            let packet = if overflow {
                (TeleportEntity {
                    entity_id: self.id,
                    position: self.position,
                    motion: self.velocity,
                    yaw: self.yaw,
                    pitch: 0.0,
                    relative: 0,
                    on_ground: self.on_ground,
                })
                .encode()
            } else {
                (MoveEntityPosRot {
                    entity_id: self.id,
                    dx: (after[0] - before[0]) as i16,
                    dy: (after[1] - before[1]) as i16,
                    dz: (after[2] - before[2]) as i16,
                    yaw,
                    pitch: 0,
                    on_ground: self.on_ground,
                })
                .encode()
            };
            payloads.extend(packet.ok());
            self.sent.position = self.position;
            self.sent.yaw = yaw;
        }
        if yaw != self.sent.head {
            payloads.extend(
                (RotateHead {
                    entity_id: self.id,
                    head_yaw: yaw,
                })
                .encode()
                .ok(),
            );
            self.sent.head = yaw;
        }
        payloads
    }

    /// Moves the mob by its velocity against the blocks, then applies gravity
    /// and friction. `drive` is the walking velocity the mob wants.
    fn physics(
        &mut self,
        world: &mut ServerWorld,
        blocks: &BlockRegistry,
        drive: Option<[f64; 2]>,
    ) {
        let size = self.kind.size();
        if let Some(drive) = drive
            && self.stun == 0
        {
            self.velocity[0] = drive[0];
            self.velocity[2] = drive[1];
        }
        let mut hit = [false; 3];
        for axis in [1, 0, 2] {
            let delta = self.velocity[axis];
            if delta == 0.0 {
                continue;
            }
            let allowed = clip(world, blocks, self.position, size, axis, delta);
            hit[axis] = (allowed - delta).abs() > 1.0e-9;
            self.position[axis] += allowed;
        }
        self.on_ground = hit[1] && self.velocity[1] < 0.0;
        if hit[1] {
            self.velocity[1] = 0.0;
        }
        let feet = [
            self.position[0].floor() as i32,
            self.position[1].floor() as i32,
            self.position[2].floor() as i32,
        ];
        let in_liquid = world
            .block(feet[0], feet[1], feet[2])
            .is_some_and(|state| blocks.render_class(state) == BlockRenderClass::Liquid);
        let mut friction = AIR_FRICTION;
        if self.on_ground {
            let below = world.block(feet[0], (self.position[1] - 0.001).floor() as i32, feet[2]);
            friction = below.map_or(0.6, |state| slipperiness(blocks, state)) * AIR_FRICTION;
        }
        for axis in [0, 2] {
            if hit[axis] {
                self.velocity[axis] = 0.0;
            }
            self.velocity[axis] *= friction;
        }
        if in_liquid {
            self.velocity[1] = self
                .swim_to
                .map_or(FLOAT_SPEED, |dy| (dy * 0.3).clamp(-SWIM_SPEED, SWIM_SPEED));
        } else {
            self.velocity[1] = (self.velocity[1] - GRAVITY) * AIR_DRAG;
        }
        if drive.is_some() && self.on_ground && (hit[0] || hit[2]) {
            self.velocity[1] = JUMP_SPEED;
        }
    }
}

struct Tick<'a> {
    world: &'a mut ServerWorld,
    blocks: &'a BlockRegistry,
    players: &'a [PlayerTarget],
    day: bool,
    out: MobTick,
    gone: Vec<i32>,
}

fn walking(yaw: f32, speed: f64) -> [f64; 2] {
    let radians = f64::from(yaw.to_radians());
    [-radians.sin() * speed, radians.cos() * speed]
}

fn think(mob: &mut Mob, rng: &mut Rng, tick: &mut Tick<'_>) -> Option<[f64; 2]> {
    mob.cooldown = mob.cooldown.saturating_sub(1);
    mob.swim_to = None;
    if mob.kind.hostile()
        && let Some(drive) = hunt(mob, tick)
    {
        return drive;
    }
    if mob.panic > 0 {
        mob.panic -= 1;
        let (dx, dz, length) =
            horizontal([mob.panic_from[0], 0.0, mob.panic_from[1]], mob.position);
        if length > 1.0e-6 {
            mob.walk_yaw = yaw_toward(dx, dz);
        }
        mob.yaw = turn(mob.yaw, mob.walk_yaw, TURN_SPEED * 2.0);
        return Some(walking(mob.walk_yaw, PANIC_SPEED));
    }
    if mob.walk > 0 {
        mob.walk -= 1;
        mob.yaw = turn(mob.yaw, mob.walk_yaw, TURN_SPEED);
        return Some(walking(mob.walk_yaw, WANDER_SPEED));
    }
    if rng.unit() < IDLE_CHANCE {
        let (low, high) = WALK_TICKS;
        mob.walk = low + (rng.unit() * f64::from(high - low)) as u32;
        mob.walk_yaw = (rng.unit() * 360.0) as f32;
    }
    None
}

/// Hostile behaviour. `None` when no player is close enough and the mob
/// should wander; `Some(drive)` otherwise.
fn hunt(mob: &mut Mob, tick: &mut Tick<'_>) -> Option<Option<[f64; 2]>> {
    let nearest = tick
        .players
        .iter()
        .filter(|player| player.vulnerable)
        .map(|player| (player, horizontal(mob.position, player.position)))
        .filter(|(player, (_, _, length))| {
            *length <= mob.kind.detect_range()
                && (player.position[1] - mob.position[1]).abs() < 12.0
        })
        .min_by(|a, b| a.1.2.total_cmp(&b.1.2));
    let Some((player, (dx, dz, length))) = nearest else {
        mob.fuse = None;
        mob.swim_to = None;
        return None;
    };
    mob.swim_to = Some(player.position[1] - mob.position[1]);
    if length > 1.0e-6 {
        mob.yaw = turn(mob.yaw, yaw_toward(dx, dz), TURN_SPEED * 2.0);
    }
    let chase = Some(walking(yaw_toward(dx, dz), mob.kind.chase_speed()));
    let dy = player.position[1] - mob.position[1];
    match mob.kind {
        MobKind::Zombie | MobKind::Spider => {
            if length <= MELEE_REACH && dy > -1.0 && dy < MELEE_HEIGHT && mob.cooldown == 0 {
                mob.cooldown = MELEE_COOLDOWN;
                tick.out.hits.push(PlayerHit {
                    peer: player.peer,
                    damage: mob.kind.melee_damage(),
                    source: mob.position,
                    knockback: MELEE_KNOCKBACK,
                });
            }
            let level = dy > -1.0;
            Some(if length < MELEE_STOP && level {
                None
            } else {
                chase
            })
        }
        MobKind::Skeleton => Some(if length > SKELETON_KEEP_AWAY {
            chase
        } else {
            None
        }),
        MobKind::Creeper => {
            if mob.fuse.is_none() && length <= CREEPER_TRIGGER {
                mob.fuse = Some(CREEPER_FUSE);
                tick.out.payloads.extend(sound_payload(
                    &mob.kind.sound("primed"),
                    SOURCE_HOSTILE,
                    mob.position,
                    1.0,
                    0.5,
                ));
            }
            if mob.fuse.is_some() && length > CREEPER_ABORT {
                mob.fuse = None;
            }
            Some(if mob.fuse.is_some() { None } else { chase })
        }
        _ => None,
    }
}

fn explode(mob: &Mob, tick: &mut Tick<'_>) {
    let centre = mob.centre();
    tick.out.payloads.extend(sound_payload(
        "minecraft:entity.generic.explode",
        SOURCE_HOSTILE,
        centre,
        4.0,
        0.9,
    ));
    for player in tick.players.iter().filter(|player| player.vulnerable) {
        let body = [
            player.position[0],
            player.position[1] + 0.9,
            player.position[2],
        ];
        let distance = (0..3)
            .map(|i| (body[i] - centre[i]).powi(2))
            .sum::<f64>()
            .sqrt();
        let impact = 1.0 - distance / EXPLOSION_REACH;
        if impact <= 0.0 {
            continue;
        }
        let damage = ((impact * impact + impact) / 2.0 * 7.0 * EXPLOSION_POWER + 1.0).floor();
        tick.out.hits.push(PlayerHit {
            peer: player.peer,
            damage: damage as f32,
            source: centre,
            knockback: impact * 1.5,
        });
    }
}

#[derive(Debug)]
pub struct Mobs {
    list: Vec<Mob>,
    next_id: i32,
    ticks: u64,
    rng: Rng,
}

fn remove_payload(ids: Vec<i32>) -> Option<Vec<u8>> {
    (RemoveEntities { entity_ids: ids }).encode().ok()
}

impl Mobs {
    pub fn new(seed: u64) -> Self {
        Self {
            list: Vec::new(),
            next_id: 0,
            ticks: 0,
            rng: Rng::new(seed),
        }
    }

    pub fn restore(seed: u64, saved: &[SavedMobV774]) -> Self {
        let mut mobs = Self::new(seed);
        for entry in saved.iter().take(MAX_SAVED_MOBS) {
            let Some(kind) = MobKind::from_name(&entry.kind) else {
                continue;
            };
            let id = mobs.allocate();
            let mut mob = Mob::new(id, kind, entry.position, entry.yaw);
            mob.health = entry.health.clamp(0.5, kind.max_health());
            mobs.list.push(mob);
        }
        mobs
    }

    /// The passive mobs, which are the ones a world keeps.
    pub fn to_saved(&self) -> Vec<SavedMobV774> {
        self.list
            .iter()
            .filter(|mob| !mob.kind.hostile() && mob.dying.is_none())
            .map(|mob| SavedMobV774 {
                kind: mob.kind.name().to_string(),
                position: mob.position,
                yaw: mob.yaw,
                health: mob.health,
            })
            .collect()
    }

    fn allocate(&mut self) -> i32 {
        self.next_id += 1;
        ID_BASE + self.next_id
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.list.len()
    }

    #[cfg(test)]
    pub fn iter(&self) -> impl Iterator<Item = &Mob> {
        self.list.iter()
    }

    pub fn get(&self, id: i32) -> Option<&Mob> {
        self.list.iter().find(|mob| mob.id == id)
    }

    pub fn spawn(&mut self, kind: MobKind, position: [f64; 3], yaw: f32) -> Vec<Vec<u8>> {
        let id = self.allocate();
        let mob = Mob::new(id, kind, position, yaw);
        let payloads = mob.spawn_payloads();
        self.list.push(mob);
        payloads
    }

    pub fn announce(&self) -> Vec<Vec<u8>> {
        self.list.iter().flat_map(Mob::spawn_payloads).collect()
    }

    fn near(&self, position: [f64; 3], hostile: bool) -> usize {
        self.list
            .iter()
            .filter(|mob| mob.kind.hostile() == hostile && mob.dying.is_none())
            .filter(|mob| horizontal(position, mob.position).2 <= CAP_RADIUS)
            .count()
    }

    /// A player hits the mob `id` for `damage`. Returns `None` when there is
    /// no such living mob or the hit falls inside its hurt immunity.
    pub fn attack(
        &mut self,
        id: i32,
        attacker_yaw: f32,
        damage: f32,
        knockback: f64,
        critical: bool,
        items: &ItemRegistry,
    ) -> Option<Strike> {
        let index = self.list.iter().position(|mob| mob.id == id)?;
        let Self { list, rng, .. } = self;
        let mob = &mut list[index];
        if mob.dying.is_some() || damage <= 0.0 {
            return None;
        }
        let dealt = if mob.invulnerable > 0 {
            if damage <= mob.last_damage {
                return None;
            }
            damage - mob.last_damage
        } else {
            damage
        };
        mob.last_damage = damage;
        mob.invulnerable = HURT_INVULNERABLE_TICKS;
        mob.health -= dealt;
        let radians = f64::from(attacker_yaw.to_radians());
        mob.velocity[0] = mob.velocity[0] / 2.0 - radians.sin() * knockback;
        mob.velocity[2] = mob.velocity[2] / 2.0 + radians.cos() * knockback;
        mob.velocity[1] = (mob.velocity[1] / 2.0 + knockback).min(KNOCKBACK_LIFT);
        mob.stun = STUN_TICKS;
        mob.fuse = None;
        if !mob.kind.hostile() {
            mob.panic = PANIC_TICKS;
            mob.panic_from = [
                mob.position[0] + radians.sin(),
                mob.position[2] - radians.cos(),
            ];
        }
        let mut strike = Strike::default();
        let pitch = 0.9 + rng.unit() as f32 * 0.2;
        strike.payloads.extend(
            (HurtAnimation {
                entity_id: mob.id,
                yaw: 0.0,
            })
            .encode()
            .ok(),
        );
        if critical {
            strike.payloads.extend(
                (Animate {
                    entity_id: mob.id,
                    animation: ANIMATION_CRIT,
                })
                .encode()
                .ok(),
            );
            strike.payloads.extend(sound_payload(
                "minecraft:entity.player.attack.crit",
                SOURCE_PLAYERS,
                mob.position,
                1.0,
                1.0,
            ));
        }
        if mob.health <= 0.0 {
            mob.dying = Some(DEATH_TICKS);
            strike.payloads.extend(
                (EntityEvent {
                    entity_id: mob.id,
                    status: STATUS_DEATH,
                })
                .encode()
                .ok(),
            );
            strike.payloads.extend(sound_payload(
                &mob.kind.sound("death"),
                mob.kind.sound_source(),
                mob.position,
                1.0,
                pitch,
            ));
            let (kind, position) = (mob.kind, mob.centre());
            strike.drops = loot_drops(kind, position, rng, items);
        } else {
            strike.payloads.extend(sound_payload(
                &mob.kind.sound("hurt"),
                mob.kind.sound_source(),
                mob.position,
                1.0,
                pitch,
            ));
        }
        Some(strike)
    }

    /// Runs one tick for the mobs near a player: thinking, moving, attacking,
    /// despawning and natural spawning.
    pub fn tick(
        &mut self,
        world: &mut ServerWorld,
        blocks: &BlockRegistry,
        players: &[PlayerTarget],
        time_of_day: i64,
        reach: f64,
        natural_spawning: bool,
    ) -> MobTick {
        self.ticks += 1;
        let void = f64::from(world.dimension().min_y) - VOID_DEPTH;
        let mut tick = Tick {
            world,
            blocks,
            players,
            day: !is_night(time_of_day),
            out: MobTick::default(),
            gone: Vec::new(),
        };
        let Self { list, rng, .. } = self;
        let pushes = separations(list);
        for (mob, push) in list.iter_mut().zip(pushes) {
            let near_player = players.iter().any(|player| {
                (player.position[0] - mob.position[0]).abs() <= reach
                    && (player.position[2] - mob.position[2]).abs() <= reach
            });
            if !near_player {
                continue;
            }
            mob.age += 1;
            mob.invulnerable = mob.invulnerable.saturating_sub(1);
            mob.stun = mob.stun.saturating_sub(1);
            if let Some(left) = mob.dying {
                mob.physics(tick.world, tick.blocks, None);
                tick.out.payloads.extend(mob.move_payloads());
                if left <= 1 {
                    tick.gone.push(mob.id);
                } else {
                    mob.dying = Some(left - 1);
                }
                continue;
            }
            if mob.position[1] < void {
                tick.gone.push(mob.id);
                continue;
            }
            if mob.kind.hostile() && despawns(mob, players, tick.day, rng) {
                tick.gone.push(mob.id);
                continue;
            }
            let drive = match (think(mob, rng, &mut tick), push) {
                (Some(drive), push) => Some([drive[0] + push[0], drive[1] + push[1]]),
                (None, push) if push != [0.0; 2] => Some(push),
                (None, _) => None,
            };
            if let Some(left) = mob.fuse {
                if left <= 1 {
                    explode(mob, &mut tick);
                    tick.gone.push(mob.id);
                    continue;
                }
                mob.fuse = Some(left - 1);
            }
            mob.physics(tick.world, tick.blocks, drive);
            tick.out.payloads.extend(mob.move_payloads());
        }
        let Tick {
            world,
            mut out,
            gone,
            ..
        } = tick;
        if !gone.is_empty() {
            self.list.retain(|mob| !gone.contains(&mob.id));
            out.payloads.extend(remove_payload(gone));
        }
        if natural_spawning {
            out.payloads
                .extend(self.natural_spawns(world, blocks, players, time_of_day));
        }
        out
    }

    fn natural_spawns(
        &mut self,
        world: &mut ServerWorld,
        blocks: &BlockRegistry,
        players: &[PlayerTarget],
        time_of_day: i64,
    ) -> Vec<Vec<u8>> {
        let mut payloads = Vec::new();
        for player in players {
            if self.ticks.is_multiple_of(HOSTILE_EVERY)
                && self.near(player.position, true) < HOSTILE_CAP
            {
                payloads.extend(self.spawn_hostiles(world, blocks, player, time_of_day));
            }
            if self.ticks.is_multiple_of(PASSIVE_EVERY)
                && self.near(player.position, false) < PASSIVE_CAP
            {
                payloads.extend(self.spawn_passives(world, blocks, player));
            }
        }
        payloads
    }

    fn pick_spot(
        &mut self,
        world: &mut ServerWorld,
        blocks: &BlockRegistry,
        around: [f64; 3],
        ring: (f64, f64),
    ) -> Option<[i32; 3]> {
        let angle = self.rng.unit() * std::f64::consts::TAU;
        let distance = ring.0 + self.rng.unit() * (ring.1 - ring.0);
        let x = (around[0] + angle.cos() * distance).floor() as i32;
        let z = (around[2] + angle.sin() * distance).floor() as i32;
        let y = ground_at(world, blocks, x, z, around[1].floor() as i32)?;
        Some([x, y, z])
    }

    fn spawn_hostiles(
        &mut self,
        world: &mut ServerWorld,
        blocks: &BlockRegistry,
        player: &PlayerTarget,
        time_of_day: i64,
    ) -> Vec<Vec<u8>> {
        let Some(spot) = self.pick_spot(world, blocks, player.position, HOSTILE_RING) else {
            return Vec::new();
        };
        let covered = covered_at(world, blocks, spot);
        if !is_night(time_of_day) && !covered {
            return Vec::new();
        }
        let kind = MobKind::HOSTILE[(self.rng.unit() * MobKind::HOSTILE.len() as f64) as usize];
        let room = HOSTILE_CAP - self.near(player.position, true);
        let group = (1 + (self.rng.unit() * 3.0) as usize).min(room);
        self.spawn_group(kind, spot, group)
    }

    fn spawn_passives(
        &mut self,
        world: &mut ServerWorld,
        blocks: &BlockRegistry,
        player: &PlayerTarget,
    ) -> Vec<Vec<u8>> {
        let Some(spot) = self.pick_spot(world, blocks, player.position, PASSIVE_RING) else {
            return Vec::new();
        };
        let on_grass = world
            .block(spot[0], spot[1] - 1, spot[2])
            .and_then(|state| blocks.short_name(state).map(|name| name == "grass_block"))
            .unwrap_or(false);
        if !on_grass || covered_at(world, blocks, spot) {
            return Vec::new();
        }
        let kind = MobKind::PASSIVE[(self.rng.unit() * MobKind::PASSIVE.len() as f64) as usize];
        let room = PASSIVE_CAP - self.near(player.position, false);
        let group = (2 + (self.rng.unit() * 3.0) as usize).min(room);
        self.spawn_group(kind, spot, group)
    }

    fn spawn_group(&mut self, kind: MobKind, spot: [i32; 3], count: usize) -> Vec<Vec<u8>> {
        let mut payloads = Vec::new();
        for _ in 0..count {
            let position = [
                f64::from(spot[0]) + 0.5 + self.rng.spread(1.5),
                f64::from(spot[1]),
                f64::from(spot[2]) + 0.5 + self.rng.spread(1.5),
            ];
            let yaw = (self.rng.unit() * 360.0) as f32;
            payloads.extend(self.spawn(kind, position, yaw));
        }
        payloads
    }
}

/// A small push away from other mobs standing almost on the same spot, so a
/// crowd spreads out around its target instead of merging into one.
fn separations(list: &[Mob]) -> Vec<[f64; 2]> {
    list.iter()
        .map(|mob| {
            let mut push = [0.0; 2];
            for other in list.iter().filter(|other| other.id != mob.id) {
                let (dx, dz, length) = horizontal(other.position, mob.position);
                if length < SEPARATION && (mob.position[1] - other.position[1]).abs() < 1.0 {
                    let (ux, uz) = if length > 1.0e-6 {
                        (dx / length, dz / length)
                    } else {
                        let angle = f64::from(mob.id) * 2.399;
                        (angle.cos(), angle.sin())
                    };
                    push[0] += ux * SEPARATION_PUSH;
                    push[1] += uz * SEPARATION_PUSH;
                }
            }
            push
        })
        .collect()
}

fn despawns(mob: &Mob, players: &[PlayerTarget], day: bool, rng: &mut Rng) -> bool {
    let nearest = players
        .iter()
        .map(|player| horizontal(mob.position, player.position).2)
        .fold(f64::INFINITY, f64::min);
    nearest > DESPAWN_FAR || (day && mob.age > DESPAWN_AGE && rng.unit() < DAY_DESPAWN_CHANCE)
}

/// The feet height of the first spot at or near `around` in the column
/// `(x, z)` where a mob stands: solid ground, two free blocks above it and
/// no liquid.
fn ground_at(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    x: i32,
    z: i32,
    around: i32,
) -> Option<i32> {
    let free = |world: &mut ServerWorld, y: i32| {
        world.block(x, y, z).is_some_and(|state| {
            !is_solid(blocks, state) && blocks.render_class(state) != BlockRenderClass::Liquid
        })
    };
    let min_y = world.dimension().min_y;
    for y in (around - GROUND_SEARCH..=around + GROUND_SEARCH).rev() {
        if y <= min_y {
            break;
        }
        let ground = world
            .block(x, y - 1, z)
            .is_some_and(|state| blocks.render_class(state) == BlockRenderClass::Opaque);
        if ground && free(world, y) && free(world, y + 1) {
            return Some(y);
        }
    }
    None
}

/// Whether a solid block roofs the spot, which keeps daylight out.
fn covered_at(world: &mut ServerWorld, blocks: &BlockRegistry, spot: [i32; 3]) -> bool {
    (2..ROOF_SEARCH).any(|up| {
        world
            .block(spot[0], spot[1] + up, spot[2])
            .is_some_and(|state| is_solid(blocks, state))
    })
}

fn loot_drops(
    kind: MobKind,
    position: [f64; 3],
    rng: &mut Rng,
    items: &ItemRegistry,
) -> Vec<ItemDrop> {
    let mut drops = Vec::new();
    for &(name, low, high) in kind.loot() {
        let count = low + (rng.unit() * f64::from(high - low + 1)) as i32;
        if count <= 0 {
            continue;
        }
        let Some(index) = items.index(&format!("minecraft:{name}")) else {
            continue;
        };
        drops.push(ItemDrop {
            stack: Slot {
                count,
                item_id: i32::from(index),
                added: Vec::new(),
                removed: Vec::new(),
            },
            position,
            velocity: [rng.spread(0.1), 0.2, rng.spread(0.1)],
            pickup_delay: BLOCK_PICKUP_DELAY,
        });
    }
    drops
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v774::world::FlatBlocks;
    use mako_protocol::packet::packet_id;
    use mako_world_v774::Dimension;

    const BLOCKS_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
        "minecraft:dirt": {"states": [{"id": 10, "default": true}]},
        "minecraft:bedrock": {"states": [{"id": 85, "default": true}]}
    }"#;
    const ITEMS_REPORT: &[u8] = br#"{
        "minecraft:leather": {}, "minecraft:beef": {}, "minecraft:porkchop": {},
        "minecraft:mutton": {}, "minecraft:white_wool": {}, "minecraft:feather": {},
        "minecraft:chicken": {}, "minecraft:rotten_flesh": {}, "minecraft:bone": {},
        "minecraft:arrow": {}, "minecraft:gunpowder": {}, "minecraft:string": {},
        "minecraft:spider_eye": {}
    }"#;
    const STONE: u32 = 1;
    const NIGHT: i64 = 15_000;
    const DAY: i64 = 1_000;
    const REACH: f64 = 128.0;

    struct Rig {
        world: ServerWorld,
        blocks: BlockRegistry,
        items: ItemRegistry,
        mobs: Mobs,
        ground: f64,
    }

    impl Rig {
        fn new() -> Self {
            let blocks = BlockRegistry::from_blocks_report(BLOCKS_REPORT).unwrap();
            let world = ServerWorld::flat(Dimension::OVERWORLD, FlatBlocks::from_registry(&blocks));
            let ground = f64::from(world.surface_y());
            Self {
                world,
                blocks,
                items: ItemRegistry::from_items_report(ITEMS_REPORT).unwrap(),
                mobs: Mobs::new(7),
                ground,
            }
        }

        fn tick(&mut self, players: &[PlayerTarget], time: i64, natural: bool) -> MobTick {
            self.mobs
                .tick(&mut self.world, &self.blocks, players, time, REACH, natural)
        }

        fn spawn(&mut self, kind: MobKind, x: f64, z: f64) -> i32 {
            let payloads = self.mobs.spawn(kind, [x, self.ground, z], 0.0);
            assert!(!payloads.is_empty());
            self.mobs.iter().last().unwrap().id
        }

        fn hit(&mut self, id: i32, damage: f32) -> Option<Strike> {
            self.mobs.attack(id, 0.0, damage, 0.4, false, &self.items)
        }
    }

    fn player(x: f64, z: f64, y: f64) -> PlayerTarget {
        PlayerTarget {
            peer: 1,
            position: [x, y, z],
            vulnerable: true,
        }
    }

    fn ids(payloads: &[Vec<u8>]) -> Vec<i32> {
        payloads
            .iter()
            .map(|payload| packet_id(payload).unwrap())
            .collect()
    }

    #[test]
    fn mob_kinds_have_distinct_registry_ids_and_known_names() {
        let mut seen = Vec::new();
        for kind in MobKind::ALL {
            assert_eq!(MobKind::from_name(kind.name()), Some(kind));
            assert!(entity_dimensions(kind.name()).is_some(), "{kind:?}");
            assert!(!seen.contains(&kind.registry_id()));
            seen.push(kind.registry_id());
        }
        assert_eq!(MobKind::Cow.registry_id(), FIRST_MOB_KIND);
        assert_eq!(MobKind::from_name("minecraft:warden"), None);
    }

    #[test]
    fn a_mob_falls_and_stands_on_the_ground() {
        let mut rig = Rig::new();
        let id = rig
            .mobs
            .spawn(MobKind::Cow, [0.5, rig.ground + 5.0, 0.5], 0.0);
        assert!(!id.is_empty());
        let near = [player(2.0, 2.0, rig.ground)];
        for _ in 0..60 {
            rig.tick(&near, DAY, false);
        }
        let cow = rig.mobs.iter().next().unwrap();
        assert!(cow.on_ground);
        assert!((cow.position[1] - rig.ground).abs() < 1.0e-6, "{cow:?}");
    }

    #[test]
    fn passive_mobs_wander_but_stay_on_the_ground() {
        let mut rig = Rig::new();
        rig.spawn(MobKind::Pig, 0.5, 0.5);
        let near = [player(2.0, 2.0, rig.ground)];
        let mut farthest: f64 = 0.0;
        for _ in 0..1200 {
            rig.tick(&near, DAY, false);
            let pig = rig.mobs.iter().next().unwrap();
            farthest = farthest.max((pig.position[0] - 0.5).hypot(pig.position[2] - 0.5));
            assert!((pig.position[1] - rig.ground).abs() < 1.0e-6, "{pig:?}");
        }
        assert!(farthest > 1.0, "the pig walked {farthest} blocks");
    }

    #[test]
    fn mobs_far_from_every_player_do_not_tick() {
        let mut rig = Rig::new();
        rig.spawn(MobKind::Cow, 0.5, 0.5);
        let far = [player(5000.0, 5000.0, 0.0)];
        for _ in 0..50 {
            rig.tick(&far, DAY, false);
        }
        assert_eq!(rig.mobs.iter().next().unwrap().age, 0);
    }

    #[test]
    fn a_hit_hurts_knocks_back_and_scares_a_passive_mob() {
        let mut rig = Rig::new();
        let id = rig.spawn(MobKind::Cow, 0.5, 0.5);
        let strike = rig.hit(id, 4.0).unwrap();
        assert!(ids(&strike.payloads).contains(&HurtAnimation::ID));
        assert!(ids(&strike.payloads).contains(&Sound::ID));
        assert!(strike.drops.is_empty());
        let cow = rig.mobs.get(id).unwrap();
        assert_eq!(cow.health, 6.0);
        assert!(cow.velocity[2] > 0.3, "pushed along the attacker's look");
        assert!(cow.panic > 0);
        let near = [player(0.5, -3.0, rig.ground)];
        let z0 = cow.position[2];
        for _ in 0..30 {
            rig.tick(&near, DAY, false);
        }
        assert!(
            rig.mobs.get(id).unwrap().position[2] > z0 + 2.0,
            "it runs away from the attacker"
        );
    }

    #[test]
    fn hurt_immunity_only_lets_a_stronger_hit_through() {
        let mut rig = Rig::new();
        let id = rig.spawn(MobKind::Zombie, 0.5, 0.5);
        rig.hit(id, 4.0).unwrap();
        assert!(rig.hit(id, 3.0).is_none(), "weaker hits are ignored");
        assert!(rig.hit(id, 4.0).is_none());
        rig.hit(id, 6.0).unwrap();
        assert_eq!(rig.mobs.get(id).unwrap().health, 14.0, "only the excess");
        let near = [PlayerTarget {
            vulnerable: false,
            ..player(20.0, 20.0, rig.ground)
        }];
        for _ in 0..HURT_INVULNERABLE_TICKS + 1 {
            rig.tick(&near, DAY, false);
        }
        rig.hit(id, 2.0).unwrap();
        assert_eq!(rig.mobs.get(id).unwrap().health, 12.0);
    }

    #[test]
    fn killing_a_mob_plays_death_drops_loot_and_removes_it_a_second_later() {
        let mut rig = Rig::new();
        let id = rig.spawn(MobKind::Cow, 0.5, 0.5);
        let strike = rig.hit(id, 30.0).unwrap();
        let ids = ids(&strike.payloads);
        assert!(ids.contains(&EntityEvent::ID));
        assert!(ids.contains(&Sound::ID));
        let beef = rig.items.index("minecraft:beef").unwrap();
        let drop = strike
            .drops
            .iter()
            .find(|drop| drop.stack.item_id == i32::from(beef))
            .expect("a cow drops beef");
        assert!((1..=3).contains(&drop.stack.count));
        assert_eq!(drop.pickup_delay, BLOCK_PICKUP_DELAY);
        assert!(rig.hit(id, 30.0).is_none(), "a dying mob cannot be hit");
        let near = [player(0.5, 3.0, rig.ground)];
        let mut removed = false;
        for tick in 1..=DEATH_TICKS + 2 {
            let result = rig.tick(&near, DAY, false);
            let gone = ids_of(&result.payloads).contains(&RemoveEntities::ID);
            assert_eq!(gone, tick == DEATH_TICKS, "tick {tick}");
            removed |= gone;
        }
        assert!(removed);
        assert_eq!(rig.mobs.len(), 0);
    }

    fn ids_of(payloads: &[Vec<u8>]) -> Vec<i32> {
        ids(payloads)
    }

    #[test]
    fn every_mob_drops_what_the_wiki_lists() {
        for (kind, expected) in [
            (MobKind::Pig, "minecraft:porkchop"),
            (MobKind::Sheep, "minecraft:mutton"),
            (MobKind::Sheep, "minecraft:white_wool"),
            (MobKind::Chicken, "minecraft:chicken"),
        ] {
            let mut rig = Rig::new();
            let id = rig.spawn(kind, 0.5, 0.5);
            let strike = rig.hit(id, 99.0).unwrap();
            let wanted = i32::from(rig.items.index(expected).unwrap());
            assert!(
                strike.drops.iter().any(|d| d.stack.item_id == wanted),
                "{kind:?} drops {expected}"
            );
        }
        let mut rig = Rig::new();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..80 {
            for kind in [
                MobKind::Zombie,
                MobKind::Skeleton,
                MobKind::Creeper,
                MobKind::Spider,
            ] {
                let id = rig.spawn(kind, 0.5, 0.5);
                for drop in rig.hit(id, 99.0).unwrap().drops {
                    seen.insert(
                        rig.items
                            .name(drop.stack.item_id as u16)
                            .unwrap()
                            .to_string(),
                    );
                    assert!(drop.stack.count >= 1 && drop.stack.count <= 2);
                }
            }
        }
        for name in [
            "rotten_flesh",
            "bone",
            "arrow",
            "gunpowder",
            "string",
            "spider_eye",
        ] {
            assert!(seen.contains(&format!("minecraft:{name}")), "{name}");
        }
    }

    #[test]
    fn a_critical_hit_shows_the_crit_animation() {
        let mut rig = Rig::new();
        let id = rig.spawn(MobKind::Zombie, 0.5, 0.5);
        let strike = rig
            .mobs
            .attack(id, 0.0, 10.0, 0.4, true, &rig.items)
            .unwrap();
        assert!(ids(&strike.payloads).contains(&Animate::ID));
    }

    #[test]
    fn a_zombie_walks_to_the_player_and_hits_every_second() {
        let mut rig = Rig::new();
        rig.spawn(MobKind::Zombie, 0.5, 8.5);
        let target = [player(0.5, 0.5, rig.ground)];
        let mut hits = Vec::new();
        for tick in 0..120 {
            let result = rig.tick(&target, NIGHT, false);
            hits.extend(result.hits.into_iter().map(|hit| (tick, hit)));
        }
        assert!(hits.len() >= 3, "{hits:?}");
        assert!(
            hits.iter()
                .all(|(_, hit)| hit.damage == 3.0 && hit.peer == 1)
        );
        let gaps: Vec<i32> = hits.windows(2).map(|pair| pair[1].0 - pair[0].0).collect();
        assert!(
            gaps.iter().all(|gap| *gap >= MELEE_COOLDOWN as i32),
            "{gaps:?}"
        );
        let zombie = rig.mobs.iter().next().unwrap();
        assert!(zombie.position[2] < 2.0);
    }

    #[test]
    fn a_zombie_ignores_players_that_cannot_be_hurt() {
        let mut rig = Rig::new();
        rig.spawn(MobKind::Zombie, 0.5, 8.5);
        let creative = [PlayerTarget {
            vulnerable: false,
            ..player(0.5, 0.5, rig.ground)
        }];
        for _ in 0..100 {
            let result = rig.tick(&creative, NIGHT, false);
            assert!(result.hits.is_empty());
        }
    }

    #[test]
    fn a_zombie_jumps_up_a_one_block_step() {
        let mut rig = Rig::new();
        let ground = rig.ground as i32;
        for z in -3..=3 {
            rig.world.set_block(0, ground, z, STONE);
        }
        rig.spawn(MobKind::Zombie, 0.5, 6.5);
        let target = [PlayerTarget {
            vulnerable: true,
            ..player(0.5, -5.5, rig.ground + 1.0)
        }];
        for _ in 0..140 {
            rig.tick(&target, NIGHT, false);
        }
        let zombie = rig.mobs.iter().next().unwrap();
        assert!(zombie.position[2] < -3.5, "{zombie:?}");
    }

    #[test]
    fn a_skeleton_keeps_its_distance_and_does_not_hit() {
        let mut rig = Rig::new();
        rig.spawn(MobKind::Skeleton, 0.5, 12.5);
        let target = [player(0.5, 0.5, rig.ground)];
        for _ in 0..200 {
            assert!(rig.tick(&target, NIGHT, false).hits.is_empty());
        }
        let skeleton = rig.mobs.iter().next().unwrap();
        let distance = skeleton.position[2] - 0.5;
        assert!((SKELETON_KEEP_AWAY - 1.0..SKELETON_KEEP_AWAY + 1.0).contains(&distance));
    }

    #[test]
    fn a_creeper_hisses_then_explodes_next_to_the_player() {
        let mut rig = Rig::new();
        rig.spawn(MobKind::Creeper, 0.5, 2.5);
        let target = [player(0.5, 0.5, rig.ground)];
        let first = rig.tick(&target, NIGHT, false);
        assert!(ids(&first.payloads).contains(&Sound::ID), "primed hiss");
        assert!(rig.mobs.iter().next().unwrap().fuse.is_some());
        let mut hits = Vec::new();
        let mut removed = false;
        for _ in 0..CREEPER_FUSE + 5 {
            let result = rig.tick(&target, NIGHT, false);
            removed |= ids(&result.payloads).contains(&RemoveEntities::ID);
            hits.extend(result.hits);
        }
        assert!(removed);
        assert_eq!(rig.mobs.len(), 0);
        let [hit] = hits[..] else {
            panic!("one explosion hit: {hits:?}");
        };
        assert!(hit.damage >= 8.0 && hit.damage <= 22.0, "{hit:?}");
    }

    #[test]
    fn a_creeper_that_loses_the_player_stops_the_fuse() {
        let mut rig = Rig::new();
        let id = rig.spawn(MobKind::Creeper, 0.5, 2.5);
        rig.tick(&[player(0.5, 0.5, rig.ground)], NIGHT, false);
        assert!(rig.mobs.get(id).unwrap().fuse.is_some());
        rig.tick(&[player(0.5, 30.0, rig.ground)], NIGHT, false);
        assert!(rig.mobs.get(id).unwrap().fuse.is_none());
    }

    #[test]
    fn passive_mobs_spawn_on_grass_up_to_the_cap_and_only_in_groups() {
        let mut rig = Rig::new();
        let target = [PlayerTarget {
            vulnerable: false,
            ..player(0.5, 0.5, rig.ground)
        }];
        let mut announced = 0;
        for _ in 0..3000 {
            let result = rig.tick(&target, DAY, true);
            announced += ids(&result.payloads)
                .iter()
                .filter(|id| **id == SpawnEntity::ID)
                .count();
            assert!(rig.mobs.iter().filter(|m| !m.kind.hostile()).count() <= PASSIVE_CAP);
        }
        let passive = rig.mobs.iter().filter(|mob| !mob.kind.hostile()).count();
        assert_eq!(passive, PASSIVE_CAP, "the cap fills up");
        assert_eq!(announced, rig.mobs.len());
        assert!(rig.mobs.iter().all(|mob| !mob.kind.hostile()));
        for mob in rig.mobs.iter() {
            assert!((mob.position[1] - rig.ground).abs() < 1.0e-6);
        }
    }

    #[test]
    fn hostile_mobs_spawn_at_night_up_to_the_cap_and_not_in_daylight() {
        let mut rig = Rig::new();
        let target = [PlayerTarget {
            vulnerable: false,
            ..player(0.5, 0.5, rig.ground)
        }];
        for _ in 0..2000 {
            rig.tick(&target, DAY, true);
        }
        assert!(
            rig.mobs.iter().all(|mob| !mob.kind.hostile()),
            "daylight on open ground spawns no monsters"
        );
        for _ in 0..4000 {
            rig.tick(&target, NIGHT, true);
            assert!(rig.mobs.iter().filter(|m| m.kind.hostile()).count() <= HOSTILE_CAP);
        }
        let hostile: Vec<&Mob> = rig.mobs.iter().filter(|mob| mob.kind.hostile()).collect();
        assert_eq!(hostile.len(), HOSTILE_CAP);
        for mob in hostile {
            let distance = (mob.position[0] - 0.5).hypot(mob.position[2] - 0.5);
            assert!(distance >= 20.0, "spawned {distance} blocks away");
        }
    }

    #[test]
    fn hostile_mobs_despawn_when_the_player_is_far_or_the_day_comes() {
        let mut rig = Rig::new();
        rig.spawn(MobKind::Zombie, 0.5, 0.5);
        let far = [PlayerTarget {
            vulnerable: false,
            ..player(70.0, 0.5, rig.ground)
        }];
        let result = rig.tick(&far, NIGHT, false);
        assert!(ids(&result.payloads).contains(&RemoveEntities::ID));
        assert_eq!(rig.mobs.len(), 0);

        rig.spawn(MobKind::Zombie, 0.5, 0.5);
        let near = [PlayerTarget {
            vulnerable: false,
            ..player(10.0, 0.5, rig.ground)
        }];
        for _ in 0..5000 {
            rig.tick(&near, DAY, false);
        }
        assert_eq!(rig.mobs.len(), 0, "burns away in the morning");
    }

    #[test]
    fn passive_mobs_round_trip_through_the_save_format() {
        let mut rig = Rig::new();
        let cow = rig.spawn(MobKind::Cow, 3.5, -2.5);
        rig.spawn(MobKind::Zombie, 1.5, 1.5);
        rig.hit(cow, 3.0).unwrap();
        let saved = rig.mobs.to_saved();
        assert_eq!(saved.len(), 1, "hostile mobs are not kept");
        assert_eq!(saved[0].kind, "minecraft:cow");
        assert_eq!(saved[0].health, 7.0);
        let restored = Mobs::restore(9, &saved);
        let mob = restored.iter().next().unwrap();
        assert_eq!(mob.kind, MobKind::Cow);
        assert_eq!(mob.position, [3.5, rig.ground, -2.5]);
        assert_eq!(mob.health, 7.0);
        let unknown = SavedMobV774 {
            kind: "minecraft:warden".into(),
            ..saved[0].clone()
        };
        assert_eq!(Mobs::restore(9, &[unknown]).len(), 0);
    }

    #[test]
    fn a_mob_that_is_only_reachable_close_to_its_box_counts_the_gap() {
        let mut rig = Rig::new();
        let id = rig.spawn(MobKind::Cow, 0.5, 0.5);
        let cow = rig.mobs.get(id).unwrap();
        let eye = [0.5, rig.ground + 1.0, 3.0];
        let reach = cow.reach_from(eye);
        assert!((reach - (3.0 - 0.5 - 0.45)).abs() < 1.0e-6, "{reach}");
        assert_eq!(cow.reach_from([0.5, rig.ground + 0.5, 0.5]), 0.0);
    }

    const WATER: u32 = 11;

    fn rig_with_water() -> Rig {
        let mut rig = Rig::new();
        rig.blocks = BlockRegistry::from_blocks_report(
            br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
            "minecraft:dirt": {"states": [{"id": 10, "default": true}]},
            "minecraft:water": {"states": [{"id": 11, "default": true}]},
            "minecraft:bedrock": {"states": [{"id": 85, "default": true}]}
        }"#,
        )
        .unwrap();
        rig
    }

    #[test]
    fn a_zombie_dives_to_a_player_standing_under_water_and_hits() {
        let mut rig = rig_with_water();
        let g = rig.ground as i32;
        for x in -6..=6 {
            for z in -6..=6 {
                for y in g..g + 3 {
                    rig.world.set_block(x, y, z, WATER);
                }
            }
        }
        let payloads = rig
            .mobs
            .spawn(MobKind::Zombie, [4.5, rig.ground + 2.0, 0.5], 0.0);
        assert!(!payloads.is_empty());
        let target = [player(0.5, 0.5, rig.ground)];
        let mut hits = 0;
        for _ in 0..300 {
            hits += rig.tick(&target, NIGHT, false).hits.len();
        }
        assert!(hits >= 3, "the zombie reaches the diver: {hits}");
        let zombie = rig.mobs.iter().next().unwrap();
        assert!(zombie.position[1] < rig.ground + 1.0, "{zombie:?}");
    }

    #[test]
    fn passive_mobs_float_at_the_surface_instead_of_sinking_or_shooting_up() {
        let mut rig = rig_with_water();
        let g = rig.ground as i32;
        for x in -6..=6 {
            for z in -6..=6 {
                for y in g..g + 3 {
                    rig.world.set_block(x, y, z, WATER);
                }
            }
        }
        rig.mobs.spawn(MobKind::Cow, [0.5, rig.ground, 0.5], 0.0);
        let near = [PlayerTarget {
            vulnerable: false,
            ..player(10.0, 0.5, rig.ground)
        }];
        for _ in 0..200 {
            rig.tick(&near, DAY, false);
            let cow = rig.mobs.iter().next().unwrap();
            assert!(cow.position[1] <= rig.ground + 3.6, "{cow:?}");
        }
        let cow = rig.mobs.iter().next().unwrap();
        assert!(cow.position[1] > rig.ground + 1.5, "{cow:?}");
    }

    #[test]
    fn zombies_on_a_dune_come_down_to_the_player_and_hit() {
        let mut rig = Rig::new();
        let g = rig.ground as i32;
        for x in 1..14 {
            for z in -8..8 {
                for y in g..g + 2 {
                    rig.world.set_block(x, y, z, STONE);
                }
            }
        }
        for _ in 0..4 {
            rig.mobs
                .spawn(MobKind::Zombie, [8.5, rig.ground + 2.0, 0.5], 0.0);
        }
        let target = [player(0.5, 0.5, rig.ground)];
        let mut hits = 0;
        for _ in 0..400 {
            hits += rig.tick(&target, NIGHT, false).hits.len();
        }
        assert!(hits >= 4, "{hits}");
        for zombie in rig.mobs.iter() {
            assert!(
                (zombie.position[1] - rig.ground).abs() < 1.0e-6,
                "{zombie:?}"
            );
            let distance = (zombie.position[0] - 0.5).hypot(zombie.position[2] - 0.5);
            assert!(distance < 2.0, "{distance}");
        }
    }

    #[test]
    fn a_zombie_never_hits_through_two_blocks_of_height() {
        let mut rig = Rig::new();
        let g = rig.ground as i32;
        for x in -4..=4 {
            for z in -4..=4 {
                for y in g..g + 2 {
                    rig.world.set_block(x, y, z, STONE);
                }
            }
        }
        rig.mobs
            .spawn(MobKind::Zombie, [0.5, rig.ground + 2.0, 1.5], 0.0);
        let target = [player(0.5, 0.5, rig.ground)];
        for _ in 0..20 {
            let hits = rig.tick(&target, NIGHT, false).hits;
            assert!(
                hits.is_empty(),
                "a zombie two blocks above cannot hit: {hits:?}"
            );
        }
    }

    #[test]
    fn a_crowd_of_zombies_spreads_out_around_the_player() {
        let mut rig = Rig::new();
        for i in 0..6 {
            rig.mobs.spawn(
                MobKind::Zombie,
                [0.5, rig.ground, 6.0 + f64::from(i) * 0.01],
                0.0,
            );
        }
        let target = [player(0.5, 0.5, rig.ground)];
        for _ in 0..200 {
            rig.tick(&target, NIGHT, false);
        }
        let spots: Vec<[f64; 3]> = rig.mobs.iter().map(|mob| mob.position).collect();
        for (i, a) in spots.iter().enumerate() {
            for b in &spots[i + 1..] {
                assert!((a[0] - b[0]).hypot(a[2] - b[2]) > 0.15, "{a:?} {b:?}");
            }
        }
    }
}
