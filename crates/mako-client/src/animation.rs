use std::collections::HashMap;

use crate::creature::{Creature, DRAGON, SQUID, Stance, Surroundings, feels_surroundings};
use glam::{DVec3, Vec3};
use mako_particles::living::Body;
use mako_render::CapeShape;
use mako_world::{Entities, Entity, EntityKind, OBJECT_ARMOR_STAND, Smoothed};

use crate::cape_cloth::CapeCloth;
use crate::net::EntityEvent;
use crate::sim::TICK_SECONDS;

const SWING_TICKS: i32 = 6;
const HURT_LIMB_AMOUNT: f32 = 1.5;
const HURT_TICKS: i32 = 10;
const DEATH_TICKS: i32 = 20;
const DRAGON_DEATH_TICKS: i32 = 200;
/// How fast a dying dragon rises.
const DRAGON_RISE: f64 = 0.1;
const SHAKE_TICKS: i32 = 40;
const HIT_TICKS: i32 = 10;
const META_HIT_TIME: usize = 17;
const FUSE_TICKS: i32 = 30;
const FUSE_SCALE: f32 = 28.0;
const CREEPER: u8 = 50;
const CHICKEN: u8 = 93;
const WOLF: u8 = 95;
const WOLF_BEGGING_INDEX: usize = 19;
const BEG_EASE: f32 = 0.4;
const WING_STEP: f32 = 0.3;
const WING_PHASE_STEP: f32 = 1.8;

pub fn wing_angle(phase: f32, spread: f32) -> f32 {
    (phase.sin() + 1.0) * spread
}
const CREEPER_FUSE_INDEX: usize = 16;
const MAX_CATCH_UP_TICKS: u32 = 10;
const BODY_TURN: f32 = 0.3;
const BODY_LIMIT: f32 = 75.0;
const BODY_CATCH_UP: f32 = 0.2;
const MOVING_SQ: f64 = 0.0025;
/// A mob that moved turns its body at once, one that stands does so after it has looked for a while.
const MOB_MOVING_SQ: f64 = 2.5e-7;
const LOOK_AROUND: f32 = 15.0;
const LOOK_TICKS: f32 = 10.0;
/// How far the head of a rider turns on a living vehicle.
const RIDER_LIMIT: f32 = 85.0;
const HORSE: u8 = 100;
const HORSE_FLAGS: usize = 16;
const HORSE_SADDLED: i32 = 4;

pub fn wrap_degrees(angle: f32) -> f32 {
    let a = angle % 360.0;
    if a >= 180.0 {
        a - 360.0
    } else if a < -180.0 {
        a + 360.0
    } else {
        a
    }
}

pub fn lerp_angle(from: f32, to: f32, t: f32) -> f32 {
    from + wrap_degrees(to - from) * t
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub position: Vec3,
    /// `position` in f64: subtract the render origin from this, not from
    /// `position`, for anything drawn (f32 has 1/16 block steps at 900,000).
    pub exact: DVec3,
    pub body_yaw: f32,
    pub head_yaw: f32,
    pub pitch: f32,
    pub limb_swing: f32,
    pub limb_amount: f32,
    pub age: f32,
    pub swing: f32,
    pub hurt: bool,
    pub death: f32,
    /// Ticks that a dragon has been dying for.
    pub dying: f32,
    pub swell: f32,
    pub flap: f32,
    pub shake: f32,
    pub graze: f32,
    pub slam: f32,
    pub hop: f32,
    pub rose: f32,
    pub beg: f32,
    pub hit: f32,
    /// Whole ticks left on the fuse of a lit minecart with TNT.
    pub cart_fuse: Option<f32>,
    pub cape: CapeShape,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Motion {
    pub creature: Creature,
    kind: EntityKind,
    spawn: u32,
    seen_head: u8,
    /// How the head was when the mob last looked elsewhere, and for how long.
    looked: f32,
    look_ticks: u32,
    in_water: bool,
    /// Where the body of a living vehicle points, before and now.
    mount: Option<[f32; 2]>,
    /// How far a rearing horse moved its rider.
    leaned: [f64; 3],
    pos: [f64; 3],
    prev_pos: [f64; 3],
    yaw: f32,
    prev_yaw: f32,
    pitch: f32,
    prev_pitch: f32,
    /// That of the last tick, also when a rider steered.
    last_pitch: f32,
    head_yaw: f32,
    prev_head_yaw: f32,
    body_yaw: f32,
    prev_body_yaw: f32,
    limb_swing: f32,
    limb_amount: f32,
    prev_limb_amount: f32,
    swinging: bool,
    swing_ticks: i32,
    swing: f32,
    prev_swing: f32,
    hurt_time: i32,
    dying: bool,
    death_time: i32,
    dead: bool,
    fuse: i32,
    prev_fuse: i32,
    wing_spread: f32,
    prev_wing_spread: f32,
    wing_phase: f32,
    shake_time: i32,
    graze_time: i32,
    cart_fuse: i32,
    slam_time: i32,
    hop_time: i32,
    rose_time: i32,
    beg: f32,
    prev_beg: f32,
    hit_time: i32,
    seen_hit: i32,
    age: u32,
    cloth: CapeCloth,
}

/// Only players and monsters swing their arms.
fn has_arms(kind: EntityKind) -> bool {
    match kind {
        EntityKind::Player { .. } => true,
        EntityKind::Mob { kind } => {
            matches!(kind, 50..=54 | 57..=61 | 64 | 66..=68)
        }
        _ => false,
    }
}

fn clamped_turn(from: f32, to: f32, most: f32) -> f32 {
    from - wrap_degrees(from - to).clamp(-most, most)
}

/// A mob or player without health dies on the client even when no death event was seen, for
/// example when it was already dead as it came into view. The dragon has its own, longer death.
fn out_of_health(entity: &Entity) -> bool {
    match entity.kind {
        EntityKind::Mob { kind } if kind == DRAGON => false,
        EntityKind::Mob { .. } | EntityKind::Player { .. } => entity.health() <= 0.0,
        _ => false,
    }
}

impl Motion {
    pub fn new(entity: &Entity) -> Self {
        let Smoothed {
            pos, yaw, pitch, ..
        } = entity.smooth;
        let head_yaw = entity.head_yaw_degrees();
        let body_yaw = if matches!(entity.kind, EntityKind::Mob { .. }) {
            head_yaw
        } else {
            yaw
        };
        Self {
            kind: entity.kind,
            spawn: entity.spawn,
            seen_head: entity.head_looks,
            looked: 0.0,
            look_ticks: 0,
            in_water: false,
            mount: None,
            leaned: [0.0; 3],
            pos,
            prev_pos: pos,
            yaw,
            prev_yaw: yaw,
            pitch,
            prev_pitch: pitch,
            last_pitch: pitch,
            head_yaw,
            prev_head_yaw: head_yaw,
            body_yaw,
            prev_body_yaw: body_yaw,
            limb_swing: 0.0,
            limb_amount: 0.0,
            prev_limb_amount: 0.0,
            swinging: false,
            swing_ticks: 0,
            swing: 0.0,
            prev_swing: 0.0,
            hurt_time: 0,
            dying: false,
            death_time: 0,
            dead: false,
            fuse: 0,
            prev_fuse: 0,
            creature: Creature::default(),
            wing_spread: 0.0,
            prev_wing_spread: 0.0,
            wing_phase: 0.0,
            shake_time: 0,
            graze_time: 0,
            cart_fuse: 0,
            slam_time: 0,
            hop_time: 0,
            rose_time: 0,
            beg: 0.0,
            prev_beg: 0.0,
            hit_time: 0,
            seen_hit: 0,
            age: 0,
            cloth: CapeCloth::new(pos, yaw),
        }
    }

    pub fn event(&mut self, event: EntityEvent) {
        match event {
            EntityEvent::Swing => {
                if !self.swinging || self.swing_ticks >= SWING_TICKS / 2 || self.swing_ticks < 0 {
                    self.swing_ticks = -1;
                    self.swinging = true;
                }
            }
            EntityEvent::Hurt => {
                self.hurt_time = HURT_TICKS;
                self.limb_amount = HURT_LIMB_AMOUNT;
            }
            EntityEvent::Death => self.dying = true,
            EntityEvent::Shake => self.shake_time = SHAKE_TICKS,
            EntityEvent::Stroke => self.creature.squid.stroke(),
            EntityEvent::Hop => self.hop_time = mako_render::mob_model::HOP_TICKS,
            EntityEvent::Rose => self.rose_time = mako_render::mob_model::ROSE_TICKS,
            EntityEvent::Slam => self.slam_time = mako_render::mob_model::SLAM_TICKS,
            // The same status lights the fuse of a minecart with TNT.
            EntityEvent::Graze => {
                self.graze_time = mako_render::mob_model::GRAZE_TICKS;
                self.cart_fuse = crate::tnt_timer::FUSE_TICKS;
            }
        }
    }

    pub fn tick(&mut self, entity: &Entity) {
        self.dying |= out_of_health(entity);
        if self.dying {
            self.death_time += 1;
        }
        let dying_dragon = self.dying_dragon();
        self.last_pitch = self.pitch;
        if entity.head_looks != self.seen_head {
            self.seen_head = entity.head_looks;
            self.head_yaw = entity.head_yaw_degrees();
        }
        self.prev_yaw = self.yaw;
        self.prev_pitch = self.pitch;
        self.prev_head_yaw = self.head_yaw;
        self.prev_body_yaw = self.body_yaw;
        self.prev_swing = self.swing;

        let smooth = &entity.smooth;
        if dying_dragon {
            self.prev_pos = self.pos;
            self.pos[1] += DRAGON_RISE;
        } else {
            let (before, [yaw, pitch]) = smooth.before;
            self.prev_pos = std::array::from_fn(|i| before[i] + self.leaned[i]);
            self.prev_yaw = wrap_degrees(yaw);
            self.prev_pitch = pitch;
            self.leaned = [0.0; 3];
            self.pos = smooth.pos;
            self.yaw = wrap_degrees(smooth.yaw);
            self.pitch = smooth.pitch;
        }
        let squid = matches!(entity.kind, EntityKind::Mob { kind: SQUID });
        if squid && self.in_water {
            let [x, _, z] = smooth.motion;
            let ahead = -x.atan2(z).to_degrees() as f32;
            self.body_yaw += (ahead - self.body_yaw) * 0.1;
            self.yaw = self.body_yaw;
        }

        if !has_arms(entity.kind) {
            self.swinging = false;
        }
        if self.swinging {
            self.swing_ticks += 1;
            if self.swing_ticks >= SWING_TICKS {
                self.swing_ticks = 0;
                self.swinging = false;
            }
        } else {
            self.swing_ticks = 0;
        }
        self.swing = self.swing_ticks as f32 / SWING_TICKS as f32;

        let dx = smooth.walked[0] - smooth.before.0[0];
        let dz = smooth.walked[2] - smooth.before.0[2];
        let moved_sq = dx * dx + dz * dz;
        match entity.kind {
            EntityKind::Mob { .. } => self.turn_mob(moved_sq),
            EntityKind::Object { .. } => {
                self.prev_body_yaw = self.prev_yaw;
                self.body_yaw = self.yaw;
            }
            _ => {
                let mut facing = self.body_yaw;
                if moved_sq > MOVING_SQ {
                    facing = (dz.atan2(dx).to_degrees() - 90.0) as f32;
                }
                if self.swing > 0.0 {
                    facing = self.yaw;
                }
                self.turn_body(facing);
            }
        }

        if !squid {
            self.prev_limb_amount = self.limb_amount;
            let speed = ((moved_sq.sqrt() * 4.0) as f32).min(1.0);
            self.limb_amount += (speed - self.limb_amount) * 0.4;
            self.limb_swing += self.limb_amount;
        }

        if matches!(entity.kind, EntityKind::Player { .. }) {
            self.cloth
                .tick(self.pos, self.body_yaw, entity.is_sneaking());
        }

        if self.hurt_time > 0 {
            self.hurt_time -= 1;
        }
        if self.death_time > 0 {
            let last = if dying_dragon {
                DRAGON_DEATH_TICKS
            } else {
                DEATH_TICKS
            };
            self.death_time = self.death_time.min(last);
            self.dead = self.death_time >= last;
        }
        if self.shake_time > 0 {
            self.shake_time -= 1;
            self.creature.wet &= self.shake_time > 0;
        }
        self.cart_fuse = (self.cart_fuse - 1).max(0);
        if self.graze_time > 0 {
            self.graze_time -= 1;
        }
        if self.slam_time > 0 {
            self.slam_time -= 1;
        }
        if self.hop_time > 0 {
            self.hop_time -= 1;
        }
        if self.rose_time > 0 {
            self.rose_time -= 1;
        }
        self.prev_beg = self.beg;
        let begging = matches!(entity.kind, EntityKind::Mob { kind: WOLF })
            && entity.meta_int(WOLF_BEGGING_INDEX) != 0;
        let target = if begging { 1.0 } else { 0.0 };
        self.beg += (target - self.beg) * BEG_EASE;
        if matches!(entity.kind, EntityKind::Object { kind: 1 | 10, .. }) {
            let hit = entity.meta_int(META_HIT_TIME);
            if hit != self.seen_hit {
                self.seen_hit = hit;
                if hit > 0 {
                    self.hit_time = HIT_TICKS;
                }
            }
        }
        if self.hit_time > 0 {
            self.hit_time -= 1;
        }
        self.prev_fuse = self.fuse;
        if matches!(entity.kind, EntityKind::Mob { kind: CREEPER })
            && entity.meta_int(CREEPER_FUSE_INDEX) > 0
        {
            self.fuse = (self.fuse + 1).min(FUSE_TICKS);
        } else {
            self.fuse = (self.fuse - 1).max(0);
        }
        self.prev_wing_spread = self.wing_spread;
        if matches!(entity.kind, EntityKind::Mob { kind: CHICKEN }) {
            if entity.on_ground {
                self.wing_spread = (self.wing_spread - WING_STEP).max(0.0);
            } else {
                self.wing_spread = (self.wing_spread + WING_STEP).min(1.0);
                self.wing_phase = (self.wing_phase + WING_PHASE_STEP) % std::f32::consts::TAU;
            }
        }
        self.age = self.age.wrapping_add(1);
    }

    pub fn is_living(&self) -> bool {
        matches!(
            self.kind,
            EntityKind::Mob { .. }
                | EntityKind::Player { .. }
                | EntityKind::Object {
                    kind: OBJECT_ARMOR_STAND,
                    ..
                }
        )
    }

    /// The entity as it gives off particles.
    pub fn body(&self, entity: &Entity, (width, height): (f32, f32)) -> Body {
        Body {
            pos: self.pos,
            motion: entity.smooth.motion,
            width,
            height,
            yaw: self.yaw,
            pitch: self.pitch,
            body_yaw: self.body_yaw,
        }
    }

    /// Whether the TNT in a minecart is lit.
    pub fn burns_down(&self) -> bool {
        self.cart_fuse > 0
    }

    pub fn in_water(&self) -> bool {
        self.in_water
    }

    /// For how many ticks it has been dying.
    pub fn dying_for(&self) -> i32 {
        self.death_time
    }

    /// How far a wolf is with shaking itself dry, from 0 to 2.
    pub fn shaking_for(&self) -> Option<f32> {
        (self.shake_time > 0 && !self.in_water)
            .then(|| (SHAKE_TICKS - self.shake_time) as f32 * 0.05)
    }

    fn dying_dragon(&self) -> bool {
        self.death_time > 0 && matches!(self.kind, EntityKind::Mob { kind: DRAGON })
    }

    fn tick_creature(&mut self, entity: &Entity, entities: &Entities, around: Surroundings) {
        if self.dying_dragon() {
            return;
        }
        let stance = Stance {
            pos: self.pos,
            moved: std::array::from_fn(|i| self.pos[i] - self.prev_pos[i]),
            yaw: self.yaw,
            body_yaw: self.body_yaw,
            age: self.age,
            around,
        };
        self.in_water = around.in_water;
        self.creature.tick(entity, entities, &stance);
    }

    fn turn_mob(&mut self, moved_sq: f64) {
        if moved_sq > MOB_MOVING_SQ {
            self.body_yaw = self.yaw;
            self.head_yaw = clamped_turn(self.body_yaw, self.head_yaw, BODY_LIMIT);
            self.looked = self.head_yaw;
            self.look_ticks = 0;
            return;
        }
        let mut most = BODY_LIMIT;
        if (self.head_yaw - self.looked).abs() > LOOK_AROUND {
            self.look_ticks = 0;
            self.looked = self.head_yaw;
        } else {
            self.look_ticks += 1;
            let late = (self.look_ticks as f32 - LOOK_TICKS).max(0.0);
            most *= (1.0 - late / LOOK_TICKS).max(0.0);
        }
        self.body_yaw = clamped_turn(self.head_yaw, self.body_yaw, most);
    }

    /// Yaw and pitch of who holds a leash, which the client blends at half the speed.
    pub fn holding(&self, t: f32) -> [f32; 2] {
        self.turned(t * 0.5)
    }

    /// Yaw and pitch of the entity itself.
    pub fn turned(&self, t: f32) -> [f32; 2] {
        [
            lerp_angle(self.prev_yaw, self.yaw, t),
            self.prev_pitch + (self.pitch - self.prev_pitch) * t,
        ]
    }

    /// Turns the head to an angle finer than packets have.
    pub fn look(&mut self, head_yaw: f32) {
        self.head_yaw = head_yaw;
    }

    /// Turns to where a rider steers.
    fn steer(&mut self, [yaw, pitch]: [f32; 2]) {
        self.yaw = wrap_degrees(yaw);
        self.prev_yaw = self.yaw;
        self.prev_pitch = self.last_pitch;
        self.pitch = pitch * 0.5;
        self.head_yaw = self.yaw;
        self.body_yaw = self.yaw;
    }

    /// Follows the living `vehicle` under it.
    pub fn sit(&mut self, vehicle: &Motion) {
        self.mount = Some([vehicle.prev_body_yaw, vehicle.body_yaw]);
        let rear = f64::from(vehicle.creature.rearing_before());
        let (sin, cos) = f64::from(vehicle.body_yaw).to_radians().sin_cos();
        self.leaned = [sin * 0.7 * rear, 0.15 * rear, -cos * 0.7 * rear];
        if matches!(vehicle.kind, EntityKind::Mob { kind: CHICKEN }) {
            // It is seated by the yaw of the chicken, see `seats.rs`.
            let (from_sin, from_cos) = f64::from(vehicle.yaw).to_radians().sin_cos();
            self.leaned = [(sin - from_sin) * 0.1, 0.0, (from_cos - cos) * 0.1];
        }
        for (pos, leaned) in self.pos.iter_mut().zip(self.leaned) {
            *pos += leaned;
        }
    }

    fn turn_body(&mut self, facing: f32) {
        self.body_yaw += wrap_degrees(facing - self.body_yaw) * BODY_TURN;
        let offset = wrap_degrees(self.yaw - self.body_yaw).clamp(-BODY_LIMIT, BODY_LIMIT);
        self.body_yaw = self.yaw - offset;
        if offset.abs() > 50.0 {
            self.body_yaw += offset * BODY_CATCH_UP;
        }
    }

    pub fn sample(&self, t: f32) -> Sample {
        let lerp = |a: f64, b: f64| a + (b - a) * f64::from(t);
        let head_yaw = lerp_angle(self.prev_head_yaw, self.head_yaw, t);
        let body_yaw = match self.mount {
            Some([before, now]) => {
                let turn = wrap_degrees(head_yaw - lerp_angle(before, now, t));
                let turn = turn.clamp(-RIDER_LIMIT, RIDER_LIMIT);
                let more = if turn.abs() > 50.0 { turn * 0.2 } else { 0.0 };
                head_yaw - turn + more
            }
            None => lerp_angle(self.prev_body_yaw, self.body_yaw, t),
        };
        let mut swing_delta = self.swing - self.prev_swing;
        if swing_delta < 0.0 {
            swing_delta += 1.0;
        }
        let limb_amount =
            (self.prev_limb_amount + (self.limb_amount - self.prev_limb_amount) * t).min(1.0);
        let exact = DVec3::new(
            lerp(self.prev_pos[0], self.pos[0]),
            lerp(self.prev_pos[1], self.pos[1]),
            lerp(self.prev_pos[2], self.pos[2]),
        );
        Sample {
            position: exact.as_vec3(),
            exact,
            body_yaw,
            head_yaw: wrap_degrees(head_yaw - body_yaw),
            pitch: self.prev_pitch + (self.pitch - self.prev_pitch) * t,
            limb_swing: self.limb_swing - self.limb_amount * (1.0 - t),
            limb_amount,
            age: self.age as f32 + t,
            swing: self.prev_swing + swing_delta * t,
            hurt: self.hurt_time > 0 || self.death_time > 0 && !self.dying_dragon(),
            dying: if self.dying_dragon() {
                self.death_time as f32 - 1.0 + t
            } else {
                0.0
            },
            death: if self.death_time > 0 && !self.dying_dragon() {
                ((self.death_time as f32 + t - 1.0) / DEATH_TICKS as f32).clamp(0.0, 1.0)
            } else {
                0.0
            },
            shake: if self.shake_time > 0 {
                1.0 - (self.shake_time as f32 - t) / SHAKE_TICKS as f32
            } else {
                0.0
            },
            graze: (self.graze_time as f32 - t).max(0.0),
            slam: (self.slam_time as f32 - t).max(0.0),
            hop: (self.hop_time as f32 - t).max(0.0),
            rose: (self.rose_time as f32 - t).max(0.0),
            beg: self.prev_beg + (self.beg - self.prev_beg) * t,
            hit: (self.hit_time as f32 - t).max(0.0),
            cart_fuse: (self.cart_fuse > 0).then_some(self.cart_fuse as f32),
            swell: (self.prev_fuse as f32 + (self.fuse - self.prev_fuse) as f32 * t) / FUSE_SCALE,
            flap: wing_angle(
                self.wing_phase,
                self.prev_wing_spread + (self.wing_spread - self.prev_wing_spread) * t,
            ),
            cape: self.cloth.sample(t, self.age as f32 + t),
        }
    }
}

#[derive(Debug, Default)]
pub struct Animator {
    accumulator: f64,
    motions: HashMap<i32, Motion>,
    dead: Vec<i32>,
    /// Scratch: riders and their vehicles.
    riders: Vec<(i32, i32)>,
    /// Scratch: horses and where their riders look.
    steered: Vec<(i32, [f32; 2])>,
}

fn is_saddled(id: i32, entities: &Entities) -> bool {
    entities.get(id).is_some_and(|horse| {
        matches!(horse.kind, EntityKind::Mob { kind: HORSE })
            && horse.meta_int(HORSE_FLAGS) & HORSE_SADDLED != 0
    })
}

/// The rider that a saddled horse obeys.
fn steering_rider(id: i32, entities: &Entities) -> Option<i32> {
    if !is_saddled(id, entities) {
        return None;
    }
    let (rider, entity) = entities.rider_of(id)?;
    matches!(
        entity.kind,
        EntityKind::Player { .. } | EntityKind::Mob { .. }
    )
    .then_some(rider)
}

fn animated(entity: &Entity) -> bool {
    let _ = entity;
    true
}

impl Animator {
    pub fn clear(&mut self) {
        self.motions.clear();
        self.accumulator = 0.0;
    }

    pub fn track(&mut self, entities: &Entities) {
        self.motions
            .retain(|id, _| entities.get(*id).is_some_and(animated));
        for (id, entity) in entities.iter() {
            if animated(entity) {
                let motion = self
                    .motions
                    .entry(*id)
                    .or_insert_with(|| Motion::new(entity));
                // A new spawn under the same id (respawn, or Destroy and Spawn
                // in one batch) starts over: otherwise a death animation left
                // from before would end and remove the respawned entity.
                if motion.kind != entity.kind || motion.spawn != entity.spawn {
                    *motion = Motion::new(entity);
                }
            }
        }
    }

    pub fn event(&mut self, id: i32, event: EntityEvent) {
        if let Some(motion) = self.motions.get_mut(&id) {
            motion.event(event);
        }
    }

    /// Runs on its own clock, for when no player moves in the world.
    pub fn advance(
        &mut self,
        dt: f32,
        entities: &mut Entities,
        around: impl Fn(u8, [f64; 3]) -> Surroundings,
    ) {
        self.accumulator += f64::from(dt.max(0.0));
        let mut ticks = 0;
        while self.accumulator >= TICK_SECONDS {
            self.accumulator -= TICK_SECONDS;
            ticks += 1;
            if ticks > MAX_CATCH_UP_TICKS {
                self.accumulator = 0.0;
                break;
            }
            entities.tick_smoothing();
            self.tick(entities, None, &around);
        }
    }

    /// Shows the share `alpha` of the tick that somebody else counts.
    pub fn follow(&mut self, alpha: f64) {
        self.accumulator = alpha * TICK_SECONDS;
    }

    /// One tick after that of the entities. `steering` is the vehicle of the player with their
    /// yaw and pitch, `around` looks up the world by mob and place.
    pub fn tick(
        &mut self,
        entities: &Entities,
        steering: Option<(i32, [f32; 2])>,
        around: impl Fn(u8, [f64; 3]) -> Surroundings,
    ) {
        self.riders.clear();
        self.steered.clear();
        // Horses look where their riders did before this tick.
        for id in self.motions.keys() {
            let rider = steering_rider(*id, entities).and_then(|rider| self.motions.get(&rider));
            if let Some(rider) = rider {
                self.steered.push((*id, [rider.yaw, rider.pitch]));
            }
        }
        self.steered
            .extend(steering.filter(|(id, _)| is_saddled(*id, entities)));
        for (id, motion) in &mut self.motions {
            let Some(entity) = entities.get(*id) else {
                continue;
            };
            let was_dead = motion.dead;
            let near = match entity.kind {
                EntityKind::Mob { kind } if feels_surroundings(kind) => around(kind, motion.pos),
                _ => Surroundings::default(),
            };
            motion.tick_creature(entity, entities, near);
            motion.tick(entity);
            motion.mount = None;
            if let Some(vehicle) = entity.vehicle.filter(|vehicle| vehicle != id) {
                self.riders.push((*id, vehicle));
            }
            if motion.dead && !was_dead {
                self.dead.push(*id);
            }
        }
        for (horse, look) in &self.steered {
            if let Some(motion) = self.motions.get_mut(horse) {
                motion.steer(*look);
            }
        }
        for (rider, vehicle) in &self.riders {
            if let [Some(rider), Some(vehicle)] = self.motions.get_disjoint_mut([rider, vehicle])
                && vehicle.is_living()
            {
                rider.sit(vehicle);
            }
        }
    }

    pub fn take_dead(&mut self) -> Vec<i32> {
        std::mem::take(&mut self.dead)
    }

    pub fn partial(&self) -> f32 {
        (self.accumulator / TICK_SECONDS).clamp(0.0, 1.0) as f32
    }

    pub fn get_mut(&mut self, id: i32) -> Option<&mut Motion> {
        self.motions.get_mut(&id)
    }

    pub fn get(&self, id: i32) -> Option<&Motion> {
        self.motions.get(&id)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.motions.len()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn chicken_wings_spread_by_three_tenths_a_tick_and_flap_with_the_phase() {
        assert_eq!(super::wing_angle(0.0, 1.0), 1.0);
        assert!((super::wing_angle(std::f32::consts::FRAC_PI_2, 1.0) - 2.0).abs() < 1e-6);
        assert_eq!(super::wing_angle(1.0, 0.0), 0.0);
    }

    use super::*;
    use mako_world::FixedPos;

    fn dry(_: u8, _: [f64; 3]) -> Surroundings {
        Surroundings::default()
    }

    /// One tick of the only entity.
    fn step(entities: &mut Entities, motion: &mut Motion) {
        entities.tick_smoothing();
        motion.tick(entities.get(1).unwrap());
    }

    fn world_of(entity: Entity) -> (Entities, Motion) {
        let mut entities = Entities::default();
        entities.spawn(1, entity);
        let motion = Motion::new(entities.get(1).unwrap());
        (entities, motion)
    }

    fn player_at(x: i32, y: i32, z: i32, yaw: i8) -> Entity {
        Entity::new(EntityKind::Player { uuid: 1 }, FixedPos { x, y, z }, yaw, 0)
    }

    #[test]
    fn wraps_like_java() {
        assert_eq!(wrap_degrees(190.0), -170.0);
        assert_eq!(wrap_degrees(-190.0), 170.0);
        assert_eq!(wrap_degrees(180.0), -180.0);
        assert_eq!(wrap_degrees(-180.0), -180.0);
        assert_eq!(wrap_degrees(725.0), 5.0);
        assert_eq!(lerp_angle(170.0, -170.0, 0.5), 180.0);
    }

    #[test]
    fn moves_to_a_new_position_in_three_ticks() {
        let (mut entities, mut motion) = world_of(player_at(0, 0, 0, 0));
        entities.move_relative(1, [96, 0, 0], true);
        let mut xs = Vec::new();
        for _ in 0..4 {
            step(&mut entities, &mut motion);
            xs.push(motion.pos[0]);
        }
        assert_eq!(xs, vec![1.0, 2.0, 3.0, 3.0]);
        assert_eq!(motion.sample(0.5).position.x, 3.0);
        entities.move_relative(1, [-96, 0, 0], true);
        step(&mut entities, &mut motion);
        assert_eq!(motion.sample(0.5).position.x, 2.5);
    }

    #[test]
    fn walking_builds_up_limb_swing_and_turns_the_body() {
        let (mut entities, mut motion) = world_of(player_at(0, 0, 0, 0));
        for _ in 0..20 {
            entities.move_relative(1, [-7, 0, 0], true);
            step(&mut entities, &mut motion);
        }
        let s = motion.sample(1.0);
        assert!(s.limb_amount > 0.8, "{s:?}");
        assert!(s.limb_swing > 10.0);
        assert!(s.body_yaw > 40.0 && s.body_yaw <= 75.0, "{s:?}");
        assert!(s.head_yaw < -40.0, "{s:?}");
        for _ in 0..40 {
            step(&mut entities, &mut motion);
        }
        let s = motion.sample(1.0);
        assert!(s.limb_amount < 0.01);
    }

    #[test]
    fn body_stays_within_seventy_five_degrees_of_the_look_direction() {
        let (mut entities, mut motion) = world_of(player_at(0, 0, 0, 0));
        entities.look(1, 64, 0, true);
        for _ in 0..30 {
            step(&mut entities, &mut motion);
            assert!(wrap_degrees(motion.yaw - motion.body_yaw).abs() <= BODY_LIMIT + 1e-3);
        }
        assert!((motion.yaw - 90.0).abs() < 1e-4);
    }

    #[test]
    fn swing_runs_six_ticks_and_restarts_after_half() {
        let entity = player_at(0, 0, 0, 0);
        let mut motion = Motion::new(&entity);
        motion.event(EntityEvent::Swing);
        let mut progress = Vec::new();
        for _ in 0..7 {
            motion.tick(&entity);
            progress.push(motion.swing);
        }
        let sixth = 1.0 / 6.0;
        assert_eq!(progress[0], 0.0);
        assert!((progress[1] - sixth).abs() < 1e-6);
        assert!((progress[4] - 4.0 * sixth).abs() < 1e-6);
        assert!((progress[5] - 5.0 * sixth).abs() < 1e-6);
        assert_eq!(progress[6], 0.0);
        assert!(!motion.swinging);
        motion.event(EntityEvent::Swing);
        motion.tick(&entity);
        motion.tick(&entity);
        motion.event(EntityEvent::Swing);
        assert_eq!(motion.swing_ticks, 1);
        motion.tick(&entity);
        motion.tick(&entity);
        motion.tick(&entity);
        motion.event(EntityEvent::Swing);
        assert_eq!(motion.swing_ticks, -1);
    }

    #[test]
    fn death_runs_twenty_ticks_and_tints_red() {
        let entity = player_at(0, 0, 0, 0);
        let mut motion = Motion::new(&entity);
        assert_eq!(motion.sample(0.0).death, 0.0);
        motion.event(EntityEvent::Death);
        for _ in 0..30 {
            motion.tick(&entity);
        }
        let s = motion.sample(1.0);
        assert_eq!(s.death, 1.0);
        assert!(s.hurt);
    }

    #[test]
    fn a_respawn_under_the_same_id_ends_the_old_death() {
        let mut entities = Entities::default();
        entities.spawn(5, player_at(0, 0, 0, 0));
        let mut animator = Animator::default();
        animator.track(&entities);
        animator.event(5, EntityEvent::Death);
        animator.advance(TICK_SECONDS as f32 * 10.0, &mut entities, dry);
        entities.remove(5);
        entities.spawn(5, player_at(0, 0, 0, 0));
        animator.track(&entities);
        for _ in 0..3 {
            animator.advance(TICK_SECONDS as f32 * 10.0, &mut entities, dry);
        }
        assert!(animator.take_dead().is_empty());
        assert_eq!(animator.get(5).unwrap().sample(0.0).death, 0.0);
    }

    #[test]
    fn a_mob_that_is_already_dead_disappears() {
        const SHEEP: u8 = 91;
        const HEALTH: u8 = 6;
        let at = FixedPos { x: 0, y: 0, z: 0 };
        let mob = |kind| Entity::new(EntityKind::Mob { kind }, at, 0, 0);
        let mut entities = Entities::default();
        for (id, kind) in [(5, SHEEP), (6, SHEEP), (7, DRAGON)] {
            entities.spawn(id, mob(kind));
        }
        entities.apply_meta(6, HEALTH, mako_world::MetaValue::Float(0.0));
        entities.apply_meta(7, HEALTH, mako_world::MetaValue::Float(0.0));
        let mut animator = Animator::default();
        animator.track(&entities);
        for _ in 0..4 {
            animator.advance(TICK_SECONDS as f32 * 10.0, &mut entities, dry);
        }
        assert_eq!(animator.take_dead(), vec![6]);
    }

    #[test]
    fn a_finished_death_is_reported_once() {
        let mut entities = Entities::default();
        entities.spawn(5, player_at(0, 0, 0, 0));
        let mut animator = Animator::default();
        animator.track(&entities);
        animator.event(5, EntityEvent::Death);
        animator.advance(TICK_SECONDS as f32 * 10.0, &mut entities, dry);
        assert!(animator.take_dead().is_empty());
        animator.advance(TICK_SECONDS as f32 * 10.0, &mut entities, dry);
        animator.advance(TICK_SECONDS as f32 * 5.0, &mut entities, dry);
        assert_eq!(animator.take_dead(), vec![5]);
        assert!(animator.take_dead().is_empty());
    }

    #[test]
    fn shake_runs_forty_ticks_and_hits_wobble_for_ten() {
        let mut entity = player_at(0, 0, 0, 0);
        let mut motion = Motion::new(&entity);
        assert_eq!(motion.sample(0.0).shake, 0.0);
        motion.event(EntityEvent::Shake);
        motion.tick(&entity);
        assert!(motion.sample(0.0).shake > 0.0);
        for _ in 0..40 {
            motion.tick(&entity);
        }
        assert_eq!(motion.sample(0.0).shake, 0.0);
        entity.kind = EntityKind::Object { kind: 1, data: 0 };
        entity.meta[17] = 10;
        motion.tick(&entity);
        let first = motion.sample(0.0).hit;
        assert!(first > 8.0, "{first}");
        for _ in 0..12 {
            motion.tick(&entity);
        }
        assert_eq!(motion.sample(0.0).hit, 0.0);
    }

    #[test]
    fn a_hit_makes_the_limbs_swing_wide_and_settle() {
        let entity = player_at(0, 0, 0, 0);
        let mut motion = Motion::new(&entity);
        motion.event(EntityEvent::Hurt);
        motion.tick(&entity);
        assert_eq!(motion.sample(0.0).limb_amount, 1.0);
        for _ in 0..8 {
            motion.tick(&entity);
        }
        assert!(motion.sample(1.0).limb_amount < 0.1);
    }

    #[test]
    fn hurt_lasts_ten_ticks() {
        let entity = player_at(0, 0, 0, 0);
        let mut motion = Motion::new(&entity);
        motion.event(EntityEvent::Hurt);
        for _ in 0..9 {
            motion.tick(&entity);
            assert!(motion.sample(0.0).hurt);
        }
        motion.tick(&entity);
        assert!(!motion.sample(0.0).hurt);
    }

    #[test]
    fn animator_tracks_players_and_ticks_at_twenty_hertz() {
        let mut entities = Entities::default();
        entities.spawn(1, player_at(0, 64 * 32, 0, 0));
        entities.spawn(
            2,
            Entity::new(
                EntityKind::Mob { kind: 54 },
                FixedPos { x: 0, y: 0, z: 0 },
                0,
                0,
            ),
        );
        let mut animator = Animator::default();
        animator.track(&entities);
        assert_eq!(animator.len(), 2);
        animator.event(1, EntityEvent::Hurt);
        animator.event(9, EntityEvent::Hurt);
        animator.advance(0.125, &mut entities, dry);
        assert!((animator.partial() - 0.5).abs() < 1e-4);
        assert_eq!(animator.get(1).unwrap().age, 2);
        animator.advance(100.0, &mut entities, dry);
        assert_eq!(animator.get(1).unwrap().age, 2 + MAX_CATCH_UP_TICKS);
        entities.remove(1);
        animator.track(&entities);
        assert_eq!(animator.len(), 1);
        animator.clear();
        assert_eq!(animator.partial(), 0.0);
    }
}
