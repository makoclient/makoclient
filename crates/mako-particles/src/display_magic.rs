//! What burning, glowing and enchanted blocks give off in 1.8.9.

use mako_physics::{JavaRandom, has_solid_top, is_opaque_cube};
use mako_world::World;
use mako_world::model_state::flammable;

use crate::display::{PORTAL, SIDES, id_at, inside};
use crate::noises::{self, Noise};
use crate::spawn;
use crate::spawns::Spawn;

const BOOKSHELF: u16 = 47;

pub(crate) fn fire(
    world: &World,
    at @ [x, y, z]: [i32; 3],
    rng: &mut JavaRandom,
    out: &mut Vec<Spawn>,
    noises: &mut Vec<Noise>,
) {
    let [bx, by, bz] = at.map(f64::from);
    if rng.next_int(24) == 0 {
        noises::flames(noises::middle(at), rng, noises);
    }
    let mut smoke = |pos| out.push(Spawn::still(spawn::SMOKE_LARGE, pos));
    if has_solid_top(world, [x, y - 1, z]) || flammable(id_at(world, [x, y - 1, z])) {
        for _ in 0..3 {
            let px = bx + rng.next_double();
            let py = by + rng.next_double() * 0.5 + 0.5;
            smoke([px, py, bz + rng.next_double()]);
        }
        return;
    }
    let thin = f64::from(0.1_f32);
    for [dx, dz] in SIDES {
        if !flammable(id_at(world, [x + dx, y, z + dz])) {
            continue;
        }
        for _ in 0..2 {
            let [mut px, py, mut pz] = [0; 3].map(|_| rng.next_double());
            match [dx, dz] {
                [-1, _] => px *= thin,
                [1, _] => px = 1.0 - px * thin,
                [_, -1] => pz *= thin,
                _ => pz = 1.0 - pz * thin,
            }
            smoke([bx + px, by + py, bz + pz]);
        }
    }
    if flammable(id_at(world, [x, y + 1, z])) {
        for _ in 0..2 {
            let [px, py, pz] = [0; 3].map(|_| rng.next_double());
            smoke([bx + px, by + 1.0 - py * thin, bz + pz]);
        }
    }
}

pub(crate) fn glowing_ore(world: &World, at: [i32; 3], rng: &mut JavaRandom, out: &mut Vec<Spawn>) {
    const GAP: f64 = 0.0625;
    let [x, y, z] = at;
    let low = at.map(f64::from);
    let open = |dx, dy, dz| !is_opaque_cube(id_at(world, [x + dx, y + dy, z + dz]));
    for side in 0..6 {
        let mut pos = at.map(|v| inside(v, rng));
        match side {
            0 if open(0, 1, 0) => pos[1] = low[1] + GAP + 1.0,
            1 if open(0, -1, 0) => pos[1] = low[1] - GAP,
            2 if open(0, 0, 1) => pos[2] = low[2] + GAP + 1.0,
            3 if open(0, 0, -1) => pos[2] = low[2] - GAP,
            4 if open(1, 0, 0) => pos[0] = low[0] + GAP + 1.0,
            5 if open(-1, 0, 0) => pos[0] = low[0] - GAP,
            _ => {}
        }
        // The client compares the height with 0 instead of the bottom of the block.
        let floor = [low[0], 0.0, low[2]];
        if (0..3).any(|i| pos[i] < floor[i] || pos[i] > low[i] + 1.0) {
            out.push(Spawn::still(spawn::REDSTONE, pos));
        }
    }
}

pub(crate) fn portal(
    world: &World,
    at @ [x, y, z]: [i32; 3],
    rng: &mut JavaRandom,
    out: &mut Vec<Spawn>,
    noises: &mut Vec<Noise>,
) {
    if rng.next_int(100) == 0 {
        noises::hum(noises::middle(at), rng, noises);
    }
    let along_x = [-1, 1]
        .iter()
        .any(|dx| id_at(world, [x + dx, y, z]) == PORTAL);
    for _ in 0..4 {
        let mut pos = at.map(|v| inside(v, rng));
        let mut vel = [0; 3].map(|_| (f64::from(rng.next_float()) - 0.5) * 0.5);
        let side = (rng.next_int(2) * 2 - 1) as f32;
        let across = if along_x { 2 } else { 0 };
        pos[across] = f64::from(at[across]) + 0.5 + 0.25 * f64::from(side);
        vel[across] = f64::from(rng.next_float() * 2.0 * side);
        out.push(Spawn {
            id: spawn::PORTAL,
            pos,
            vel,
            block: None,
        });
    }
}

pub(crate) fn enchanting_table(
    world: &World,
    at @ [x, y, z]: [i32; 3],
    rng: &mut JavaRandom,
    out: &mut Vec<Spawn>,
) {
    let [bx, by, bz] = at.map(f64::from);
    for i in -2..=2_i32 {
        for j in -2..=2_i32 {
            if i.abs() < 2 && j.abs() < 2 || rng.next_int(16) != 0 {
                continue;
            }
            for k in 0..=1 {
                if id_at(world, [x + i, y + k, z + j]) != BOOKSHELF {
                    continue;
                }
                if id_at(world, [x + i / 2, y, z + j / 2]) != 0 {
                    break;
                }
                let vel = [
                    f64::from(i as f32 + rng.next_float()) - 0.5,
                    f64::from(k as f32 - rng.next_float() - 1.0),
                    f64::from(j as f32 + rng.next_float()) - 0.5,
                ];
                out.push(Spawn {
                    id: spawn::ENCHANT,
                    pos: [bx + 0.5, by + 2.0, bz + 0.5],
                    vel,
                    block: None,
                });
            }
        }
    }
}
