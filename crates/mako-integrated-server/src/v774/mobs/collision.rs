//! How a box meets the blocks: what stops it, where it fits, and what lies in between.

use mako_physics_v774::collision::push_block_boxes;
use mako_physics_v774::{Aabb, BlockPhysicsTable};
use mako_world_v774::{AIR, BlockRegistry, BlockRenderClass};

use crate::v774::world::ServerWorld;

const GROUND_FRICTION: f64 = 0.6;
const STEP_HEIGHT: f64 = 0.6;
pub(super) const EPSILON: f64 = 1.0e-7;
const MAX_STEP: f64 = 8.0;

pub(super) fn is_solid(blocks: &BlockRegistry, state: u32) -> bool {
    matches!(
        blocks.render_class(state),
        BlockRenderClass::Opaque | BlockRenderClass::Translucent
    )
}

pub(super) fn solid_at(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    x: i32,
    y: i32,
    z: i32,
) -> bool {
    world
        .block(x, y, z)
        .is_some_and(|state| is_solid(blocks, state))
}

pub(super) fn is_water(blocks: &BlockRegistry, state: u32) -> bool {
    state != AIR && blocks.short_name(state) == Some("water")
}

pub(super) fn water_at(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    x: i32,
    y: i32,
    z: i32,
) -> bool {
    world
        .block(x, y, z)
        .is_some_and(|state| is_water(blocks, state))
}

pub(super) fn slipperiness(blocks: &BlockRegistry, state: u32) -> f64 {
    match blocks.short_name(state) {
        Some("ice" | "packed_ice") => 0.98,
        Some("blue_ice") => 0.989,
        Some("slime_block") => 0.8,
        _ => GROUND_FRICTION,
    }
}

thread_local! {
    /// Boxes of one block while a move is clipped; kept so the move allocates nothing.
    static BOXES: std::cell::RefCell<Vec<Aabb>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn box_range(b: &Aabb, axis: usize) -> (f64, f64) {
    match axis {
        0 => (b.min_x, b.max_x),
        1 => (b.min_y, b.max_y),
        _ => (b.min_z, b.max_z),
    }
}

/// How far the box at `position` (bottom centre, `width` by `height`) may move along `axis` by
/// `delta` before a block shape (slab, stair, fence, wall, full block) stops it.
pub(super) fn clip(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    table: &BlockPhysicsTable,
    position: [f64; 3],
    size: (f64, f64),
    axis: usize,
    delta: f64,
) -> f64 {
    let half = size.0 / 2.0;
    let low = [position[0] - half, position[1], position[2] - half];
    let high = [position[0] + half, position[1] + size.1, position[2] + half];
    let mut first = [0; 3];
    let mut last = [0; 3];
    for a in 0..3 {
        let (from, to) = if a == axis {
            (low[a].min(low[a] + delta), high[a].max(high[a] + delta))
        } else {
            (low[a] + EPSILON, high[a] - EPSILON)
        };
        first[a] = from.floor() as i32;
        last[a] = to.floor() as i32;
    }
    // A fence or wall reaches half a block above its cell.
    first[1] -= 1;
    let other = match axis {
        0 => [1, 2],
        1 => [0, 2],
        _ => [0, 1],
    };
    let mut allowed = delta;
    BOXES.with_borrow_mut(|boxes| {
        for x in first[0]..=last[0] {
            for y in first[1]..=last[1] {
                for z in first[2]..=last[2] {
                    let Some(state) = world.block(x, y, z) else {
                        continue;
                    };
                    if state == AIR {
                        continue;
                    }
                    boxes.clear();
                    push_block_boxes(table.get(blocks, state), x, y, z, boxes);
                    for b in boxes.iter() {
                        let overlaps = other.iter().all(|&o| {
                            let (lo, hi) = box_range(b, o);
                            lo < high[o] - EPSILON && hi > low[o] + EPSILON
                        });
                        if !overlaps {
                            continue;
                        }
                        let (near, far) = box_range(b, axis);
                        if delta > 0.0 && near >= high[axis] - EPSILON {
                            allowed = allowed.min(near - high[axis]);
                        } else if delta < 0.0 && far <= low[axis] + EPSILON {
                            allowed = allowed.max(far - low[axis]);
                        }
                    }
                }
            }
        }
    });
    allowed
}

/// Whether a box of this size has room at `position` (its bottom centre).
pub(in crate::v774) fn fits(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    table: &BlockPhysicsTable,
    position: [f64; 3],
    size: (f64, f64),
) -> bool {
    let half = size.0 / 2.0;
    let low = [position[0] - half, position[1], position[2] - half].map(|v| v + EPSILON);
    let high = [position[0] + half, position[1] + size.1, position[2] + half].map(|v| v - EPSILON);
    let first = low.map(|v| v.floor() as i32);
    let last = high.map(|v| v.floor() as i32);
    let hits = |b: &Aabb| {
        (0..3).all(|axis| {
            let (near, far) = box_range(b, axis);
            near < high[axis] && far > low[axis]
        })
    };
    BOXES.with_borrow_mut(|boxes| {
        for x in first[0]..=last[0] {
            // A fence or wall reaches half a block above its cell.
            for y in first[1] - 1..=last[1] {
                for z in first[2]..=last[2] {
                    let Some(state) = world.block(x, y, z).filter(|state| *state != AIR) else {
                        continue;
                    };
                    boxes.clear();
                    push_block_boxes(table.get(blocks, state), x, y, z, boxes);
                    if boxes.iter().any(hits) {
                        return false;
                    }
                }
            }
        }
        true
    })
}

/// Whether the segment from `from` to `to` passes every block shape.
pub(super) fn clear_line(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    table: &BlockPhysicsTable,
    from: [f64; 3],
    to: [f64; 3],
) -> bool {
    let delta: [f64; 3] = std::array::from_fn(|a| to[a] - from[a]);
    let length = delta.iter().map(|d| d * d).sum::<f64>().sqrt();
    if length.is_nan() || length > 128.0 {
        return false;
    }
    let hits = |b: &Aabb| {
        let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
        for axis in 0..3 {
            let (low, high) = box_range(b, axis);
            if delta[axis].abs() < EPSILON {
                if from[axis] <= low || from[axis] >= high {
                    return false;
                }
                continue;
            }
            let a = (low - from[axis]) / delta[axis];
            let z = (high - from[axis]) / delta[axis];
            enter = enter.max(a.min(z));
            leave = leave.min(a.max(z));
        }
        enter < leave
    };
    let steps = (length * 4.0).ceil().max(1.0) as i32;
    let mut last = None;
    BOXES.with_borrow_mut(|boxes| {
        for step in 0..=steps {
            let t = f64::from(step) / f64::from(steps);
            let cell: [i32; 3] = std::array::from_fn(|a| (from[a] + delta[a] * t).floor() as i32);
            if last == Some(cell) {
                continue;
            }
            last = Some(cell);
            for y in [cell[1] - 1, cell[1]] {
                let Some(state) = world.block(cell[0], y, cell[2]) else {
                    continue;
                };
                if state == AIR {
                    continue;
                }
                boxes.clear();
                push_block_boxes(table.get(blocks, state), cell[0], y, cell[2], boxes);
                if boxes.iter().any(hits) {
                    return false;
                }
            }
        }
        true
    })
}

/// What a move did: where the box ended and which axes it hit a block on.
pub(super) struct Moved {
    pub(super) position: [f64; 3],
    pub(super) hit: [bool; 3],
}

/// Moves the box by `delta`, Y first, then the longer of X and Z.
pub(super) fn slide(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    table: &BlockPhysicsTable,
    mut position: [f64; 3],
    size: (f64, f64),
    delta: [f64; 3],
) -> Moved {
    let mut hit = [false; 3];
    let order = if delta[0].abs() >= delta[2].abs() {
        [1, 0, 2]
    } else {
        [1, 2, 0]
    };
    for axis in order {
        let wanted = delta[axis].clamp(-MAX_STEP, MAX_STEP);
        if wanted == 0.0 {
            continue;
        }
        let allowed = clip(world, blocks, table, position, size, axis, wanted);
        hit[axis] = (allowed - wanted).abs() > EPSILON;
        position[axis] += allowed;
    }
    Moved { position, hit }
}

/// A move that climbs onto a ledge of up to `STEP_HEIGHT` when walking into one.
pub(super) fn walk(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    table: &BlockPhysicsTable,
    position: [f64; 3],
    size: (f64, f64),
    delta: [f64; 3],
    can_step: bool,
) -> Moved {
    let plain = slide(world, blocks, table, position, size, delta);
    if !can_step || !(plain.hit[0] || plain.hit[2]) {
        return plain;
    }
    // Try again from one step higher, then settle back down.
    let up = clip(world, blocks, table, position, size, 1, STEP_HEIGHT);
    if up <= EPSILON {
        return plain;
    }
    let raised = [position[0], position[1] + up, position[2]];
    let forward = slide(
        world,
        blocks,
        table,
        raised,
        size,
        [delta[0], 0.0, delta[2]],
    );
    let walked = |p: [f64; 3]| (p[0] - position[0]).powi(2) + (p[2] - position[2]).powi(2);
    if walked(forward.position) <= walked(plain.position) + EPSILON {
        return plain;
    }
    let down = clip(world, blocks, table, forward.position, size, 1, -up);
    let mut end = forward.position;
    end[1] += down;
    Moved {
        position: end,
        hit: [forward.hit[0], delta[1] < 0.0, forward.hit[2]],
    }
}
