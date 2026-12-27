use glam::{DVec3, Vec3};
use mako_physics::{Player, Point};
use mako_render::Camera;
use mako_world::entities::FLAG_SNEAKING;
use mako_world::{Entities, Entity, EntityKind, FixedPos};

use crate::animation::{Animator, Motion, Sample};
use crate::creature::Surroundings;
use crate::net::EntityEvent;
use crate::sim::camera_yaw;

pub const THIRD_PERSON_DISTANCE: f64 = 4.0;
pub const FIRST_PERSON_OFFSET: f32 = 0.1;
const CLIP_OFFSET: f64 = 0.1_f32 as f64;
/// A sleeper sees from higher than their eyes are.
pub const SLEEPING_EYE_HEIGHT: f64 = 0.9;
const SELF_ID: i32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Perspective {
    #[default]
    First,
    Back,
    Front,
}

impl Perspective {
    pub fn next(self) -> Self {
        match self {
            Self::First => Self::Back,
            Self::Back => Self::Front,
            Self::Front => Self::First,
        }
    }

    pub fn is_third(self) -> bool {
        self != Self::First
    }
}

/// Goes from the eye along `direction` until a block is in the way.
/// `trace` gives where a line between two points first meets a block.
fn clipped_distance(
    eye: DVec3,
    direction: DVec3,
    trace: &mut impl FnMut(Point, Point) -> Option<Point>,
) -> f64 {
    let mut distance = THIRD_PERSON_DISTANCE;
    for corner in 0..8 {
        let side = |bit: i32| f64::from((corner >> bit & 1) * 2 - 1) * CLIP_OFFSET;
        let offset = DVec3::new(side(0), side(1), side(2));
        // The client moves the far end sideways by the last offset too.
        let end = eye + direction * THIRD_PERSON_DISTANCE + offset + DVec3::X * offset.z;
        if let Some(hit) = trace((eye + offset).to_array(), end.to_array()) {
            distance = distance.min(DVec3::from(hit).distance(eye));
        }
    }
    distance
}

pub fn render_camera(
    first: &Camera,
    perspective: Perspective,
    mut trace: impl FnMut(Point, Point) -> Option<Point>,
) -> Camera {
    let look = first.forward();
    let mut pulled = |direction: Vec3| {
        let distance = clipped_distance(first.eye(), direction.as_dvec3(), &mut trace);
        first.shifted(direction * distance as f32)
    };
    match perspective {
        Perspective::First => first.shifted(-look * FIRST_PERSON_OFFSET),
        Perspective::Back => pulled(-look),
        Perspective::Front => Camera {
            yaw: first.yaw + std::f32::consts::PI,
            pitch: -first.pitch,
            ..pulled(look)
        },
    }
}

/// The view of somebody with their feet at `feet` in a bed whose head points to `head` on x and z.
pub fn sleeping_camera(first: &Camera, feet: DVec3, head: [f32; 2]) -> Camera {
    let mut camera = *first;
    camera.set_eye(feet + DVec3::Y * SLEEPING_EYE_HEIGHT);
    camera.yaw = camera_yaw(head[0].atan2(-head[1]).to_degrees());
    camera.pitch = 0.0;
    camera
}

#[derive(Debug, Default)]
pub struct SelfModel {
    entities: Entities,
    animator: Animator,
}

impl SelfModel {
    pub fn clear(&mut self) {
        self.entities.clear();
        self.animator.clear();
    }

    /// One tick of the player, on the living thing `mount`.
    pub fn tick(&mut self, player: &Player, mount: Option<&Motion>) {
        self.spawn(player);
        let at = [player.x, player.y, player.z];
        self.entities.place(SELF_ID, at, player.yaw, player.pitch);
        self.entities
            .set_flags(SELF_ID, if player.sneaking { FLAG_SNEAKING } else { 0 });
        self.animator
            .tick(&self.entities, None, |_, _| Surroundings::default());
        if let Some(motion) = self.animator.get_mut(SELF_ID) {
            motion.look(player.head_yaw);
            if let Some(mount) = mount {
                motion.sit(mount);
            }
        }
    }

    /// Shows the share `alpha` of the tick.
    pub fn show(&mut self, player: &Player, alpha: f64) {
        self.spawn(player);
        self.animator.follow(alpha);
    }

    fn spawn(&mut self, player: &Player) {
        if self.entities.get(SELF_ID).is_some() {
            return;
        }
        let zero = FixedPos { x: 0, y: 0, z: 0 };
        let entity = Entity::new(EntityKind::Player { uuid: 0 }, zero, 0, 0);
        self.entities.spawn(SELF_ID, entity);
        let at = [player.x, player.y, player.z];
        self.entities.place(SELF_ID, at, player.yaw, player.pitch);
        self.animator.track(&self.entities);
    }

    pub fn swing(&mut self) {
        self.animator.event(SELF_ID, EntityEvent::Swing);
    }

    pub fn sample(&self) -> Option<Sample> {
        self.sample_at(self.animator.partial())
    }

    pub fn sample_at(&self, t: f32) -> Option<Sample> {
        self.animator.get(SELF_ID).map(|motion| motion.sample(t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_physics::{Aabb, trace_any_block_point};
    use mako_world::{BlockState, Column, ColumnPos, World};

    fn flat_world() -> World {
        let mut world = World::new();
        for x in -1..=1 {
            for z in -1..=1 {
                world.insert_column(ColumnPos { x, z }, Column::empty());
            }
        }
        world
    }

    fn world_trace<'a>(
        world: &'a World,
        scratch: &'a mut Vec<Aabb>,
    ) -> impl FnMut(Point, Point) -> Option<Point> + 'a {
        move |from, to| trace_any_block_point(world, from, to, scratch)
    }

    fn back_distance(world: &World, eye: Vec3, yaw: f32, pitch: f32) -> f32 {
        let mut scratch = Vec::new();
        let first = Camera::new(eye, yaw, pitch);
        let view = render_camera(&first, Perspective::Back, world_trace(world, &mut scratch));
        view.position.distance(eye)
    }

    fn fill(world: &mut World, from: [i32; 3], to: [i32; 3], id: u16, meta: u8) {
        for x in from[0]..=to[0] {
            for y in from[1]..=to[1] {
                for z in from[2]..=to[2] {
                    world.set_block(x, y, z, BlockState::new(id, meta));
                }
            }
        }
    }

    fn camera() -> Camera {
        Camera::new(Vec3::new(0.5, 70.0, 0.5), 0.0, 0.0)
    }

    #[test]
    fn f5_cycles_through_three_views() {
        let mut view = Perspective::First;
        let mut seen = Vec::new();
        for _ in 0..4 {
            view = view.next();
            seen.push(view);
        }
        assert_eq!(
            seen,
            [
                Perspective::Back,
                Perspective::Front,
                Perspective::First,
                Perspective::Back
            ]
        );
        assert!(!Perspective::First.is_third() && Perspective::Front.is_third());
    }

    #[test]
    fn first_person_steps_back_by_the_vanilla_offset() {
        let first = camera();
        let view = render_camera(&first, Perspective::First, |_, _| Some([0.0; 3]));
        assert!(
            ((first.eye() - view.eye()) - (first.forward() * FIRST_PERSON_OFFSET).as_dvec3())
                .length()
                < 1e-6
        );
        assert_eq!(
            (view.yaw, view.pitch, view.fov_y),
            (first.yaw, first.pitch, first.fov_y)
        );
    }

    #[test]
    fn back_view_sits_four_blocks_behind_the_eye_in_open_air() {
        let first = camera();
        let back = render_camera(&first, Perspective::Back, |_, _| None);
        assert!(
            (back.position.distance(first.position) - THIRD_PERSON_DISTANCE as f32).abs() < 1e-4
        );
        assert!(back.forward().dot(first.forward()) > 0.999);
        assert!(back.position.z > first.position.z);
    }

    #[test]
    fn front_view_looks_back_at_the_player() {
        let mut first = camera();
        first.pitch = 0.3;
        let front = render_camera(&first, Perspective::Front, |_, _| None);
        assert!(
            (front.position.distance(first.position) - THIRD_PERSON_DISTANCE as f32).abs() < 1e-4
        );
        let to_player = (first.position - front.position).normalize();
        assert!(front.forward().dot(to_player) > 0.999);
    }

    #[test]
    fn walls_pull_the_camera_in() {
        let first = camera();
        let wall = |from: Point, to: Point| {
            let share = (3.0 - from[2]) / (to[2] - from[2]);
            let along = |i: usize| from[i] + (to[i] - from[i]) * share;
            Some([along(0), along(1), 3.0])
        };
        let back = render_camera(&first, Perspective::Back, wall);
        let gap = back.position.distance(first.position);
        assert!((gap - 2.5).abs() < 0.1, "{gap}");
        let inside = render_camera(&first, Perspective::Back, |from, _| Some(from));
        assert!(inside.position.distance(first.position) <= 0.2);
    }

    #[test]
    fn water_and_lava_do_not_block_the_camera() {
        let mut world = flat_world();
        for id in [8u16, 9, 10, 11] {
            fill(&mut world, [-1, 60, 0], [1, 80, 6], id, 0);
            let gap = back_distance(&world, Vec3::new(0.5, 70.0, 0.5), 0.0, 0.0);
            assert!(
                (gap - THIRD_PERSON_DISTANCE as f32).abs() < 1e-4,
                "{id} {gap}"
            );
        }
    }

    fn gaps_all_round(world: &World, eye: Vec3) -> Vec<f32> {
        (0..16)
            .map(|turn| back_distance(world, eye, (turn as f32 * 22.5).to_radians(), 0.0))
            .collect()
    }

    #[test]
    fn plants_below_the_eye_do_not_trap_the_camera() {
        let eye = Vec3::new(0.5, 70.95, 0.5);
        for (id, meta) in [(31u16, 1u8), (38, 0), (37, 0), (50, 5)] {
            let mut world = flat_world();
            fill(&mut world, [0, 70, 0], [0, 70, 0], id, meta);
            for gap in gaps_all_round(&world, eye) {
                assert!(gap > 3.9, "block {id} meta {meta}: {gap}");
            }
        }
    }

    #[test]
    fn flat_blocks_below_the_eye_do_not_trap_the_camera() {
        let eye = Vec3::new(0.5, 70.75, 0.5);
        for (id, meta) in [(78u16, 0u8), (171, 0), (44, 0), (72, 0)] {
            let mut world = flat_world();
            fill(&mut world, [0, 70, 0], [0, 70, 0], id, meta);
            for gap in gaps_all_round(&world, eye) {
                assert!(gap > 3.9, "block {id} meta {meta}: {gap}");
            }
        }
    }

    #[test]
    fn a_top_slab_above_the_eye_does_not_trap_the_camera() {
        let mut world = flat_world();
        fill(&mut world, [0, 70, 0], [0, 70, 0], 44, 8);
        for gap in gaps_all_round(&world, Vec3::new(0.5, 70.25, 0.5)) {
            assert!(gap > 3.9, "{gap}");
        }
    }

    #[test]
    fn plates_on_the_cell_edge_only_stop_rays_that_reach_them() {
        let eye = Vec3::new(0.5, 70.5, 0.5);
        for (id, metas) in [(65u16, 2u8..=5), (68, 2..=5), (64, 4..=7)] {
            for meta in metas {
                let mut world = flat_world();
                fill(&mut world, [0, 70, 0], [0, 70, 0], id, meta);
                let gaps = gaps_all_round(&world, eye);
                assert!(
                    gaps.iter().all(|&gap| gap > 0.3),
                    "block {id} meta {meta}: {gaps:?}"
                );
                assert!(
                    gaps.iter().filter(|&&gap| gap > 3.9).count() >= 8,
                    "block {id} meta {meta}: {gaps:?}"
                );
            }
        }
    }

    #[test]
    fn climbing_a_ladder_keeps_the_camera_distance_steady() {
        let mut world = flat_world();
        fill(&mut world, [0, 60, 0], [0, 80, 0], 65, 3);
        fill(&mut world, [-8, 60, -1], [8, 80, -1], 1, 0);
        for turn in 0..16 {
            let yaw = (turn as f32 * 22.5).to_radians();
            let mut last: Option<f32> = None;
            for step in 0..60 {
                let eye = Vec3::new(0.5, 62.0 + step as f32 * 0.1176, 0.5);
                let gap = back_distance(&world, eye, yaw, 0.1);
                assert!(gap > 0.3, "yaw {turn} step {step}: {gap}");
                if let Some(previous) = last {
                    assert!(
                        (gap - previous).abs() < 0.3,
                        "yaw {turn} step {step}: {previous} {gap}"
                    );
                }
                last = Some(gap);
            }
        }
    }

    #[test]
    fn turning_round_inside_a_ladder_changes_the_distance_smoothly() {
        let mut world = flat_world();
        fill(&mut world, [0, 70, 0], [0, 70, 0], 65, 3);
        fill(&mut world, [-8, 60, -1], [8, 80, -1], 1, 0);
        fill(&mut world, [-8, 60, 2], [8, 80, 2], 1, 0);
        let eye = Vec3::new(0.5, 70.5, 0.5);
        let mut last = back_distance(&world, eye, 0.0, 0.0);
        for quarter in 1..=1440 {
            let degree = quarter as f32 * 0.25;
            let gap = back_distance(&world, eye, degree.to_radians(), 0.0);
            assert!(gap > 0.3, "{degree}: {gap}");
            assert!((gap - last).abs() < 0.35, "{degree}: {last} {gap}");
            last = gap;
        }
    }

    #[test]
    fn own_model_walks_when_the_player_moves() {
        let mut model = SelfModel::default();
        assert!(model.sample().is_none());
        let mut player = Player::new(0.0, 64.0, 0.0, 0.0, 0.0);
        model.show(&player, 0.0);
        for _ in 0..30 {
            player.x += 0.2;
            model.tick(&player, None);
        }
        model.show(&player, 0.5);
        let sample = model.sample().unwrap();
        assert!(sample.limb_amount > 0.2);
        model.swing();
        model.tick(&player, None);
        model.tick(&player, None);
        assert!(model.sample().unwrap().swing > 0.0);
        model.clear();
        assert!(model.sample().is_none());
    }
}
