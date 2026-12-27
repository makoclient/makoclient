//! How the 1.8.9 client lays a minecart on the rail under it.

use glam::DVec3;
use mako_world::{BlockState, World};

/// Ends of a rail by its shape, from its cell.
const ENDS: [[[i32; 3]; 2]; 10] = [
    [[0, 0, -1], [0, 0, 1]],
    [[-1, 0, 0], [1, 0, 0]],
    [[-1, -1, 0], [1, 0, 0]],
    [[-1, 0, 0], [1, -1, 0]],
    [[0, 0, -1], [0, -1, 1]],
    [[0, -1, -1], [0, 0, 1]],
    [[0, 0, 1], [1, 0, 0]],
    [[0, 0, 1], [-1, 0, 0]],
    [[0, 0, -1], [-1, 0, 0]],
    [[0, 0, -1], [1, 0, 0]],
];
const PLAIN_RAIL: u16 = 66;
const HEIGHT: f64 = 0.0625;
/// Half the length of a cart over the rail.
const AXLE: f64 = 0.3_f32 as f64;
const LEAN: f64 = 73.0;

/// Where a cart is drawn, angles in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OnRail {
    pub at: DVec3,
    pub yaw: f32,
    pub pitch: f32,
}

fn ends(state: BlockState) -> Option<[[i32; 3]; 2]> {
    let meta = usize::from(state.meta());
    match state.id() {
        PLAIN_RAIL => ENDS.get(meta).copied(),
        27 | 28 | 157 => ENDS.get(meta & 7).copied(),
        _ => None,
    }
}

/// The cell of the rail at or right below `at`.
fn rail(world: &World, at: DVec3) -> Option<([i32; 3], [[i32; 3]; 2])> {
    let [x, y, z] = at.floor().as_ivec3().to_array();
    [y - 1, y]
        .into_iter()
        .find_map(|y| ends(world.block(x, y, z)).map(|ends| ([x, y, z], ends)))
}

fn snap(world: &World, at: DVec3) -> Option<DVec3> {
    let (cell, ends) = rail(world, at)?;
    let cell = DVec3::from_array(cell.map(f64::from));
    let [from, to] = ends.map(|end| {
        cell + DVec3::new(0.5, HEIGHT, 0.5) + DVec3::from_array(end.map(f64::from)) * 0.5
    });
    let way = (to - from) * DVec3::new(1.0, 2.0, 1.0);
    let along = if way.x == 0.0 {
        at.z - cell.z
    } else if way.z == 0.0 {
        at.x - cell.x
    } else {
        ((at.x - from.x) * way.x + (at.z - from.z) * way.z) * 2.0
    };
    let lift = if way.y < 0.0 {
        1.0
    } else if way.y > 0.0 {
        0.5
    } else {
        0.0
    };
    Some(from + way * along + DVec3::Y * lift)
}

/// The rail `by` blocks further along.
fn snap_ahead(world: &World, at: DVec3, by: f64) -> Option<DVec3> {
    let (cell, ends) = rail(world, at)?;
    let [from, to] = ends;
    let (dx, dz) = (f64::from(to[0] - from[0]), f64::from(to[2] - from[2]));
    let length = dx.hypot(dz);
    let (x, z) = (at.x + dx / length * by, at.z + dz / length * by);
    let rises = ends.iter().any(|end| end[1] != 0);
    let mut y = f64::from(cell[1] + i32::from(rises));
    let moved = [x.floor() as i32 - cell[0], z.floor() as i32 - cell[2]];
    if let Some(end) = ends
        .iter()
        .find(|end| end[1] != 0 && [end[0], end[2]] == moved)
    {
        y += f64::from(end[1]);
    }
    snap(world, DVec3::new(x, y, z))
}

pub fn follow(world: &World, at: DVec3, yaw: f32, pitch: f32) -> Option<OnRail> {
    let middle = snap(world, at)?;
    let front = snap_ahead(world, at, AXLE).unwrap_or(middle);
    let back = snap_ahead(world, at, -AXLE).unwrap_or(middle);
    let way = (back - front).normalize_or_zero();
    let (yaw, pitch) = if way == DVec3::ZERO {
        (yaw, pitch)
    } else {
        (
            way.z.atan2(way.x).to_degrees() as f32,
            (way.y.atan() * LEAN) as f32,
        )
    };
    Some(OnRail {
        at: middle.with_y((front.y + back.y) / 2.0),
        yaw,
        pitch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world::{Column, ColumnPos};

    fn on(meta: u8) -> OnRail {
        let mut world = World::default();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world.set_block(5, 64, 5, BlockState::new(PLAIN_RAIL, meta));
        follow(&world, DVec3::new(5.5, 64.3, 5.7), 12.0, 3.0).unwrap()
    }

    #[test]
    fn a_cart_lies_in_the_middle_of_a_straight_rail_and_leans_on_a_slope() {
        let flat = on(0);
        assert_eq!(flat.at.x, 5.5);
        assert!((flat.at.y - 64.0625).abs() < 1e-9);
        assert_eq!(flat.yaw, -90.0);
        assert_eq!(flat.pitch, 0.0);
        let slope = on(5);
        assert!(slope.pitch.abs() > 40.0, "{slope:?}");
        assert!(slope.at.y > 64.5);
    }
}
