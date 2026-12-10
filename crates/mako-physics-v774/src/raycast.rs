use crate::aabb::Aabb;
use crate::collision::CollisionWorld;
use crate::math::floor_double;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

impl Direction {
    pub fn id(self) -> i32 {
        match self {
            Self::Down => 0,
            Self::Up => 1,
            Self::North => 2,
            Self::South => 3,
            Self::West => 4,
            Self::East => 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockHit {
    pub pos: [i32; 3],
    pub face: Direction,
    pub hit: [f64; 3],
    pub inside: bool,
}

impl BlockHit {
    pub fn cursor(&self) -> [f32; 3] {
        [
            (self.hit[0] - f64::from(self.pos[0])) as f32,
            (self.hit[1] - f64::from(self.pos[1])) as f32,
            (self.hit[2] - f64::from(self.pos[2])) as f32,
        ]
    }
}

fn intersect_aabb(origin: [f64; 3], direction: [f64; 3], b: &Aabb) -> Option<(f64, Direction)> {
    let mins = [b.min_x, b.min_y, b.min_z];
    let maxs = [b.max_x, b.max_y, b.max_z];
    let mut t_enter = f64::NEG_INFINITY;
    let mut t_exit = f64::INFINITY;
    let mut enter_axis = 0usize;
    for axis in 0..3 {
        let d = direction[axis];
        if d == 0.0 {
            if origin[axis] < mins[axis] || origin[axis] > maxs[axis] {
                return None;
            }
            continue;
        }
        let mut near = (mins[axis] - origin[axis]) / d;
        let mut far = (maxs[axis] - origin[axis]) / d;
        if near > far {
            std::mem::swap(&mut near, &mut far);
        }
        if near > t_enter {
            t_enter = near;
            enter_axis = axis;
        }
        t_exit = t_exit.min(far);
        if t_enter > t_exit {
            return None;
        }
    }
    let face = match (enter_axis, direction[enter_axis] > 0.0) {
        (0, true) => Direction::West,
        (0, false) => Direction::East,
        (1, true) => Direction::Down,
        (1, false) => Direction::Up,
        (2, true) => Direction::North,
        (2, false) => Direction::South,
        _ => return None,
    };
    Some((t_enter.max(0.0), face))
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    t: f64,
    pos: [i32; 3],
    face: Direction,
}

fn probe(
    world: &impl CollisionWorld,
    origin: [f64; 3],
    direction: [f64; 3],
    max_distance: f64,
    pos: [i32; 3],
    boxes: &mut Vec<Aabb>,
    best: &mut Option<Candidate>,
) {
    boxes.clear();
    world.block_boxes(pos[0], pos[1], pos[2], boxes);
    for b in boxes.iter() {
        let Some((t, face)) = intersect_aabb(origin, direction, b) else {
            continue;
        };
        if t > max_distance {
            continue;
        }
        if best.is_none_or(|hit| t < hit.t) {
            *best = Some(Candidate { t, pos, face });
        }
    }
}

/// The entity a ray hits first within `range`, unless a block is nearer
/// (`block_distance`). `direction` must be a unit vector.
pub fn raycast_entity(
    origin: [f64; 3],
    direction: [f64; 3],
    range: f64,
    block_distance: Option<f64>,
    targets: impl IntoIterator<Item = (i32, Aabb)>,
) -> Option<i32> {
    let limit = block_distance.map_or(range, |block| block.min(range));
    targets
        .into_iter()
        .filter_map(|(id, target)| {
            let (t, _) = intersect_aabb(origin, direction, &target)?;
            (t <= limit).then_some((id, t))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

pub fn raycast_block(
    world: &impl CollisionWorld,
    origin: [f64; 3],
    direction: [f64; 3],
    max_distance: f64,
) -> Option<BlockHit> {
    if direction.iter().all(|&d| d == 0.0) || max_distance <= 0.0 {
        return None;
    }
    let start = [
        floor_double(origin[0]),
        floor_double(origin[1]),
        floor_double(origin[2]),
    ];
    let mut best: Option<Candidate> = None;
    let mut boxes = Vec::new();
    probe(
        world,
        origin,
        direction,
        max_distance,
        start,
        &mut boxes,
        &mut best,
    );

    let mut step = [0i32; 3];
    let mut t_max = [f64::INFINITY; 3];
    let mut t_delta = [f64::INFINITY; 3];
    for axis in 0..3 {
        let d = direction[axis];
        if d > 0.0 {
            step[axis] = 1;
            t_max[axis] = (f64::from(start[axis]) + 1.0 - origin[axis]) / d;
        } else if d < 0.0 {
            step[axis] = -1;
            t_max[axis] = (f64::from(start[axis]) - origin[axis]) / d;
        }
        t_delta[axis] = 1.0 / d.abs();
    }

    let mut block = start;
    loop {
        let axis = if t_max[0] <= t_max[1] && t_max[0] <= t_max[2] {
            0
        } else if t_max[1] <= t_max[2] {
            1
        } else {
            2
        };
        if t_max[axis] > max_distance {
            break;
        }
        block[axis] += step[axis];
        t_max[axis] += t_delta[axis];
        probe(
            world,
            origin,
            direction,
            max_distance,
            block,
            &mut boxes,
            &mut best,
        );
    }

    best.map(|c| BlockHit {
        pos: c.pos,
        face: c.face,
        hit: [
            origin[0] + direction[0] * c.t,
            origin[1] + direction[1] * c.t,
            origin[2] + direction[2] * c.t,
        ],
        inside: c.pos == start,
    })
}

#[cfg(test)]
mod tests {
    use rustc_hash::FxHashMap;

    use super::*;
    use crate::collision::{BlockKind, BlockPhysics, push_block_boxes};

    #[derive(Default)]
    struct Shapes {
        blocks: FxHashMap<(i32, i32, i32), BlockPhysics>,
    }

    impl Shapes {
        fn solid(&mut self, x: i32, y: i32, z: i32) {
            self.blocks.insert((x, y, z), BlockPhysics::SOLID);
        }

        fn floor(&mut self, top: i32, radius: i32) {
            for x in -radius..=radius {
                for z in -radius..=radius {
                    self.solid(x, top - 1, z);
                }
            }
        }

        fn set(&mut self, x: i32, y: i32, z: i32, physics: BlockPhysics) {
            self.blocks.insert((x, y, z), physics);
        }
    }

    impl CollisionWorld for Shapes {
        fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
            self.blocks
                .get(&(x, y, z))
                .copied()
                .unwrap_or(BlockPhysics::AIR)
        }

        fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
        }

        fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
            true
        }
    }

    fn hit_pos(hit: &BlockHit) -> (i32, i32, i32) {
        (hit.pos[0], hit.pos[1], hit.pos[2])
    }

    #[test]
    fn straight_down_hits_the_floor_top_face() {
        let mut shapes = Shapes::default();
        shapes.floor(64, 8);
        let hit = raycast_block(&shapes, [0.5, 65.62, 0.5], [0.0, -1.0, 0.0], 4.5).unwrap();
        assert_eq!(hit_pos(&hit), (0, 63, 0));
        assert_eq!(hit.face, Direction::Up);
        assert_eq!(hit.hit, [0.5, 64.0, 0.5]);
        assert!(!hit.inside);
        assert_eq!(hit.cursor(), [0.5, 1.0, 0.5]);
    }

    #[test]
    fn horizontal_ray_hits_the_side_face() {
        let mut shapes = Shapes::default();
        shapes.solid(5, 64, 0);
        let hit = raycast_block(&shapes, [0.5, 64.5, 0.5], [1.0, 0.0, 0.0], 4.5).unwrap();
        assert_eq!(hit_pos(&hit), (5, 64, 0));
        assert_eq!(hit.face, Direction::West);
        assert_eq!(hit.hit, [5.0, 64.5, 0.5]);
        assert_eq!(hit.cursor(), [0.0, 0.5, 0.5]);
    }

    #[test]
    fn negative_directions_hit_the_opposite_faces() {
        let mut shapes = Shapes::default();
        shapes.solid(0, 64, -5);
        let north = raycast_block(&shapes, [0.5, 64.5, 0.5], [0.0, 0.0, -1.0], 4.5).unwrap();
        assert_eq!(north.face, Direction::South);
        assert_eq!(hit_pos(&north), (0, 64, -5));
        shapes.solid(0, 70, 0);
        let up = raycast_block(&shapes, [0.5, 64.5, 0.5], [0.0, 1.0, 0.0], 8.0).unwrap();
        assert_eq!(up.face, Direction::Down);
        assert_eq!(hit_pos(&up), (0, 70, 0));
        assert_eq!(up.cursor(), [0.5, 0.0, 0.5]);
    }

    #[test]
    fn diagonal_ray_hits_the_first_face_it_crosses() {
        let mut shapes = Shapes::default();
        shapes.solid(4, 64, 0);
        let len = f64::sqrt(5.0);
        let hit =
            raycast_block(&shapes, [0.5, 66.0, 0.5], [2.0 / len, -1.0 / len, 0.0], 8.0).unwrap();
        assert_eq!(hit_pos(&hit), (4, 64, 0));
        assert_eq!(hit.face, Direction::West);
        assert!((hit.hit[0] - 4.0).abs() < 1e-9);
        assert!((hit.hit[1] - 64.25).abs() < 1e-9);
        assert_eq!(hit.hit[2], 0.5);
    }

    #[test]
    fn the_nearest_hit_wins_along_the_ray() {
        let mut shapes = Shapes::default();
        shapes.solid(2, 64, 0);
        shapes.solid(4, 64, 0);
        let hit = raycast_block(&shapes, [0.5, 64.5, 0.5], [1.0, 0.0, 0.0], 8.0).unwrap();
        assert_eq!(hit_pos(&hit), (2, 64, 0));
    }

    #[test]
    fn a_half_slab_hits_at_half_height_and_is_missed_above_it() {
        let mut shapes = Shapes::default();
        shapes.set(
            0,
            64,
            0,
            BlockPhysics {
                kind: BlockKind::SlabBottom,
                ..BlockPhysics::SOLID
            },
        );
        let hit = raycast_block(&shapes, [0.5, 66.0, 0.5], [0.0, -1.0, 0.0], 8.0).unwrap();
        assert_eq!(hit_pos(&hit), (0, 64, 0));
        assert_eq!(hit.face, Direction::Up);
        assert_eq!(hit.hit, [0.5, 64.5, 0.5]);
        assert_eq!(hit.cursor(), [0.5, 0.5, 0.5]);
        let above = raycast_block(&shapes, [0.5, 64.75, 0.5], [1.0, 0.0, 0.0], 8.0);
        assert!(above.is_none());
    }

    #[test]
    fn passable_blocks_are_skipped() {
        let mut shapes = Shapes::default();
        shapes.set(
            2,
            64,
            0,
            BlockPhysics {
                kind: BlockKind::Passable,
                ..BlockPhysics::AIR
            },
        );
        shapes.solid(3, 64, 0);
        let hit = raycast_block(&shapes, [0.5, 64.5, 0.5], [1.0, 0.0, 0.0], 8.0).unwrap();
        assert_eq!(hit_pos(&hit), (3, 64, 0));
    }

    #[test]
    fn the_reach_limit_is_respected() {
        let mut shapes = Shapes::default();
        shapes.solid(5, 64, 0);
        assert!(raycast_block(&shapes, [0.5, 64.5, 0.5], [1.0, 0.0, 0.0], 4.5).is_some());
        assert!(raycast_block(&shapes, [0.5, 64.5, 0.5], [1.0, 0.0, 0.0], 4.4).is_none());
        shapes.solid(9, 64, 0);
        assert!(raycast_block(&shapes, [0.5, 64.5, 0.5], [1.0, 0.0, 0.0], 4.5).is_some());
    }

    #[test]
    fn empty_world_and_zero_direction_miss() {
        let shapes = Shapes::default();
        assert!(raycast_block(&shapes, [0.0, 0.0, 0.0], [0.0, -1.0, 0.0], 4.5).is_none());
        assert!(raycast_block(&shapes, [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], 4.5).is_none());
    }

    #[test]
    fn starting_inside_a_block_reports_inside() {
        let mut shapes = Shapes::default();
        shapes.solid(0, 64, 0);
        let hit = raycast_block(&shapes, [0.5, 64.5, 0.5], [0.0, -1.0, 0.0], 4.5).unwrap();
        assert_eq!(hit_pos(&hit), (0, 64, 0));
        assert!(hit.inside);
        assert_eq!(hit.hit, [0.5, 64.5, 0.5]);
        assert_eq!(hit.face, Direction::Up);
    }

    #[test]
    fn the_nearest_entity_in_range_is_picked_unless_a_block_is_nearer() {
        let near = Aabb::from_feet(2.0, 64.0, 0.0, 0.6, 1.8);
        let far = Aabb::from_feet(2.5, 64.0, 0.0, 0.6, 1.8);
        let eye = [0.0, 65.0, 0.0];
        let ray = [1.0, 0.0, 0.0];
        let targets = || [(7, far), (3, near)];
        assert_eq!(raycast_entity(eye, ray, 3.0, None, targets()), Some(3));
        assert_eq!(raycast_entity(eye, ray, 1.6, None, targets()), None);
        assert_eq!(raycast_entity(eye, ray, 3.0, Some(1.0), targets()), None);
        assert_eq!(
            raycast_entity(eye, [0.0, 1.0, 0.0], 3.0, None, targets()),
            None
        );
    }
}
