use mako_physics::Aabb;
use mako_world::World;

use crate::{Particle, Rng, move_by};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sprite {
    Sheet { cell: [i32; 2] },
    Block { rect: [f32; 4], tint: [f32; 3] },
    Item { rect: [f32; 4] },
    Footprint,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockTexture {
    pub rect: [f32; 4],
    pub tint: [f32; 3],
}

impl BlockTexture {
    pub const fn plain(rect: [f32; 4]) -> Self {
        Self {
            rect,
            tint: [1.0; 3],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Behaviour {
    Falling,
    Smoke {
        drag: f32,
        base: i32,
        lift: bool,
    },
    Crit,
    Drift {
        drag: f32,
        animate: bool,
        lift: bool,
    },
    Countdown {
        drag: f64,
    },
    Splash,
    Wake,
    Lava,
    Shovel,
    Spark,
    Portal {
        origin: [f64; 3],
    },
    Enchant {
        origin: [f64; 3],
    },
    Bubble,
    Suspended,
    Drip {
        lava: bool,
        hang: i32,
    },
    Fixed {
        frame: i32,
        frames: i32,
    },
    Frames {
        first: i32,
        frames: i32,
    },
}

pub fn sheet_uv(cell: [i32; 2]) -> [f32; 4] {
    let u = cell[0].rem_euclid(16) as f32 / 16.0;
    let v = cell[1].rem_euclid(16) as f32 / 16.0;
    [u, v, u + 1.0 / 16.0, v + 1.0 / 16.0]
}

fn aged_out(p: &mut Particle) -> bool {
    let old = p.age;
    p.age += 1;
    old >= p.max_age
}

fn counted_out(p: &mut Particle) -> bool {
    let old = p.max_age;
    p.max_age -= 1;
    old <= 0
}

fn fade_index(p: &Particle) -> i32 {
    7 - p.age * 8 / p.max_age
}

fn scale_velocity(p: &mut Particle, factor: f64) {
    for v in &mut p.vel {
        *v *= factor;
    }
}

fn ground_friction(p: &mut Particle) {
    if p.on_ground {
        p.vel[0] *= f64::from(0.7f32);
        p.vel[2] *= f64::from(0.7f32);
    }
}

fn water_at(world: &World, pos: [f64; 3]) -> bool {
    let id = world
        .block(
            pos[0].floor() as i32,
            pos[1].floor() as i32,
            pos[2].floor() as i32,
        )
        .id();
    matches!(id, 8 | 9)
}

fn below_liquid_surface(world: &World, pos: [f64; 3]) -> bool {
    let (x, y, z) = (
        pos[0].floor() as i32,
        pos[1].floor() as i32,
        pos[2].floor() as i32,
    );
    let state = world.block(x, y, z);
    if !matches!(state.id(), 8..=11) {
        return false;
    }
    let level = if state.meta() >= 8 { 0 } else { state.meta() };
    let surface = (y + 1) as f32 - f32::from(level + 1) / 9.0;
    pos[1] < f64::from(surface)
}

pub(crate) fn tick(p: &mut Particle, world: &World, boxes: &mut Vec<Aabb>, rng: &mut Rng) -> bool {
    match p.behaviour {
        Behaviour::Falling => {
            let dead = aged_out(p);
            p.vel[1] -= 0.04 * f64::from(p.gravity);
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.98f32));
            ground_friction(p);
            !dead
        }
        Behaviour::Smoke { drag, base, lift } => {
            let dead = aged_out(p);
            p.set_index(base + fade_index(p));
            p.vel[1] += 0.004;
            move_by(p, world, boxes);
            if lift && p.pos[1] == p.prev[1] {
                p.vel[0] *= 1.1;
                p.vel[2] *= 1.1;
            }
            scale_velocity(p, f64::from(drag));
            ground_friction(p);
            !dead
        }
        Behaviour::Crit => {
            let dead = aged_out(p);
            p.colour[1] = (f64::from(p.colour[1]) * 0.96) as f32;
            p.colour[2] = (f64::from(p.colour[2]) * 0.9) as f32;
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.7f32));
            p.vel[1] -= f64::from(0.02f32);
            ground_friction(p);
            !dead
        }
        Behaviour::Drift {
            drag,
            animate,
            lift,
        } => {
            let dead = aged_out(p);
            if animate {
                p.set_index(fade_index(p));
            }
            move_by(p, world, boxes);
            if lift && p.pos[1] == p.prev[1] {
                p.vel[0] *= 1.1;
                p.vel[2] *= 1.1;
            }
            scale_velocity(p, f64::from(drag));
            ground_friction(p);
            !dead
        }
        Behaviour::Countdown { drag } => {
            move_by(p, world, boxes);
            scale_velocity(p, drag);
            !counted_out(p)
        }
        Behaviour::Splash => {
            p.vel[1] -= f64::from(p.gravity);
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.98f32));
            let mut alive = !counted_out(p);
            if p.on_ground {
                if rng.unit() < 0.5 {
                    alive = false;
                }
                p.vel[0] *= f64::from(0.7f32);
                p.vel[2] *= f64::from(0.7f32);
            }
            alive && !water_at(world, p.pos)
        }
        Behaviour::Wake => {
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.98f32));
            let i = 60 - p.max_age;
            p.set_index(19 + i.rem_euclid(4));
            !counted_out(p)
        }
        Behaviour::Lava => {
            let dead = aged_out(p);
            p.vel[1] -= 0.03;
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.999f32));
            ground_friction(p);
            !dead
        }
        Behaviour::Shovel => {
            let dead = aged_out(p);
            p.set_index(fade_index(p));
            p.vel[1] -= 0.03;
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.99f32));
            ground_friction(p);
            !dead
        }
        Behaviour::Spark => {
            let dead = aged_out(p);
            if p.age > p.max_age / 2 {
                p.alpha = 1.0 - (p.age - p.max_age / 2) as f32 / p.max_age as f32;
            }
            p.set_index(160 + fade_index(p));
            p.vel[1] -= 0.004;
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.91f32));
            ground_friction(p);
            !dead
        }
        Behaviour::Portal { origin } => {
            let f = p.age as f32 / p.max_age as f32;
            let g = 1.0 - (-f + f * f * 2.0);
            p.pos = [
                origin[0] + p.vel[0] * f64::from(g),
                origin[1] + p.vel[1] * f64::from(g) + f64::from(1.0 - f),
                origin[2] + p.vel[2] * f64::from(g),
            ];
            !aged_out(p)
        }
        Behaviour::Enchant { origin } => {
            let f = 1.0 - p.age as f32 / p.max_age as f32;
            let h = 1.0 - f;
            let h = h * h;
            let h = h * h;
            p.pos = [
                origin[0] + p.vel[0] * f64::from(f),
                origin[1] + p.vel[1] * f64::from(f) - f64::from(h * 1.2),
                origin[2] + p.vel[2] * f64::from(f),
            ];
            !aged_out(p)
        }
        Behaviour::Bubble => {
            p.vel[1] += 0.002;
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.85f32));
            let alive = water_at(world, p.pos);
            !counted_out(p) && alive
        }
        Behaviour::Suspended => {
            move_by(p, world, boxes);
            let alive = water_at(world, p.pos);
            !counted_out(p) && alive
        }
        Behaviour::Drip { lava, hang } => {
            if lava {
                p.colour = [
                    1.0,
                    16.0 / (40 - hang + 16) as f32,
                    4.0 / (40 - hang + 8) as f32,
                ];
            } else {
                p.colour = [0.2, 0.3, 1.0];
            }
            p.vel[1] -= f64::from(p.gravity);
            p.behaviour = Behaviour::Drip {
                lava,
                hang: hang - 1,
            };
            if hang > 0 {
                p.vel = [p.vel[0] * 0.02, p.vel[1] * 0.02, p.vel[2] * 0.02];
                p.set_index(113);
            } else {
                p.set_index(112);
            }
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.98f32));
            let alive = !counted_out(p);
            if p.on_ground {
                if !lava {
                    return false;
                }
                p.set_index(114);
                p.vel[0] *= f64::from(0.7f32);
                p.vel[2] *= f64::from(0.7f32);
            }
            alive && !below_liquid_surface(world, p.pos)
        }
        Behaviour::Frames { first, frames } => {
            let dead = aged_out(p);
            let step = p.age * (frames - 1) / p.max_age.max(1);
            p.set_index(first + step.clamp(0, frames - 1));
            !dead
        }
        Behaviour::Fixed { frame, frames } => {
            let frame = frame + 1;
            p.behaviour = Behaviour::Fixed { frame, frames };
            frame < frames
        }
    }
}
