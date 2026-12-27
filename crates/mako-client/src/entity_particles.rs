//! Which entities give off particles and sounds in a tick.

use mako_particles::living::{self, Body};
use mako_particles::noises::{self, Noise};
use mako_particles::spawns::Spawn;
use mako_physics::{Aabb, JavaRandom, water_acceleration};
use mako_world::{Entity, EntityKind, World};

use crate::animation::{Animator, Motion};
use crate::debug_screen::hitbox_size;
use crate::fed::Fed;

const SLIME: u8 = 55;
const ENDERMAN: u8 = 58;
const BLAZE: u8 = 61;
const MAGMA_CUBE: u8 = 62;
const DRAGON: u8 = 63;
const WITHER: u8 = 64;
const ENDERMITE: u8 = 67;
pub const GUARDIAN: u8 = 68;
pub(crate) const WOLF: u8 = 95;
const IRON_GOLEM: u8 = 99;
const BOAT: u8 = 1;
const EYE_OF_ENDER: u8 = 72;
const MINECART: u8 = 10;
const FURNACE_CART: i32 = 2;
const TNT_CART: i32 = 3;

const SILENT: usize = 4;
pub(crate) const FLAGS: usize = 16;
const GUARDIAN_SWIMS: i32 = 2;
const GUARDIAN_ELDER: i32 = 4;
const GUARDIAN_TARGET: usize = 17;
const WITHER_CHARGE: usize = 20;
const WITHER_ARMOURED_BELOW: f32 = 150.0;
const DRAGON_BURSTS: std::ops::RangeInclusive<i32> = 180..=200;
const GUARDIAN_EYE_SHARE: f32 = 0.5;
const GOLEM_WALKS: f64 = 2.500_000_277_905_201e-7;
/// Nothing but a dragon shows particles from farther away.
const REACH_SQUARED: f64 = 32.0 * 32.0;

/// Whether the client takes an entity for one in water.
pub fn touches_water(world: &World, [x, y, z]: [f64; 3], (width, height): (f32, f32)) -> bool {
    let half = f64::from(width) / 2.0 - 0.001;
    let bottom = y + 0.401;
    let top = (y + f64::from(height) - 0.401).max(bottom);
    let body = Aabb::new(x - half, bottom, z - half, x + half, top, z + half);
    water_acceleration(world, &body).0
}

/// Puts what the entities near `viewer` give off this tick into `out`.
pub fn tick(
    world: &World,
    animator: &Animator,
    fed: &mut Fed,
    viewer: [f64; 3],
    rng: &mut JavaRandom,
    (out, noises): (&mut Vec<Spawn>, &mut Vec<Noise>),
) {
    let entities = &world.entities;
    fed.forget_gone(entities);
    for (&id, entity) in entities.iter() {
        let Some(motion) = animator.get(id) else {
            continue;
        };
        let body = motion.body(entity, hitbox_size(entity));
        let away: f64 = (0..3).map(|i| (body.pos[i] - viewer[i]).powi(2)).sum();
        let kind = match entity.kind {
            EntityKind::Mob { kind } if kind == DRAGON || away < REACH_SQUARED => kind,
            EntityKind::Object { kind, data } if away < REACH_SQUARED => {
                object(world, entity, (kind, data), motion, &body, rng, out);
                continue;
            }
            _ => continue,
        };
        noise(entity, kind, motion, &body, rng, noises);
        mob(world, animator, entity, kind, motion, &body, rng, out);
        fed.tick(id, entity, &body, rng, out);
    }
}

fn noise(
    entity: &Entity,
    kind: u8,
    motion: &Motion,
    body: &Body,
    rng: &mut JavaRandom,
    out: &mut Vec<Noise>,
) {
    let silent = entity.meta_int(SILENT) & 0xff == 1;
    match kind {
        BLAZE => noises::blaze(body, silent, rng, out),
        GUARDIAN if motion.creature.flopped() && !silent => noises::guardian_flop(body, out),
        DRAGON if motion.dying_for() == 0 && motion.creature.beat_wings() && !silent => {
            noises::dragon_wings(body, rng, out);
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn object(
    world: &World,
    entity: &Entity,
    kind: (u8, i32),
    motion: &Motion,
    body: &Body,
    rng: &mut JavaRandom,
    out: &mut Vec<Spawn>,
) {
    match kind {
        (BOAT, _) => living::boat_spray(body, rng, out),
        (EYE_OF_ENDER, _) if touches_water(world, body.pos, (body.width, body.height)) => {
            living::trail_bubbles(body, out);
        }
        (EYE_OF_ENDER, _) => living::eye_dust(body, rng, out),
        (MINECART, TNT_CART) if motion.burns_down() => living::fuse_smoke(body, out),
        (MINECART, FURNACE_CART) if entity.meta_int(FLAGS) != 0 && rng.next_int(4) == 0 => {
            living::cart_smoke(body, out);
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn mob(
    world: &World,
    animator: &Animator,
    entity: &Entity,
    kind: u8,
    motion: &Motion,
    body: &Body,
    rng: &mut JavaRandom,
    out: &mut Vec<Spawn>,
) {
    let flags = entity.meta_int(FLAGS);
    match kind {
        ENDERMAN => living::portal_dust(body, -0.25, rng, out),
        ENDERMITE => living::portal_dust(body, 0.0, rng, out),
        BLAZE => living::blaze_smoke(body, rng, out),
        WITHER => {
            let armoured = entity.health() <= WITHER_ARMOURED_BELOW;
            let flares = [0; 3].map(|_| armoured && rng.next_int(4) == 0);
            let charging = entity.meta_int(WITHER_CHARGE) > 0;
            living::wither_smoke(body, flares, charging, rng, out);
        }
        DRAGON => {
            let ticks = motion.dying_for();
            if DRAGON_BURSTS.contains(&ticks) {
                living::dragon_blast(body, true, rng, out);
            }
            if ticks > 0 {
                living::dragon_blast(body, false, rng, out);
            }
        }
        SLIME | MAGMA_CUBE if motion.creature.landed() => {
            living::slime_splat(body, flags & 0xff, kind == MAGMA_CUBE, rng, out);
        }
        WOLF => {
            if let Some(time) = motion.shaking_for() {
                living::wolf_shake(body, time, rng, out);
            }
        }
        IRON_GOLEM => {
            let [x, y, z] = body.pos;
            let [mx, _, mz] = body.motion;
            let below = [x, y - f64::from(0.2_f32), z].map(|v| v.floor() as i32);
            let below = world.block(below[0], below[1], below[2]);
            if mx * mx + mz * mz > GOLEM_WALKS && rng.next_int(5) == 0 && !below.is_air() {
                living::golem_crumbs(body, below, rng, out);
            }
        }
        GUARDIAN => {
            if flags & GUARDIAN_SWIMS != 0 && motion.in_water() {
                living::guardian_wake(body, rng, out);
            }
            let id = entity.meta_int(GUARDIAN_TARGET);
            let target = world.entities.get(id).zip(animator.get(id));
            if let Some((target, there)) = target {
                let there = there.body(target, hitbox_size(target));
                let [x, y, z] = there.pos;
                let middle = [x, y + f64::from(there.height * 0.5), z];
                let warmup = guardian_warmup(entity) as f32;
                let charge = motion.creature.beam_ticks().min(warmup) / warmup;
                let eye = body.height * GUARDIAN_EYE_SHARE;
                living::guardian_beam(body, eye, middle, charge, rng, out);
            }
        }
        _ => {}
    }
}

/// How many ticks a guardian aims before it hits.
pub fn guardian_warmup(guardian: &Entity) -> u8 {
    if guardian.meta_int(FLAGS) & GUARDIAN_ELDER != 0 {
        60
    } else {
        80
    }
}
