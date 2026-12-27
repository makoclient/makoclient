//! What entities give off by themselves in the 1.8.9 client.

use mako_physics::{JavaRandom, cos, sin};
use mako_world::BlockState;

use crate::spawn;
use crate::spawns::Spawn;

type Out<'a> = &'a mut Vec<Spawn>;

/// An entity at the moment it gives off particles.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Body {
    pub pos: [f64; 3],
    pub motion: [f64; 3],
    pub width: f32,
    pub height: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub body_yaw: f32,
}

impl Body {
    fn at(&self, by: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| self.pos[i] + by[i])
    }

    /// Somewhere in its box.
    fn within(&self, rng: &mut JavaRandom) -> [f64; 3] {
        let [w, h] = [self.width, self.height].map(f64::from);
        let x = (rng.next_double() - 0.5) * w;
        let y = rng.next_double() * h;
        self.at([x, y, (rng.next_double() - 0.5) * w])
    }

    /// Somewhere in a box twice as wide, like most puffs.
    fn around(&self, lift: f64, rng: &mut JavaRandom) -> [f64; 3] {
        let w = f64::from(self.width);
        let x = f64::from(rng.next_float() * self.width * 2.0) - w;
        let y = lift + f64::from(rng.next_float() * self.height);
        self.at([x, y, f64::from(rng.next_float() * self.width * 2.0) - w])
    }
}

fn gaussians(rng: &mut JavaRandom, scale: f64) -> [f64; 3] {
    [0; 3].map(|_| rng.next_gaussian() * scale)
}

/// Endermen and endermites.
pub fn portal_dust(body: &Body, lift: f64, rng: &mut JavaRandom, out: Out) {
    for _ in 0..2 {
        let mut pos = body.within(rng);
        pos[1] += lift;
        let x = (rng.next_double() - 0.5) * 2.0;
        let y = -rng.next_double();
        let vel = [x, y, (rng.next_double() - 0.5) * 2.0];
        out.push(Spawn::new(spawn::PORTAL, pos, vel));
    }
}

pub fn blaze_smoke(body: &Body, rng: &mut JavaRandom, out: Out) {
    for _ in 0..2 {
        out.push(Spawn::still(spawn::SMOKE_LARGE, body.within(rng)));
    }
}

/// `flares` says which heads glow: one in four of each of a wither with armour.
pub fn wither_smoke(
    body: &Body,
    flares: [bool; 3],
    charging: bool,
    rng: &mut JavaRandom,
    out: Out,
) {
    const NEAR: f64 = 0.3_f32 as f64;
    let [pale, blue] = [0.7_f32, 0.9].map(f64::from);
    for (head, flares) in flares.into_iter().enumerate() {
        let pos = if head == 0 {
            body.at([0.0, 3.0, 0.0])
        } else {
            let turn = (body.body_yaw + 180.0 * (head as f32 - 1.0)) / 180.0 * std::f32::consts::PI;
            body.at([f64::from(cos(turn)) * 1.3, 2.2, f64::from(sin(turn)) * 1.3])
        };
        let mut puff = |id, vel| {
            let off = gaussians(rng, NEAR);
            let pos = std::array::from_fn(|i| pos[i] + off[i]);
            out.push(Spawn::new(id, pos, vel));
        };
        puff(spawn::SMOKE, [0.0; 3]);
        if flares {
            puff(spawn::SPELL_MOB, [pale, pale, 0.5]);
        }
    }
    if charging {
        for _ in 0..3 {
            let x = rng.next_gaussian();
            let y = f64::from(rng.next_float() * 3.3);
            let pos = body.at([x, y, rng.next_gaussian()]);
            out.push(Spawn::new(spawn::SPELL_MOB, pos, [pale, pale, blue]));
        }
    }
}

/// Of a guardian that swims.
pub fn guardian_wake(body: &Body, rng: &mut JavaRandom, out: Out) {
    let [yaw, pitch] = [body.yaw, body.pitch].map(|a| a * (std::f32::consts::PI / 180.0));
    let turn = -yaw - std::f32::consts::PI;
    let flat = -cos(-pitch);
    let look = [sin(turn) * flat, sin(-pitch), cos(turn) * flat].map(|v| f64::from(v) * 1.5);
    for _ in 0..2 {
        let pos = body.within(rng);
        let pos = std::array::from_fn(|i| pos[i] - look[i]);
        out.push(Spawn::still(spawn::BUBBLE, pos));
    }
}

/// Bubbles from the eye of a guardian to the middle of its target.
pub fn guardian_beam(
    body: &Body,
    eye: f32,
    target: [f64; 3],
    charge: f32,
    rng: &mut JavaRandom,
    out: Out,
) {
    let eye = f64::from(eye);
    let way: [f64; 3] = [
        target[0] - body.pos[0],
        target[1] - (body.pos[1] + eye),
        target[2] - body.pos[2],
    ];
    let far = way.iter().map(|v| v * v).sum::<f64>().sqrt();
    let way = way.map(|v| v / far);
    let charge = f64::from(charge);
    let mut along = rng.next_double();
    while along < far {
        along += 1.8 - charge + rng.next_double() * (1.7 - charge);
        let pos = body.at([way[0] * along, way[1] * along + eye, way[2] * along]);
        out.push(Spawn::still(spawn::BUBBLE, pos));
    }
}

/// One in five ticks that an iron golem walks.
pub fn golem_crumbs(body: &Body, below: BlockState, rng: &mut JavaRandom, out: Out) {
    let w = f64::from(body.width);
    let x = (f64::from(rng.next_float()) - 0.5) * w;
    let pos = body.at([x, 0.1, (f64::from(rng.next_float()) - 0.5) * w]);
    let east = 4.0 * (f64::from(rng.next_float()) - 0.5);
    let vel = [east, 0.5, (f64::from(rng.next_float()) - 0.5) * 4.0];
    out.push(Spawn {
        block: Some(below),
        ..Spawn::new(spawn::BLOCK_CRACK, pos, vel)
    });
}

/// Of a slime or magma cube that lands.
pub fn slime_splat(body: &Body, size: i32, magma: bool, rng: &mut JavaRandom, out: Out) {
    let id = if magma { spawn::FLAME } else { spawn::SLIME };
    for _ in 0..size * 8 {
        let turn = rng.next_float() * std::f32::consts::PI * 2.0;
        let far = rng.next_float() * 0.5 + 0.5;
        let [x, z] = [sin(turn), cos(turn)].map(|v| f64::from(v * size as f32 * 0.5 * far));
        out.push(Spawn::still(id, body.at([x, 0.0, z])));
    }
}

/// `time` runs from 0 to 2 while a wolf shakes itself dry.
pub fn wolf_shake(body: &Body, time: f32, rng: &mut JavaRandom, out: Out) {
    if time <= 0.4 {
        return;
    }
    let drops = (sin((time - 0.4) * std::f32::consts::PI) * 7.0) as i32;
    for _ in 0..drops {
        let x = (rng.next_float() * 2.0 - 1.0) * body.width * 0.5;
        let z = (rng.next_float() * 2.0 - 1.0) * body.width * 0.5;
        let y = f64::from(body.pos[1] as f32 + 0.8);
        let pos = [body.pos[0] + f64::from(x), y, body.pos[2] + f64::from(z)];
        out.push(Spawn::new(spawn::WATER_SPLASH, pos, body.motion));
    }
}

/// Every tenth tick of an animal in love.
pub fn love_heart(body: &Body, rng: &mut JavaRandom, out: Out) {
    let vel = gaussians(rng, 0.02);
    out.push(Spawn::new(spawn::HEART, body.around(0.5, rng), vel));
}

/// Every fourth tick of a young animal that was fed.
pub fn growth_spark(body: &Body, rng: &mut JavaRandom, out: Out) {
    out.push(Spawn::still(spawn::VILLAGER_HAPPY, body.around(0.5, rng)));
}

/// Of whatever falls into water.
pub fn splash(body: &Body, rng: &mut JavaRandom, out: Out) {
    let drops = (1.0 + body.width * 20.0).ceil() as usize;
    let surface = f64::from(body.pos[1].floor() as f32 + 1.0);
    let [mx, my, mz] = body.motion;
    for id in [spawn::BUBBLE, spawn::WATER_SPLASH] {
        for _ in 0..drops {
            let x = (rng.next_float() * 2.0 - 1.0) * body.width;
            let z = (rng.next_float() * 2.0 - 1.0) * body.width;
            let sinks = if id == spawn::BUBBLE {
                f64::from(rng.next_float() * 0.2)
            } else {
                0.0
            };
            let pos = [
                body.pos[0] + f64::from(x),
                surface,
                body.pos[2] + f64::from(z),
            ];
            out.push(Spawn::new(id, pos, [mx, my - sinks, mz]));
        }
    }
}

/// Every tick of a dying dragon; the last ones are `huge`.
pub fn dragon_blast(body: &Body, huge: bool, rng: &mut JavaRandom, out: Out) {
    let [x, y, z] = [8.0, 4.0, 8.0].map(|span| f64::from((rng.next_float() - 0.5) * span));
    let id = if huge {
        spawn::EXPLOSION_HUGE
    } else {
        spawn::EXPLOSION_LARGE
    };
    out.push(Spawn::still(id, body.at([x, y + 2.0, z])));
}

/// Of whatever flies through water.
pub fn trail_bubbles(body: &Body, out: Out) {
    let pos = body.at(body.motion.map(|v| -v * 0.25));
    out.extend([Spawn::new(spawn::BUBBLE, pos, body.motion); 4]);
}

/// Of an arrow shot with a full bow.
pub fn arrow_sparks(body: &Body, out: Out) {
    let [x, y, z] = body.motion;
    for part in 0..4 {
        let pos = body.at(body.motion.map(|v| v * f64::from(part) / 4.0));
        out.push(Spawn::new(spawn::CRIT, pos, [-x, -y + 0.2, -z]));
    }
}

/// Fireballs, lit TNT and lit minecarts with TNT.
pub fn fuse_smoke(body: &Body, out: Out) {
    out.push(Spawn::still(spawn::SMOKE, body.at([0.0, 0.5, 0.0])));
}

pub fn eye_dust(body: &Body, rng: &mut JavaRandom, out: Out) {
    let back = body.at(body.motion.map(|v| -v * 0.25));
    let x = back[0] + rng.next_double() * 0.6 - 0.3;
    let pos = [x, back[1] - 0.5, back[2] + rng.next_double() * 0.6 - 0.3];
    out.push(Spawn::new(spawn::PORTAL, pos, body.motion));
}

/// One in four ticks of a burning furnace minecart.
pub fn cart_smoke(body: &Body, out: Out) {
    out.push(Spawn::still(spawn::SMOKE_LARGE, body.at([0.0, 0.8, 0.0])));
}

/// Of a boat at full speed.
pub fn boat_spray(body: &Body, rng: &mut JavaRandom, out: Out) {
    let [mx, _, mz] = body.motion;
    let speed = (mx * mx + mz * mz).sqrt();
    if speed <= 0.2975 {
        return;
    }
    let (sin, cos) = (f64::from(body.yaw) * std::f64::consts::PI / 180.0).sin_cos();
    let mut drop = 0.0;
    while drop < 1.0 + speed * 60.0 {
        let along = f64::from(rng.next_float() * 2.0 - 1.0);
        let side = f64::from(rng.next_int(2) * 2 - 1) * 0.7;
        let [x, z] = if rng.next_bool() {
            [
                -cos * along * 0.8 + sin * side,
                -sin * along * 0.8 - cos * side,
            ]
        } else {
            [cos + sin * along * 0.7, sin - cos * along * 0.7]
        };
        let pos = body.at([x, -0.125, z]);
        out.push(Spawn::new(spawn::WATER_SPLASH, pos, body.motion));
        drop += 1.0;
    }
}

pub fn spawner_flame(at: [i32; 3], rng: &mut JavaRandom, out: Out) {
    let pos = at.map(|v| f64::from(v as f32 + rng.next_float()));
    out.push(Spawn::still(spawn::SMOKE, pos));
    out.push(Spawn::still(spawn::FLAME, pos));
}
