//! Sounds that the 1.8.9 client makes by itself, next to the particles of the same thing.

use mako_physics::JavaRandom;

use crate::living::Body;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Noise {
    pub event: &'static str,
    pub at: [f64; 3],
    pub volume: f32,
    pub pitch: f32,
}

type Out<'a> = &'a mut Vec<Noise>;

pub(crate) fn middle(block: [i32; 3]) -> [f64; 3] {
    block.map(|v| f64::from(v) + 0.5)
}

pub(crate) fn flames(at: [f64; 3], rng: &mut JavaRandom, out: Out) {
    out.push(Noise {
        event: "fire.fire",
        at,
        volume: 1.0 + rng.next_float(),
        pitch: rng.next_float() * 0.7 + 0.3,
    });
}

pub(crate) fn stream(at: [f64; 3], rng: &mut JavaRandom, out: Out) {
    out.push(Noise {
        event: "liquid.water",
        at,
        volume: rng.next_float() * 0.25 + 0.75,
        pitch: rng.next_float() + 0.5,
    });
}

pub(crate) fn lava(event: &'static str, at: [f64; 3], rng: &mut JavaRandom, out: Out) {
    out.push(Noise {
        event,
        at,
        volume: 0.2 + rng.next_float() * 0.2,
        pitch: 0.9 + rng.next_float() * 0.15,
    });
}

pub(crate) fn hum(at: [f64; 3], rng: &mut JavaRandom, out: Out) {
    out.push(Noise {
        event: "portal.portal",
        at,
        volume: 0.5,
        pitch: rng.next_float() * 0.4 + 0.8,
    });
}

pub fn blaze(body: &Body, silent: bool, rng: &mut JavaRandom, out: Out) {
    if rng.next_int(24) == 0 && !silent {
        flames(body.pos.map(|v| v + 0.5), rng, out);
    }
}

/// Of a guardian that jumps on land.
pub fn guardian_flop(body: &Body, out: Out) {
    out.push(Noise {
        event: "mob.guardian.flop",
        at: body.pos,
        volume: 1.0,
        pitch: 1.0,
    });
}

/// Of a dragon that beats its wings down.
pub fn dragon_wings(body: &Body, rng: &mut JavaRandom, out: Out) {
    out.push(Noise {
        event: "mob.enderdragon.wings",
        at: body.pos,
        volume: 5.0,
        pitch: 0.8 + rng.next_float() * 0.3,
    });
}
