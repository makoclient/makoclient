//! What blocks near the player give off by themselves, as in `randomDisplayTick` of 1.8.9.

use mako_physics::{JavaRandom, blocks_movement, has_solid_top};
use mako_world::{BlockState, World};

use crate::display_magic::{enchanting_table, fire, glowing_ore, portal};
use crate::noises::{self, Noise};
use crate::spawn;
use crate::spawns::Spawn;

const SAMPLES: usize = 1000;
const SPREAD: i32 = 16;
pub(crate) const PORTAL: u16 = 90;
const BARRIER: u16 = 166;
/// West, east, north, south.
pub(crate) const SIDES: [[i32; 2]; 4] = [[-1, 0], [1, 0], [0, -1], [0, 1]];

/// Samples the blocks around `feet`. `rained_on` tells whether rain falls on a block.
pub fn ambient(
    world: &World,
    feet: [i32; 3],
    barriers: bool,
    rained_on: &dyn Fn([i32; 3]) -> bool,
    rng: &mut JavaRandom,
    out: &mut Vec<Spawn>,
    noises: &mut Vec<Noise>,
) {
    for _ in 0..SAMPLES {
        let at = feet.map(|v| v + rng.next_int(SPREAD) - rng.next_int(SPREAD));
        let state = world.block(at[0], at[1], at[2]);
        if state.is_air() {
            continue;
        }
        display(world, at, state, rained_on, rng, out, noises);
        if barriers && state.id() == BARRIER {
            let middle = at.map(|v| f64::from(v as f32 + 0.5));
            out.push(Spawn::still(spawn::BARRIER, middle));
        }
    }
}

pub(crate) fn id_at(world: &World, [x, y, z]: [i32; 3]) -> u16 {
    world.block(x, y, z).id()
}

/// A place in a block, with the rounding of the client.
pub(crate) fn inside(block: i32, rng: &mut JavaRandom) -> f64 {
    f64::from(block as f32 + rng.next_float())
}

pub fn display(
    world: &World,
    at: [i32; 3],
    state: BlockState,
    rained_on: &dyn Fn([i32; 3]) -> bool,
    rng: &mut JavaRandom,
    out: &mut Vec<Spawn>,
    noises: &mut Vec<Noise>,
) {
    let [x, y, z] = at;
    let [bx, by, bz] = at.map(f64::from);
    let meta = state.meta();
    let mut still = |id, pos| out.push(Spawn::still(id, pos));
    match state.id() {
        8..=11 => fluid(world, at, state, rng, out, noises),
        18 | 161 => {
            if rained_on([x, y + 1, z])
                && !has_solid_top(world, [x, y - 1, z])
                && rng.next_int(15) == 1
            {
                let px = inside(x, rng);
                still(spawn::DRIP_WATER, [px, by - 0.05, inside(z, rng)]);
            }
        }
        19 if meta & 1 != 0 => sponge(world, at, rng, out),
        50 | 76 => {
            let mut pos = [bx + 0.5, by + 0.7, bz + 0.5];
            if state.id() == 76 {
                for v in &mut pos {
                    *v += (rng.next_double() - 0.5) * 0.2;
                }
            }
            let lean = match meta {
                1 => [-0.27, 0.0],
                2 => [0.27, 0.0],
                3 => [0.0, -0.27],
                4 => [0.0, 0.27],
                _ => [0.0; 2],
            };
            if lean != [0.0; 2] {
                pos = [pos[0] + lean[0], pos[1] + 0.22, pos[2] + lean[1]];
            }
            if state.id() == 76 {
                still(spawn::REDSTONE, pos);
            } else {
                still(spawn::SMOKE, pos);
                still(spawn::FLAME, pos);
            }
        }
        51 => fire(world, at, rng, out, noises),
        55 if meta > 0 => {
            let px = bx + 0.5 + (f64::from(rng.next_float()) - 0.5) * 0.2;
            let pz = bz + 0.5 + (f64::from(rng.next_float()) - 0.5) * 0.2;
            let power = f32::from(meta) / 15.0;
            let colour = [
                power * 0.6 + 0.4,
                (power * power * 0.7 - 0.5).max(0.0),
                (power * power * 0.6 - 0.7).max(0.0),
            ];
            out.push(Spawn {
                id: spawn::REDSTONE,
                pos: [px, f64::from(y as f32 + 0.0625), pz],
                vel: colour.map(f64::from),
                block: None,
            });
        }
        62 => {
            let py = by + rng.next_double() * 6.0 / 16.0;
            let along = rng.next_double() * 0.6 - 0.3;
            let [dx, dz] = match meta {
                4 => [-0.52, along],
                5 => [0.52, along],
                3 => [along, 0.52],
                _ => [along, -0.52],
            };
            let pos = [bx + 0.5 + dx, py, bz + 0.5 + dz];
            still(spawn::SMOKE, pos);
            still(spawn::FLAME, pos);
        }
        74 => glowing_ore(world, at, rng, out),
        PORTAL => portal(world, at, rng, out, noises),
        94 => {
            let mut near = |v: i32, middle: f32| {
                f64::from(v as f32 + middle) + f64::from(rng.next_float() - 0.5) * 0.2
            };
            let pos = [near(x, 0.5), near(y, 0.4), near(z, 0.5)];
            let delay = f32::from(meta >> 2) * 2.0 + 1.0;
            let along = if rng.next_bool() { delay } else { -5.0 } / 16.0;
            let [dx, dz] =
                [[0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [1.0, 0.0]][usize::from(meta & 3)];
            let [dx, dz] = [dx * along, dz * along].map(f64::from);
            still(spawn::REDSTONE, [pos[0] + dx, pos[1], pos[2] + dz]);
        }
        110 => {
            if rng.next_int(10) == 0 {
                let px = inside(x, rng);
                let pos = [px, f64::from(y as f32 + 1.1), inside(z, rng)];
                still(spawn::TOWN_AURA, pos);
            }
        }
        116 => enchanting_table(world, at, rng, out),
        117 => {
            let mut near =
                |v: i32, from: f32, span: f32| f64::from(v as f32 + from + rng.next_float() * span);
            let pos = [near(x, 0.4, 0.2), near(y, 0.7, 0.3), near(z, 0.4, 0.2)];
            still(spawn::SMOKE, pos);
        }
        119 => {
            let px = inside(x, rng);
            let pos = [px, f64::from(y as f32 + 0.8), inside(z, rng)];
            still(spawn::SMOKE, pos);
        }
        130 => {
            for _ in 0..3 {
                let side_x = (rng.next_int(2) * 2 - 1) as f32;
                let side_z = (rng.next_int(2) * 2 - 1) as f32;
                let py = inside(y, rng);
                let vel = [
                    f64::from(rng.next_float() * side_x),
                    (f64::from(rng.next_float()) - 0.5) * 0.125,
                    f64::from(rng.next_float() * side_z),
                ];
                let [ox, oz] = [side_x, side_z].map(|side| 0.25 * f64::from(side));
                out.push(Spawn {
                    id: spawn::PORTAL,
                    pos: [bx + 0.5 + ox, py, bz + 0.5 + oz],
                    vel,
                    block: None,
                });
            }
        }
        _ => {}
    }
}

fn fluid(
    world: &World,
    at @ [x, y, z]: [i32; 3],
    state: BlockState,
    rng: &mut JavaRandom,
    out: &mut Vec<Spawn>,
    noises: &mut Vec<Noise>,
) {
    let [bx, by, bz] = at.map(f64::from);
    let water = state.id() < 10;
    if water {
        if (1..8).contains(&state.meta()) {
            if rng.next_int(64) == 0 {
                noises::stream(noises::middle(at), rng, noises);
            }
        } else if rng.next_int(10) == 0 {
            let pos = [bx, by, bz].map(|v| v + f64::from(rng.next_float()));
            out.push(Spawn::still(spawn::SUSPENDED, pos));
        }
    } else if world.block(x, y + 1, z).is_air() {
        if rng.next_int(100) == 0 {
            let px = bx + f64::from(rng.next_float());
            let pos = [px, by + 1.0, bz + f64::from(rng.next_float())];
            out.push(Spawn::still(spawn::LAVA, pos));
            noises::lava("liquid.lavapop", pos, rng, noises);
        }
        if rng.next_int(200) == 0 {
            noises::lava("liquid.lava", [bx, by, bz], rng, noises);
        }
    }
    let below = id_at(world, [x, y - 2, z]);
    if rng.next_int(10) == 0
        && has_solid_top(world, [x, y - 1, z])
        && !blocks_movement(below)
        && !(8..=11).contains(&below)
    {
        let px = bx + f64::from(rng.next_float());
        let pos = [px, by - 1.05, bz + f64::from(rng.next_float())];
        let id = if water {
            spawn::DRIP_WATER
        } else {
            spawn::DRIP_LAVA
        };
        out.push(Spawn::still(id, pos));
    }
}

fn sponge(world: &World, at: [i32; 3], rng: &mut JavaRandom, out: &mut Vec<Spawn>) {
    let [x, y, z] = at;
    let [bx, by, bz] = at.map(f64::from);
    let side = rng.next_int(6);
    let [dx, dy, dz] = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ][side as usize];
    if side == 1 || has_solid_top(world, [x + dx, y + dy, z + dz]) {
        return;
    }
    let pos = if side == 0 {
        let px = bx + rng.next_double();
        [px, by - 0.05, bz + rng.next_double()]
    } else {
        let py = by + rng.next_double() * 0.8;
        let along = rng.next_double();
        let out_of = |v: f64, way: i32| if way > 0 { v + 1.1 } else { v + 0.05 };
        if dx != 0 {
            [out_of(bx, dx), py, bz + along]
        } else {
            [bx + along, py, out_of(bz, dz)]
        }
    };
    out.push(Spawn::still(spawn::DRIP_WATER, pos));
}
