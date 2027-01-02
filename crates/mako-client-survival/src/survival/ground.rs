use mako_physics::floor_double;
use mako_world::{ColumnPos, World};

/// View distances under this one count as this one.
const LEAST_VIEW: i32 = 3;
/// So many columns inside of the view distance nothing on the ground moves.
const RIM: i32 = 2;

/// Where items and orbs on the ground of an own world tick: near the player, on loaded land.
/// Elsewhere they wait, and place, motion and age stand still.
///
/// The distance was measured with the real server at the view distances 2 and 6, see
/// `crates/mako-difftest/traces/1.8.9-server-items/unloaded_land.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ground {
    centre: ColumnPos,
    reach: i32,
}

impl Default for Ground {
    /// Everything waits.
    fn default() -> Self {
        Self {
            centre: ColumnPos { x: 0, z: 0 },
            reach: -1,
        }
    }
}

fn column_of(x: f64, z: f64) -> ColumnPos {
    ColumnPos {
        x: floor_double(x) >> 4,
        z: floor_double(z) >> 4,
    }
}

impl Ground {
    pub fn around(player: [f64; 2], view: u8) -> Self {
        Self {
            centre: column_of(player[0], player[1]),
            reach: i32::from(view).max(LEAST_VIEW) - RIM,
        }
    }

    pub fn ticks(&self, world: &World, at: [f64; 3]) -> bool {
        let ColumnPos { x, z } = column_of(at[0], at[2]);
        let distance = (x - self.centre.x).abs().max((z - self.centre.z).abs());
        distance <= self.reach
            && (x - 1..=x + 1)
                .all(|x| (z - 1..=z + 1).all(|z| world.column(ColumnPos { x, z }).is_some()))
    }
}

#[cfg(test)]
mod tests {
    use mako_world::Column;

    use super::*;

    const TRACE: &str =
        include_str!("../../../mako-difftest/traces/1.8.9-server-items/unloaded_land.json");

    fn land(radius: i32) -> World {
        let mut world = World::new();
        for x in -radius..=radius {
            for z in -radius..=radius {
                world.insert_column(ColumnPos { x, z }, Column::empty());
            }
        }
        world
    }

    fn farthest(ground: Ground, world: &World) -> Option<i32> {
        (0..40)
            .take_while(|column| ground.ticks(world, [f64::from(column * 16) + 8.5, 4.0, 8.5]))
            .last()
    }

    #[test]
    fn the_distance_is_that_of_the_real_server() {
        let world = land(8);
        let trace: serde_json::Value = serde_json::from_str(TRACE).unwrap();
        for (view, rows) in [(6, 16), (2, 7)] {
            let part = &trace["distance"][format!("view_{view}")];
            let moved: Vec<[i32; 3]> = serde_json::from_value(part["moved"].clone()).unwrap();
            assert_eq!(moved.len(), rows);
            let ground = Ground::around([8.5, 8.5], view);
            for [x, z, ticks] in moved {
                let at = [x, z].map(|column| f64::from(column * 16) + 8.5);
                let real = i64::from(ticks) == part["ticks"].as_i64().unwrap();
                assert!(real || ticks == 0);
                assert_eq!(
                    ground.ticks(&world, [at[0], 4.0, at[1]]),
                    real,
                    "{x} {z} at view distance {view}"
                );
            }
        }
        assert_eq!(farthest(Ground::default(), &world), None);
    }

    #[test]
    fn an_item_waits_until_the_land_around_it_is_there() {
        let mut world = land(3);
        let ground = Ground::around([8.5, 8.5], 12);
        assert_eq!(farthest(ground, &world), Some(2));
        world.remove_column(ColumnPos { x: 2, z: -1 });
        assert_eq!(farthest(ground, &world), Some(0));
        assert!(ground.ticks(&world, [-0.5, 4.0, 8.5]));
    }
}
