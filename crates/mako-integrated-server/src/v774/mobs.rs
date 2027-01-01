//! Mobs of the singleplayer world: natural spawning, physics, a little AI,
//! fighting and drops, plus the packets that show them to clients.
//!
//! Numbers come from the Minecraft Wiki (Mob, Spawn, Damage, Knockback,
//! Experience pages) and from the real 1.21.11 server's packet stream
//! (`traces/1.21.11-entity-state`: spawn, hurt, death and removal packets).
//! Mobs steer in a straight line toward their goal (no pathfinding yet) and
//! see solid full blocks only.

use mako_protocol::v774::slot::Slot;
use mako_world_v774::{BlockRegistry, ItemRegistry};

mod arrows;
mod collision;
mod combat;
mod difficulty;
mod explosion;
mod file;
mod gear;
mod goals;
mod husbandry;
mod jockey;
mod kinds;
mod lightning;
mod loot;
mod movement;
mod orbs;
mod packets;
mod shade;
mod sounds;
mod spawn_lists;
mod spawning;
mod tick;
mod visited;

pub(super) use collision::fits;
pub use combat::{Attacker, armour_applies, armour_piece, armour_reduction, hit_knockback, weapon};
pub use difficulty::Difficulty;
pub use explosion::{Blast, blast_knockback};
pub use file::OtherMobs;
pub(super) use file::{parse as parse_file, text as file_text};
pub use husbandry::{Husbandry, ItemUse};
pub use kinds::MobKind;
pub(crate) use lightning::DAMAGE_LIGHTNING;
pub(super) use orbs::ORB_LIFETIME;
pub(super) use sounds::{named_sound_payload, sound_payload};
pub use spawn_lists::SpawnLists;

use super::commands::Sky;
use super::game_data::EntityIds;
use super::item_data::Budget;
use super::items::{ItemDrop, Rng};
use super::save::{MAX_SAVED_MOBS, SavedMobV774, SavedMobsV774};
use super::server::angle_byte;
use super::world::ServerWorld;
use arrows::Arrow;
use gear::Gear;
use jockey::Jockey;
pub use loot::ENCHANTMENT as LOOTING;
use mako_physics_v774::BlockPhysicsTable;
use orbs::Orb;
use visited::Visited;

const ID_BASE: i32 = 0x2000_0000;
const UUID_PREFIX: u128 = 0x6d61_6b6f_6d6f_6200 << 64;

/// The server's sync interval for living entities.
const SYNC_INTERVAL: u64 = 3;
/// Entity event 3: the entity died. 60: the poof of its removal.
const EVENT_DEATH: i8 = 3;
const EVENT_POOF: i8 = 60;
/// `damage_type` ids in the registry order of 1.21.11 (alphabetical; `explosion` 9, `generic`
/// 18 and `trident` 45 were read from real packets, the others sit between them).
pub const DAMAGE_EXPLOSION: i32 = 9;
pub const DAMAGE_GENERIC: i32 = 18;
pub const DAMAGE_MOB_ATTACK: i32 = 28;
pub const DAMAGE_MOB_PROJECTILE: i32 = 30;
pub const DAMAGE_ON_FIRE: i32 = 31;
pub const DAMAGE_PLAYER_ATTACK: i32 = 34;
pub const DAMAGE_FALL: i32 = 10;
pub const DAMAGE_GENERIC_KILL: i32 = 19;

/// Ticks a day has; night for monsters runs from 13000 to 23000.
const DAY_LENGTH: i64 = 24_000;
const VOID_DEPTH: f64 = 64.0;

/// A player as the mobs see them.
#[derive(Debug, Clone, Copy)]
pub struct PlayerRef {
    pub peer: u64,
    pub entity_id: i32,
    pub position: [f64; 3],
    /// Survival and not dead: the only players mobs attack.
    pub targetable: bool,
    /// Item ids in the main and off hand, 0 for an empty one.
    pub held: [i32; 2],
    /// The loaded area around the player, in chunks.
    pub radius: i32,
}

const PLAYER_WIDTH: f64 = 0.6;
const PLAYER_HEIGHT: f64 = 1.8;
const PLAYER_EYE: f64 = 1.62;

/// What a mob wants to do this tick.
#[derive(Debug, Clone, Copy, Default)]
struct Intent {
    /// Walk toward this point (x, z) at this fraction of the speed.
    walk_to: Option<([f64; 2], f64)>,
    look_at: Option<[f64; 3]>,
    /// Keep still and face this way (a creeper swelling).
    hold: bool,
    /// Forward and leftward input while circling a target.
    strafe: Option<[f64; 2]>,
    /// Degrees the head may turn this tick; 0 means the idle 10.
    turn: f32,
}

#[derive(Debug, Clone, Copy)]
enum Goal {
    Idle {
        ticks: u32,
    },
    Wander {
        target: [f64; 2],
        ticks: u32,
        speed: f64,
    },
}

#[derive(Debug, Clone)]
pub struct Mob {
    pub id: i32,
    pub kind: MobKind,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub head_yaw: f32,
    pub health: f32,
    pub on_ground: bool,
    pub age: u32,
    /// Ticks of invulnerability left after a hit.
    pub hurt_time: u32,
    last_damage: f32,
    /// The age at which a player last hit it.
    player_hit: Option<u32>,
    /// Ticks a monster has had nothing to do with anyone near, for despawning.
    idle: u32,
    /// Zero while alive; counts up to `DEATH_TICKS` once dead.
    pub death_time: u32,
    pub burning: u32,
    goal: Goal,
    look_ticks: u32,
    look_target: Option<[f64; 3]>,
    attack_cooldown: u32,
    /// Creeper fuse in ticks, 0 while idle.
    pub fuse: i32,
    pub swelling: bool,
    pub farm: Husbandry,
    target: Option<i32>,
    provoked: bool,
    persistent: bool,
    fall_distance: f64,
    sent_position: [f64; 3],
    sent_velocity: [f64; 3],
    sent_yaw: i8,
    sent_pitch: i8,
    sent_head: i8,
    sent_flags: i8,
    /// Set when the mob vanishes without dying (a creeper that blew up).
    discard: bool,
    /// Fall distance of the last landing that is worth damage.
    landed_fall: f64,
    panic_speed: f64,
    /// The last move ran into a block sideways.
    blocked: bool,
    /// Waypoints (cell middles) still to walk, nearest first.
    path: Vec<[f64; 2]>,
    path_goal: [f64; 2],
    stuck: u32,
    path_cooldown: u32,
    /// Ticks a zombie has pushed on the same wooden door (Hard only).
    door_ticks: u32,
    ambient_time: i32,
    refuge: Option<shade::Refuge>,
    bow: Bow,
    /// What it wears and holds, once it has been dressed.
    gear: Option<Gear>,
    /// The Looting of the weapon that hits it.
    looting: i32,
    jockey: Jockey,
    aggressive: bool,
    /// Ticks spent walking at the target since it last stood still or hit.
    chase_ticks: u32,
    /// The tick in which a zombie last began to go for its target.
    chase_began: Option<u64>,
    sent_living_flags: i8,
    sent_mob_flags: i8,
    sent_climbing: i8,
    /// A spider's last look at the light around it.
    bright: bool,
    /// The target hit this mob, or a zombie nearby.
    grudge: bool,
    /// Ticks the target has been out of sight.
    unseen: u32,
    step_distance: f64,
    rng: Rng,
}

/// What a skeleton's bow goal remembers.
#[derive(Debug, Clone, Copy, Default)]
struct Bow {
    drawing: Option<u32>,
    wait: i32,
    /// Ticks the target has been in sight (positive) or out of it (negative).
    seen: i32,
    strafing: i32,
    left: bool,
    back: bool,
}

impl Mob {
    fn new(id: i32, kind: MobKind, position: [f64; 3], yaw: f32, rng_seed: u64) -> Self {
        let mut rng = Rng::new(rng_seed);
        let wait = 20 + (rng.unit() * 100.0) as u32;
        Self {
            id,
            kind,
            position,
            velocity: [0.0; 3],
            yaw,
            pitch: 0.0,
            head_yaw: yaw,
            health: kind.max_health(),
            on_ground: false,
            age: 0,
            hurt_time: 0,
            last_damage: 0.0,
            death_time: 0,
            burning: 0,
            goal: Goal::Idle { ticks: wait },
            look_ticks: 0,
            look_target: None,
            attack_cooldown: 0,
            fuse: 0,
            swelling: false,
            farm: Husbandry::default(),
            target: None,
            provoked: false,
            persistent: false,
            idle: 0,
            player_hit: None,
            fall_distance: 0.0,
            sent_position: position,
            sent_velocity: [0.0; 3],
            sent_yaw: angle_byte(yaw),
            sent_pitch: 0,
            sent_head: angle_byte(yaw),
            sent_flags: 0,
            discard: false,
            landed_fall: 0.0,
            panic_speed: 1.0,
            blocked: false,
            path: Vec::new(),
            path_goal: [0.0; 2],
            stuck: 0,
            path_cooldown: 0,
            door_ticks: 0,
            ambient_time: 0,
            refuge: None,
            bow: Bow::default(),
            gear: None,
            looting: 0,
            jockey: Jockey::default(),
            aggressive: false,
            chase_ticks: 0,
            chase_began: None,
            sent_living_flags: 0,
            sent_mob_flags: 0,
            sent_climbing: 0,
            bright: false,
            grudge: false,
            unseen: 0,
            step_distance: 0.0,
            rng,
        }
    }

    pub fn is_dead(&self) -> bool {
        self.death_time > 0
    }

    /// Whether it may be put aside while nobody is near. Monsters and their chickens vanish on
    /// their own instead.
    fn can_wait(&self) -> bool {
        let leaves = self.kind.hostile() || self.jockey.ridden || self.jockey.rider.is_some();
        !leaves && !self.is_dead() && !self.discard
    }

    fn forget(&mut self) {
        self.target = None;
        self.grudge = false;
        self.unseen = 0;
    }

    /// Stops a walk that nothing but the mob itself wanted.
    fn end_walk(&mut self) {
        if matches!(self.goal, Goal::Wander { .. }) {
            self.goal = Goal::Idle { ticks: 0 };
        }
    }

    fn hunt(&mut self, player: i32) {
        self.target = Some(player);
        self.grudge = true;
        self.unseen = 0;
    }

    fn centre(&self) -> [f64; 3] {
        let (_, height) = self.size();
        [
            self.position[0],
            self.position[1] + height / 2.0,
            self.position[2],
        ]
    }
}

/// A hit on a player, for the server to apply.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerHit {
    pub entity_id: i32,
    pub amount: f32,
    /// The attacker's position, for the knockback direction.
    pub from: [f64; 3],
    /// Its number and what it is: a creeper that blew up can't be asked any more.
    pub attacker: Option<(i32, MobKind)>,
    pub damage_type: i32,
    /// Knockback strength (0 for none).
    pub knockback: f64,
}

/// What a tick of the mobs asks the rest of the server to do.
#[derive(Debug, Default)]
pub struct MobOutput {
    pub broadcast: Vec<Vec<u8>>,
    pub hits: Vec<PlayerHit>,
    pub drops: Vec<ItemDrop>,
    pub blocks: Vec<([i32; 3], u32)>,
    /// (peer, experience points) taken by a player.
    pub experience: Vec<(u64, i32)>,
    /// Creeper blasts; the server sends each player the blast packet with their own knockback.
    pub blasts: Vec<Blast>,
}

pub struct World<'a> {
    pub world: &'a mut ServerWorld,
    pub blocks: &'a BlockRegistry,
    pub items: &'a ItemRegistry,
    pub physics: &'a BlockPhysicsTable,
}

#[derive(Debug, Default)]
pub struct Mobs {
    list: Vec<Mob>,
    /// The animals that nobody is near, by chunk. They wait there, and no player knows of them.
    parked: std::collections::BTreeMap<(i32, i32), Vec<Mob>>,
    orbs: Vec<Orb>,
    arrows: Vec<Arrow>,
    next_id: i32,
    ticks: u64,
    rng: Option<Rng>,
    populated: Visited,
    /// Mobs of the file that this version cannot show (see `file.rs`).
    others: OtherMobs,
    pending_loot: Vec<PendingLoot>,
    /// Dropped pieces of equipment, still without their wear.
    pending_gear: Vec<(Slot, [f64; 3])>,
    bolts: Vec<lightning::Bolt>,
    spawn_time: i64,
    sky: Sky,
    lists: std::sync::Arc<SpawnLists>,
    /// The `doMobSpawning` rule turned off.
    no_spawning: bool,
    difficulty: Difficulty,
    entity_ids: EntityIds,
}

#[derive(Debug, Clone)]
struct PendingLoot {
    name: String,
    count: i32,
    position: [f64; 3],
}

impl Mobs {
    pub fn new(seed: u64) -> Self {
        Self {
            rng: Some(Rng::new(seed)),
            ..Self::default()
        }
    }

    fn rng(&mut self) -> &mut Rng {
        self.rng.get_or_insert_with(|| Rng::new(1))
    }

    /// Turns natural spawning off or on (the `doMobSpawning` game rule).
    pub fn set_spawning(&mut self, on: bool) {
        self.no_spawning = !on;
    }

    pub(super) fn set_entity_ids(&mut self, ids: EntityIds) {
        self.entity_ids = ids;
    }

    /// What may appear in each biome.
    pub fn set_spawn_lists(&mut self, lists: std::sync::Arc<SpawnLists>) {
        self.lists = lists;
    }

    pub fn set_sky(&mut self, sky: Sky) {
        self.sky = sky;
    }

    pub fn difficulty(&self) -> Difficulty {
        self.difficulty
    }

    pub fn set_difficulty(&mut self, difficulty: Difficulty) {
        self.difficulty = difficulty;
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Mob> {
        self.list.iter()
    }

    pub fn get(&self, id: i32) -> Option<&Mob> {
        self.list.iter().find(|mob| mob.id == id)
    }

    pub fn orb_count(&self) -> usize {
        self.orbs.len()
    }

    pub fn arrow_count(&self) -> usize {
        self.arrows.len()
    }

    /// Marks chunks as already populated with their animals (they exist in the save).
    pub fn mark_populated(&mut self, chunks: impl IntoIterator<Item = (i32, i32)>) {
        chunks.into_iter().for_each(|at| self.populated.insert(at));
    }

    fn allocate(&mut self) -> i32 {
        let id = ID_BASE + self.next_id;
        self.next_id = (self.next_id + 1) & 0x0fff_ffff;
        id
    }

    /// Adds a mob and returns the packets that show it.
    pub fn spawn(&mut self, kind: MobKind, position: [f64; 3], yaw: f32) -> (i32, Vec<Vec<u8>>) {
        let payloads = self.spawn_with(kind, position, yaw, Husbandry::default(), false);
        (self.list.last().map_or(0, |mob| mob.id), payloads)
    }

    fn spawn_with(
        &mut self,
        kind: MobKind,
        position: [f64; 3],
        yaw: f32,
        farm: Husbandry,
        persistent: bool,
    ) -> Vec<Vec<u8>> {
        let id = self.allocate();
        let seed = (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.ticks;
        let mut mob = Mob::new(id, kind, position, yaw, seed);
        mob.farm = farm;
        mob.persistent = persistent;
        let payloads = mob.spawn_payloads(&self.entity_ids);
        self.list.push(mob);
        payloads
    }

    /// The mobs that stay with the world (the ones dying or about to vanish are left out).
    pub fn to_saved(&self, items: &ItemRegistry) -> SavedMobsV774 {
        let mut budget = Budget::world();
        let (populated, populated_far) = self.populated.to_saved();
        let mut saved = SavedMobsV774 {
            mobs: self
                .list
                .iter()
                .chain(self.parked.values().flatten())
                .filter(|mob| {
                    !mob.is_dead()
                        && !mob.discard
                        && mob.health.is_finite()
                        && mob.position.iter().all(|v| v.is_finite())
                })
                .map(|mob| SavedMobV774 {
                    kind: mob.kind.name().to_string(),
                    position: mob.position,
                    yaw: mob.yaw,
                    health: mob.health,
                    age: mob.age,
                    persistent: mob.persistent,
                    colour: mob.farm.colour,
                    sheared: mob.farm.sheared,
                    growth: mob.farm.growth,
                    breed_wait: mob.farm.breed_wait(),
                    rides: mob.jockey.steed.is_some(),
                    ridden: mob.jockey.ridden,
                    gear: mob
                        .gear
                        .as_ref()
                        .map(|gear| gear.to_saved(items, &mut budget)),
                })
                .collect(),
            others: self.others.clone(),
            orbs: self.saved_orbs(),
            populated,
            populated_far,
        };
        // Those that have no room wait in the file until they do.
        let more = saved.mobs.split_off(MAX_SAVED_MOBS.min(saved.mobs.len()));
        if !more.is_empty() {
            saved.others = saved.others.with(&more);
        }
        saved
    }

    /// Puts saved mobs back.
    pub fn restore(&mut self, saved: &SavedMobsV774, items: &ItemRegistry) {
        self.mark_populated(saved.populated.iter().map(|c| (c[0], c[1])));
        for region in &saved.populated_far {
            self.populated.restore(region);
        }
        self.others = saved.others.clone();
        self.restore_orbs(&saved.orbs);
        for entry in &saved.mobs {
            let Some(kind) = MobKind::from_name(&entry.kind) else {
                continue;
            };
            self.spawn(kind, entry.position, entry.yaw);
            if let Some(mob) = self.list.last_mut() {
                mob.health = entry.health.clamp(0.5, kind.max_health());
                mob.age = entry.age;
                mob.persistent = entry.persistent;
                mob.farm.colour = entry.colour.min(15);
                mob.farm.sheared = entry.sheared;
                mob.farm.growth = entry.growth.clamp(0, 24_000);
                mob.farm.set_breed_wait(entry.breed_wait);
                mob.jockey.steed = entry.rides.then_some(0);
                mob.jockey.ridden = entry.ridden;
                let gear = entry.gear.as_ref();
                mob.gear = gear.map(|gear| Gear::from_saved(gear, items));
            }
        }
        self.remount();
    }

    /// The packets that show everything to a player who just joined.
    pub fn announce(&self) -> Vec<Vec<u8>> {
        let ids = &self.entity_ids;
        let mobs = self.list.iter().flat_map(|mob| mob.spawn_payloads(ids));
        let mut payloads: Vec<Vec<u8>> = mobs.collect();
        let ridden = self.list.iter().filter(|mob| mob.jockey.rider.is_some());
        payloads.extend(ridden.filter_map(Mob::passengers_payload));
        payloads.extend(self.orbs.iter().flat_map(|orb| orb.spawn_payloads(ids)));
        payloads.extend(
            self.arrows
                .iter()
                .flat_map(|arrow| arrow.spawn_payloads(ids)),
        );
        payloads
    }

    /// Moves a mob, as `/tp` does. Everybody hears of it with its next movement.
    pub fn put(&mut self, id: i32, position: [f64; 3]) {
        if let Some(mob) = self.list.iter_mut().find(|mob| mob.id == id) {
            mob.position = position;
            mob.velocity = [0.0; 3];
        }
    }
}

#[cfg(test)]
mod tests;
