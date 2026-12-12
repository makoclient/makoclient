use std::collections::HashMap;

use glam::{DVec3, Vec3};
use mako_world::{Entities, Entity, EntityKind, FixedPos};

use crate::net::EntityEvent;
use crate::sim::TICK_SECONDS;

const LERP_STEPS: u32 = 3;
const SWING_TICKS: i32 = 6;
const HURT_TICKS: i32 = 10;
const DEATH_TICKS: i32 = 20;
const SHAKE_TICKS: i32 = 40;
const HIT_TICKS: i32 = 10;
const META_HIT_TIME: usize = 17;
const FUSE_TICKS: i32 = 30;
const FUSE_SCALE: f32 = 28.0;
const CREEPER: u8 = 50;
const HORSE: u8 = 100;
const HORSE_FLAGS_INDEX: usize = 16;
const HORSE_REARING: i32 = 64;
const CREEPER_FUSE_INDEX: usize = 16;
const MAX_CATCH_UP_TICKS: u32 = 10;
const BODY_TURN: f32 = 0.3;
const BODY_LIMIT: f32 = 75.0;
const BODY_CATCH_UP: f32 = 0.2;
const MOVING_SQ: f64 = 0.0025;
const CHASE_SNAP: f64 = 10.0;
const CHASE_FOLLOW: f64 = 0.25;
const BOB_LIMIT: f64 = 0.1;
const BOB_FOLLOW: f32 = 0.4;
const WALK_SCALE: f64 = 0.6;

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

fn lerp_angle(from: f32, to: f32, t: f32) -> f32 {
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
    pub swell: f32,
    pub rear: f32,
    pub shake: f32,
    pub hit: f32,
    pub chase: [f64; 3],
    pub walked: f32,
    pub bob: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    kind: EntityKind,
    seen: (FixedPos, i8, i8),
    target: [f64; 3],
    target_yaw: f32,
    target_pitch: f32,
    steps: u32,
    pos: [f64; 3],
    prev_pos: [f64; 3],
    yaw: f32,
    pitch: f32,
    prev_pitch: f32,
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
    death_time: i32,
    dead: bool,
    fuse: i32,
    prev_fuse: i32,
    rear: f32,
    prev_rear: f32,
    shake_time: i32,
    hit_time: i32,
    seen_hit: i32,
    age: u32,
    local: bool,
    chase: [f64; 3],
    prev_chase: [f64; 3],
    walked: f32,
    prev_walked: f32,
    bob: f32,
    prev_bob: f32,
}

fn blocks(pos: FixedPos) -> [f64; 3] {
    let (x, y, z) = pos.to_blocks();
    [x, y, z]
}

impl Motion {
    pub fn new(entity: &Entity) -> Self {
        let pos = blocks(entity.pos);
        let yaw = entity.yaw_degrees();
        let pitch = entity.pitch_degrees();
        let head_yaw = entity.head_yaw_degrees();
        Self {
            kind: entity.kind,
            seen: (entity.pos, entity.yaw, entity.pitch),
            target: pos,
            target_yaw: yaw,
            target_pitch: pitch,
            steps: 0,
            pos,
            prev_pos: pos,
            yaw,
            pitch,
            prev_pitch: pitch,
            head_yaw,
            prev_head_yaw: head_yaw,
            body_yaw: yaw,
            prev_body_yaw: yaw,
            limb_swing: 0.0,
            limb_amount: 0.0,
            prev_limb_amount: 0.0,
            swinging: false,
            swing_ticks: 0,
            swing: 0.0,
            prev_swing: 0.0,
            hurt_time: 0,
            death_time: 0,
            dead: false,
            fuse: 0,
            prev_fuse: 0,
            rear: 0.0,
            prev_rear: 0.0,
            shake_time: 0,
            hit_time: 0,
            seen_hit: 0,
            age: 0,
            local: false,
            chase: pos,
            prev_chase: pos,
            walked: 0.0,
            prev_walked: 0.0,
            bob: 0.0,
            prev_bob: 0.0,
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
            EntityEvent::Hurt => self.hurt_time = HURT_TICKS,
            EntityEvent::Death => self.death_time = self.death_time.max(1),
            EntityEvent::Shake => self.shake_time = SHAKE_TICKS,
        }
    }

    pub fn tick(&mut self, entity: &Entity) {
        let seen = (entity.pos, entity.yaw, entity.pitch);
        if seen != self.seen {
            self.seen = seen;
            self.target = blocks(entity.pos);
            self.target_yaw = entity.yaw_degrees();
            self.target_pitch = entity.pitch_degrees();
            self.steps = LERP_STEPS;
        }

        self.prev_pos = self.pos;
        self.prev_pitch = self.pitch;
        self.prev_head_yaw = self.head_yaw;
        self.prev_body_yaw = self.body_yaw;
        self.prev_limb_amount = self.limb_amount;
        self.prev_swing = self.swing;

        if self.steps > 0 {
            let n = f64::from(self.steps);
            for (p, t) in self.pos.iter_mut().zip(self.target) {
                *p += (t - *p) / n;
            }
            let n = self.steps as f32;
            self.yaw = wrap_degrees(self.yaw + wrap_degrees(self.target_yaw - self.yaw) / n);
            self.pitch += (self.target_pitch - self.pitch) / n;
            self.steps -= 1;
        }
        self.head_yaw = entity.head_yaw_degrees();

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

        let dx = self.pos[0] - self.prev_pos[0];
        let dz = self.pos[2] - self.prev_pos[2];
        let moved_sq = dx * dx + dz * dz;

        let mut facing = self.body_yaw;
        if moved_sq > MOVING_SQ {
            facing = (dz.atan2(dx).to_degrees() - 90.0) as f32;
        }
        if self.swing > 0.0 {
            facing = self.yaw;
        }
        self.turn_body(facing);

        let speed = ((moved_sq.sqrt() * 4.0) as f32).min(1.0);
        self.limb_amount += (speed - self.limb_amount) * 0.4;
        self.limb_swing += self.limb_amount;

        self.follow_cape(entity, moved_sq.sqrt());

        if self.hurt_time > 0 {
            self.hurt_time -= 1;
        }
        if self.death_time > 0 {
            self.death_time = (self.death_time + 1).min(DEATH_TICKS);
            self.dead = self.death_time >= DEATH_TICKS;
        }
        if self.shake_time > 0 {
            self.shake_time -= 1;
        }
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
        self.prev_rear = self.rear;
        if matches!(entity.kind, EntityKind::Mob { kind: HORSE })
            && entity.meta_int(HORSE_FLAGS_INDEX) & HORSE_REARING != 0
        {
            self.rear = (self.rear + (1.0 - self.rear) * 0.4 + 0.05).min(1.0);
        } else {
            self.rear = (self.rear - self.rear * 0.4 - 0.05).max(0.0);
        }
        self.age = self.age.wrapping_add(1);
    }

    fn follow_cape(&mut self, entity: &Entity, moved: f64) {
        self.prev_chase = self.chase;
        for ((chase, prev), pos) in self
            .chase
            .iter_mut()
            .zip(&mut self.prev_chase)
            .zip(self.pos)
        {
            let delta = pos - *chase;
            if delta.abs() > CHASE_SNAP {
                *chase = pos;
                *prev = pos;
            }
            *chase += delta * CHASE_FOLLOW;
        }
        self.prev_walked = self.walked;
        if self.local && !(entity.on_ground && entity.is_sneaking()) {
            self.walked += (moved * WALK_SCALE) as f32;
        }
        self.prev_bob = self.bob;
        let target = if entity.on_ground {
            moved.min(BOB_LIMIT) as f32
        } else {
            0.0
        };
        self.bob += (target - self.bob) * BOB_FOLLOW;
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
        let body_yaw = lerp_angle(self.prev_body_yaw, self.body_yaw, t);
        let head_yaw = lerp_angle(self.prev_head_yaw, self.head_yaw, t);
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
            hurt: self.hurt_time > 0 || self.death_time > 0,
            death: if self.death_time > 0 {
                ((self.death_time as f32 + t - 1.0) / DEATH_TICKS as f32).clamp(0.0, 1.0)
            } else {
                0.0
            },
            shake: if self.shake_time > 0 {
                1.0 - (self.shake_time as f32 - t) / SHAKE_TICKS as f32
            } else {
                0.0
            },
            hit: (self.hit_time as f32 - t).max(0.0),
            swell: (self.prev_fuse as f32 + (self.fuse - self.prev_fuse) as f32 * t) / FUSE_SCALE,
            rear: self.prev_rear + (self.rear - self.prev_rear) * t,
            chase: std::array::from_fn(|i| {
                lerp(self.prev_chase[i], self.chase[i]) - lerp(self.prev_pos[i], self.pos[i])
            }),
            walked: self.prev_walked + (self.walked - self.prev_walked) * t,
            bob: self.prev_bob + (self.bob - self.prev_bob) * t,
        }
    }
}

#[derive(Debug, Default)]
pub struct Animator {
    accumulator: f64,
    motions: HashMap<i32, Motion>,
    local: Option<i32>,
    dead: Vec<i32>,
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

    pub fn set_local(&mut self, id: i32) {
        self.local = Some(id);
    }

    pub fn track(&mut self, entities: &Entities) {
        self.motions
            .retain(|id, _| entities.get(*id).is_some_and(animated));
        for (id, entity) in entities.iter() {
            if animated(entity) {
                let local = self.local == Some(*id);
                let motion = self.motions.entry(*id).or_insert_with(|| Motion {
                    local,
                    ..Motion::new(entity)
                });
                if motion.kind != entity.kind {
                    *motion = Motion {
                        local,
                        ..Motion::new(entity)
                    };
                }
            }
        }
    }

    pub fn event(&mut self, id: i32, event: EntityEvent) {
        if let Some(motion) = self.motions.get_mut(&id) {
            motion.event(event);
        }
    }

    pub fn advance(&mut self, dt: f32, entities: &Entities) {
        self.accumulator += f64::from(dt.max(0.0));
        let mut ticks = 0;
        while self.accumulator >= TICK_SECONDS {
            self.accumulator -= TICK_SECONDS;
            ticks += 1;
            if ticks > MAX_CATCH_UP_TICKS {
                self.accumulator = 0.0;
                break;
            }
            for (id, motion) in &mut self.motions {
                if let Some(entity) = entities.get(*id) {
                    let was_dead = motion.dead;
                    motion.tick(entity);
                    if motion.dead && !was_dead {
                        self.dead.push(*id);
                    }
                }
            }
        }
    }

    pub fn take_dead(&mut self) -> Vec<i32> {
        std::mem::take(&mut self.dead)
    }

    pub fn partial(&self) -> f32 {
        (self.accumulator / TICK_SECONDS).clamp(0.0, 1.0) as f32
    }

    pub fn get(&self, id: i32) -> Option<&Motion> {
        self.motions.get(&id)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.motions.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut entity = player_at(0, 0, 0, 0);
        let mut motion = Motion::new(&entity);
        entity.pos.x = 96;
        let mut xs = Vec::new();
        for _ in 0..4 {
            motion.tick(&entity);
            xs.push(motion.pos[0]);
        }
        assert_eq!(xs, vec![1.0, 2.0, 3.0, 3.0]);
        let mid = motion.sample(0.5);
        assert_eq!(mid.position.x, 3.0);
        entity.pos.x = 0;
        motion.tick(&entity);
        assert_eq!(motion.sample(0.5).position.x, 2.5);
    }

    #[test]
    fn walking_builds_up_limb_swing_and_turns_the_body() {
        let mut entity = player_at(0, 0, 0, 0);
        let mut motion = Motion::new(&entity);
        for _ in 0..20 {
            entity.pos.x -= 7;
            motion.tick(&entity);
        }
        let s = motion.sample(1.0);
        assert!(s.limb_amount > 0.8, "{s:?}");
        assert!(s.limb_swing > 10.0);
        assert!(s.body_yaw > 40.0 && s.body_yaw <= 75.0, "{s:?}");
        assert!(s.head_yaw < -40.0, "{s:?}");
        for _ in 0..40 {
            motion.tick(&entity);
        }
        let s = motion.sample(1.0);
        assert!(s.limb_amount < 0.01);
    }

    #[test]
    fn body_stays_within_seventy_five_degrees_of_the_look_direction() {
        let mut entity = player_at(0, 0, 0, 0);
        let mut motion = Motion::new(&entity);
        entity.yaw = 64;
        for _ in 0..30 {
            motion.tick(&entity);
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
    fn a_finished_death_is_reported_once() {
        let mut entities = Entities::default();
        entities.spawn(5, player_at(0, 0, 0, 0));
        let mut animator = Animator::default();
        animator.track(&entities);
        animator.event(5, EntityEvent::Death);
        animator.advance(TICK_SECONDS as f32 * 10.0, &entities);
        assert!(animator.take_dead().is_empty());
        animator.advance(TICK_SECONDS as f32 * 10.0, &entities);
        animator.advance(TICK_SECONDS as f32 * 5.0, &entities);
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
        animator.advance(0.125, &entities);
        assert!((animator.partial() - 0.5).abs() < 1e-4);
        assert_eq!(animator.get(1).unwrap().age, 2);
        animator.advance(100.0, &entities);
        assert_eq!(animator.get(1).unwrap().age, 2 + MAX_CATCH_UP_TICKS);
        entities.remove(1);
        animator.track(&entities);
        assert_eq!(animator.len(), 1);
        animator.clear();
        assert_eq!(animator.partial(), 0.0);
    }
}
