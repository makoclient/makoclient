//! What the 1.8.9 client animates by itself for horses, guardians, withers, dragons and squids.

use mako_physics::{JavaRandom, cos};
use mako_render::mob_model::MobInstance;
use mako_world::{Entities, Entity, EntityKind};

use crate::animation::{lerp_angle, wrap_degrees};
use crate::eased::{Eased, Flight, TRAIL};
use crate::entity_particles::{GUARDIAN, guardian_warmup};
use crate::soft_bodies::{Slime, Squid};
use crate::wither_heads::{self, SideHeads};

const WITHER: u8 = 64;
pub const DRAGON: u8 = 63;
pub const SQUID: u8 = 94;
const SLIME: u8 = 55;
const MAGMA_CUBE: u8 = 62;
const WOLF: u8 = 95;
const HORSE: u8 = 100;

const FLAGS_INDEX: usize = 16;
const HORSE_GRAZING: i32 = 32;
const HORSE_REARING: i32 = 64;
const HORSE_CHEWING: i32 = 128;
const GUARDIAN_MOVING: i32 = 2;
const GUARDIAN_TARGET: usize = 17;

/// One in so many ticks a horse starts to swish its tail, for so many ticks.
const SWISH_CHANCE: i32 = 200;
const SWISH_TICKS: u8 = 8;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Creature {
    feed: Eased,
    rear: Eased,
    chew: Eased,
    tail: Eased,
    tail_rate: f32,
    spikes: Eased,
    side_heads: SideHeads,
    flight: Option<Box<Flight>>,
    pub squid: Squid,
    slime: Slime,
    swish: u8,
    pub wet: bool,
    /// Whether a guardian falls onto a block, and whether it just jumped off again.
    flopping: bool,
    flopped: bool,
    /// What a guardian aims at, and for how many ticks.
    aim: (i32, u8),
}

/// Where the creature stands at a tick.
pub struct Stance {
    pub pos: [f64; 3],
    pub moved: [f64; 3],
    pub yaw: f32,
    pub body_yaw: f32,
    /// Counts up, for what happens by chance.
    pub age: u32,
    pub around: Surroundings,
}

/// What the world around a creature does to it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Surroundings {
    pub in_water: bool,
    pub on_cube: bool,
    pub rained_on: bool,
}

/// Whether a creature moves by its [`Surroundings`].
pub fn feels_surroundings(kind: u8) -> bool {
    matches!(kind, GUARDIAN | SQUID | WOLF)
}

fn mob_kind(entity: &Entity) -> u8 {
    match entity.kind {
        EntityKind::Mob { kind } => kind,
        _ => 0,
    }
}

impl Creature {
    pub fn tick(&mut self, entity: &Entity, entities: &Entities, stance: &Stance) {
        let around = stance.around;
        let chance = || JavaRandom::new((i64::from(stance.age) << 32) ^ i64::from(entity.spawn));
        match mob_kind(entity) {
            HORSE => {
                self.tick_horse(entity.meta_int(FLAGS_INDEX));
                self.swish = match self.swish {
                    0 => u8::from(chance().next_int(SWISH_CHANCE) == 0),
                    SWISH_TICKS.. => 0,
                    ticks => ticks + 1,
                };
            }
            GUARDIAN => {
                self.tick_aim(entity);
                self.swim(entity, around.in_water, chance().next_float());
                self.flop(entity.smooth.motion[1], around);
            }
            SQUID => {
                let velocity = entity.smooth.motion.map(|v| v as f32);
                self.squid
                    .tick(entity.spawn as i32, around.in_water, velocity);
            }
            kind @ (SLIME | MAGMA_CUBE) => self.slime.tick(entity.on_ground, kind == MAGMA_CUBE),
            WOLF => self.wet |= around.in_water || around.rained_on,
            WITHER => wither_heads::turn(&mut self.side_heads, entity, entities, stance),
            DRAGON => self.tick_dragon(stance),
            _ => {}
        }
    }

    fn tick_aim(&mut self, guardian: &Entity) {
        let target = guardian.meta_int(GUARDIAN_TARGET);
        if target != self.aim.0 {
            self.aim = (target, 0);
        }
        if target != 0 {
            self.aim.1 = (self.aim.1 + 1).min(guardian_warmup(guardian));
        }
    }

    fn swim(&mut self, guardian: &Entity, in_water: bool, flop: f32) {
        if in_water {
            self.tick_guardian(guardian.meta_int(FLAGS_INDEX) & GUARDIAN_MOVING != 0);
        } else {
            self.tail_rate = 2.0;
            self.tail.set(self.tail.now + self.tail_rate);
            self.spikes.set(flop);
        }
    }

    fn flop(&mut self, rising: f64, around: Surroundings) {
        self.flopped = !around.in_water && self.flopping && rising > 0.0;
        if !around.in_water {
            self.flopping = rising < 0.0 && around.on_cube;
        }
    }

    pub fn flopped(&self) -> bool {
        self.flopped
    }

    /// Whether the wings of a dragon just began to go down.
    pub fn beat_wings(&self) -> bool {
        let low = |phase: f32| cos(phase * std::f32::consts::PI * 2.0);
        self.flight
            .as_ref()
            .is_some_and(|flight| low(flight.wing.before) <= -0.3 && low(flight.wing.now) >= -0.3)
    }

    pub fn landed(&self) -> bool {
        self.slime.landed
    }

    /// For how many ticks a guardian has aimed.
    pub fn beam_ticks(&self) -> f32 {
        f32::from(self.aim.1)
    }

    fn tick_horse(&mut self, flags: i32) {
        if flags & HORSE_GRAZING != 0 {
            self.feed.toward_one(0.4);
        } else {
            self.feed.toward_zero(0.4);
        }
        if flags & HORSE_REARING != 0 {
            self.feed = Eased::default();
            self.rear.toward_one(0.4);
        } else {
            let x = self.rear.now;
            self.rear
                .set((x + (0.8 * x * x * x - x) * 0.6 - 0.05).max(0.0));
        }
        if flags & HORSE_CHEWING != 0 {
            self.chew.toward_one(0.7);
        } else {
            self.chew.toward_zero(0.7);
        }
    }

    fn tick_guardian(&mut self, moving: bool) {
        let spikes = self.spikes.now;
        if moving {
            if self.tail_rate < 0.5 {
                self.tail_rate = 4.0;
            } else {
                self.tail_rate += (0.5 - self.tail_rate) * 0.1;
            }
            self.spikes.set(spikes - spikes * 0.25);
        } else {
            self.tail_rate += (0.125 - self.tail_rate) * 0.2;
            self.spikes.set(spikes + (1.0 - spikes) * 0.06);
        }
        self.tail.set(self.tail.now + self.tail_rate);
    }

    fn tick_dragon(&mut self, stance: &Stance) {
        let entry = [stance.yaw, stance.pos[1] as f32];
        let flight = self.flight.get_or_insert_with(|| {
            Box::new(Flight {
                trail: [entry; TRAIL],
                newest: 0,
                wing: Eased::default(),
            })
        });
        let [dx, dy, dz] = stance.moved;
        let beat = 0.2 / (dx.hypot(dz) * 10.0 + 1.0) * dy.exp2();
        flight.wing.set(flight.wing.now + beat as f32);
        flight.newest = (flight.newest + 1) % TRAIL;
        flight.trail[flight.newest] = entry;
    }

    /// How far a horse reared a tick ago, which is where its rider sits.
    pub fn rearing_before(&self) -> f32 {
        self.rear.before
    }

    /// Stretch of a slime, or tilt, roll and tentacles of a squid.
    pub fn shape(&self, t: f32, squid: bool) -> [f32; 3] {
        if squid {
            let swim = self.squid.at(t);
            [swim.tilt, swim.roll, swim.tentacles]
        } else {
            [self.slime.stretch, 0.0, 0.0]
        }
    }

    pub fn pose(&self, entity: &Entity, mob: &mut MobInstance, t: f32) {
        mob.feed = self.feed.at(t);
        mob.rear = self.rear.at(t);
        mob.chew = self.chew.at(t);
        mob.tail = self.tail.at(t);
        mob.spikes = self.spikes.at(t);
        mob.side_heads = self.side_heads.map(|[yaw, pitch]| {
            let yaw = lerp_angle(yaw.before, yaw.now, t);
            [wrap_degrees(yaw - mob.body_yaw), pitch.at(t)]
        });
        mob.stretch = self.slime.stretch;
        mob.swish = self.swish > 0;
        if mob_kind(entity) == SQUID {
            let swim = self.squid.at(t);
            mob.flap = swim.tentacles;
            mob.lean = [swim.tilt, swim.roll];
        }
        if let Some(flight) = &self.flight {
            // A dying dragon stays the way it was.
            let t = if mob.dying > 0.0 { 0.0 } else { t };
            mob.dragon.wing = flight.wing.at(t.max(f32::from(u8::from(mob.dying > 0.0))));
            mob.dragon.spine = flight.spine(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rearing_horse_stops_grazing_and_comes_down_again() {
        let mut horse = Creature::default();
        for _ in 0..20 {
            horse.tick_horse(HORSE_GRAZING);
        }
        assert_eq!(horse.feed.now, 1.0);
        for _ in 0..20 {
            horse.tick_horse(HORSE_GRAZING | HORSE_REARING);
        }
        assert_eq!((horse.feed.now, horse.rear.now), (0.0, 1.0));
        horse.tick_horse(0);
        assert!((horse.rear.now - 0.83).abs() < 1e-6);
        for _ in 0..20 {
            horse.tick_horse(0);
        }
        assert_eq!(horse.rear.now, 0.0);
    }

    #[test]
    fn a_dragons_spine_follows_where_it_was() {
        let mut dragon = Creature::default();
        for tick in 0..30 {
            dragon.tick_dragon(&Stance {
                pos: [0.0, f64::from(tick), 0.0],
                moved: [0.0; 3],
                yaw: 0.0,
                body_yaw: 0.0,
                age: 0,
                around: Surroundings::default(),
            });
        }
        let spine = dragon.flight.unwrap().spine(1.0);
        assert_eq!([spine[0][1], spine[5][1], spine[23][1]], [29.0, 24.0, 6.0]);
    }
}
