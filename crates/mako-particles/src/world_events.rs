//! Particles of the world events and explosions that a 1.8.9 server announces.

use std::f64::consts::{PI, TAU};

use mako_physics::JavaRandom;

use crate::spawns::Spawn;
use crate::{ParticleSystem, make, spawn};

type Out<'a> = &'a mut Vec<Spawn>;

const EYE_RING: usize = 40;
const POTION_SPELLS: usize = 100;
const DEFAULT_GROWTH: i32 = 15;

/// Out of the front of a dispenser.
pub fn dispenser_smoke(at: [i32; 3], data: i32, rng: &mut JavaRandom, out: Out) {
    let [dx, dz] = [data % 3 - 1, data / 3 % 3 - 1].map(f64::from);
    let [x, y, z] = at.map(f64::from);
    let front = [x + dx * 0.6 + 0.5, y + 0.5, z + dz * 0.6 + 0.5];
    for _ in 0..10 {
        let speed = rng.next_double() * 0.2 + 0.01;
        let mut off = |span: f64| (rng.next_double() - 0.5) * span * 0.5;
        let pos = [
            front[0] + dx * 0.01 + off(dz),
            front[1] + off(1.0),
            front[2] + dz * 0.01 + off(dx),
        ];
        let vel = [dx * speed, -0.03, dz * speed].map(|v| v + rng.next_gaussian() * 0.01);
        out.push(Spawn::new(spawn::SMOKE, pos, vel));
    }
}

/// Where a potion or an eye of ender breaks.
pub fn shards(pos: [f64; 3], rng: &mut JavaRandom, out: Out) {
    for _ in 0..8 {
        let x = rng.next_gaussian() * 0.15;
        let y = rng.next_double() * 0.2;
        let vel = [x, y, rng.next_gaussian() * 0.15];
        out.push(Spawn::new(spawn::ITEM_CRACK, pos, vel));
    }
}

/// The ring around a broken eye of ender.
pub fn eye_ring(at: [i32; 3], out: Out) {
    let [x, y, z] = at.map(f64::from);
    for step in 0..EYE_RING {
        let (sin, cos) = (step as f64 * TAU / EYE_RING as f64).sin_cos();
        let pos = [x + 0.5 + cos * 5.0, y - 0.4, z + 0.5 + sin * 5.0];
        for speed in [5.0, 7.0] {
            let vel = [-speed * cos, 0.0, -speed * sin];
            out.push(Spawn::new(spawn::PORTAL, pos, vel));
        }
    }
}

/// A spawner that just made mobs.
pub fn spawner_burst(at: [i32; 3], rng: &mut JavaRandom, out: Out) {
    for _ in 0..20 {
        let pos = at.map(|v| f64::from(v) + 0.5 + (f64::from(rng.next_float()) - 0.5) * 2.0);
        out.push(Spawn::still(spawn::SMOKE, pos));
        out.push(Spawn::still(spawn::FLAME, pos));
    }
}

/// Bone meal on a plant that is `tall` high.
pub fn growth(at: [i32; 3], count: i32, tall: f64, rng: &mut JavaRandom, out: Out) {
    let count = if count == 0 { DEFAULT_GROWTH } else { count };
    for _ in 0..count {
        let vel = [0; 3].map(|_| rng.next_gaussian() * 0.02);
        let x = f64::from(at[0] as f32 + rng.next_float());
        let y = f64::from(at[1]) + f64::from(rng.next_float()) * tall;
        let pos = [x, y, f64::from(at[2] as f32 + rng.next_float())];
        out.push(Spawn::new(spawn::VILLAGER_HAPPY, pos, vel));
    }
}

pub fn explosion(
    centre: [f64; 3],
    power: f32,
    blocks: &[(i32, i32, i32)],
    rng: &mut JavaRandom,
    out: Out,
) {
    let id = if power < 2.0 {
        spawn::EXPLOSION_LARGE
    } else {
        spawn::EXPLOSION_HUGE
    };
    out.push(Spawn::new(id, centre, [1.0, 0.0, 0.0]));
    for &(x, y, z) in blocks {
        let pos = [x, y, z].map(|v| f64::from(v as f32 + rng.next_float()));
        let away: [f64; 3] = std::array::from_fn(|i| pos[i] - centre[i]);
        let far = f64::from(away.iter().map(|v| v * v).sum::<f64>().sqrt() as f32);
        let push = 0.5 / (far / f64::from(power) + 0.1)
            * f64::from(rng.next_float() * rng.next_float() + 0.3);
        let vel = away.map(|v| v / far * push);
        let middle = std::array::from_fn(|i| (pos[i] + centre[i]) / 2.0);
        out.push(Spawn::new(spawn::EXPLOSION_NORMAL, middle, vel));
        out.push(Spawn::new(spawn::SMOKE, pos, vel));
    }
}

/// One swirl of the cloud of a splash potion.
#[derive(Debug, Clone, Copy)]
pub struct Swirl {
    pub spawn: Spawn,
    pub speed: f64,
    pub shade: f32,
}

pub fn potion_swirls(at: [i32; 3], instant: bool, rng: &mut JavaRandom) -> Vec<Swirl> {
    let id = if instant {
        spawn::SPELL_INSTANT
    } else {
        spawn::SPELL
    };
    let [x, y, z] = at.map(f64::from);
    (0..POTION_SPELLS)
        .map(|_| {
            let speed = rng.next_double() * 4.0;
            let (sin, cos) = (rng.next_double() * PI * 2.0).sin_cos();
            let vel = [cos * speed, 0.01 + rng.next_double() * 0.5, sin * speed];
            let pos = [x + vel[0] * 0.1, y + 0.3, z + vel[2] * 0.1];
            Swirl {
                spawn: Spawn::new(id, pos, vel),
                speed,
                shade: 0.75 + rng.next_float() * 0.25,
            }
        })
        .collect()
}

impl ParticleSystem {
    /// The cloud of a splash potion. Seen from anywhere near `viewer`.
    pub fn potion_cloud(&mut self, viewer: [f64; 3], swirls: &[Swirl], colour: [f32; 3]) {
        for &Swirl {
            spawn: Spawn { id, pos, vel, .. },
            speed,
            shade,
        } in swirls
        {
            if !self.allowed() || !Self::in_range(viewer, pos, false) {
                continue;
            }
            let Some(mut spell) = make(id, pos, vel, None, &mut self.rng) else {
                continue;
            };
            spell.colour = colour.map(|c| c * shade);
            let lift = f64::from(0.1_f32);
            spell.vel = [
                spell.vel[0] * speed,
                (spell.vel[1] - lift) * speed + lift,
                spell.vel[2] * speed,
            ];
            self.push(spell);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_splash_potion_makes_a_hundred_swirls_of_its_colour() {
        let mut system = ParticleSystem::new(1);
        let swirls = potion_swirls([0, 1, 0], false, &mut JavaRandom::new(1));
        system.potion_cloud([0.0; 3], &swirls, [0.0, 1.0, 0.0]);
        assert_eq!(system.len(), POTION_SPELLS);
        assert!(system.particles().iter().all(|p| p.colour[1] >= 0.75));
    }

    #[test]
    fn an_eye_of_ender_breaks_with_a_ring_that_closes_in() {
        let mut ring = Vec::new();
        eye_ring([0, 10, 0], &mut ring);
        assert_eq!(ring.len(), 2 * EYE_RING);
        for one in ring {
            assert!(((one.pos[0] - 0.5) * one.vel[0]) <= 1e-9);
            assert!((one.pos[1] - 9.6).abs() < 1e-9);
        }
    }
}
