use glam::Vec3;
use mako_physics::Player;
use mako_render::Camera;
use mako_world::entities::FLAG_SNEAKING;
use mako_world::{Entities, Entity, EntityKind, FixedPos};

use crate::animation::{Animator, Sample};
use crate::net::EntityEvent;

pub const THIRD_PERSON_DISTANCE: f32 = 4.0;
pub const FIRST_PERSON_OFFSET: f32 = 0.1;
const CLIP_OFFSET: f32 = 0.1;
const RAY_STEP: f32 = 0.05;
const SELF_ID: i32 = 0;
const BLOCK_WATER: [u16; 2] = [8, 9];
const BLOCK_LAVA: [u16; 2] = [10, 11];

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

pub fn blocks_camera(id: u16) -> bool {
    id != 0 && !BLOCK_WATER.contains(&id) && !BLOCK_LAVA.contains(&id)
}

fn ray_hit(
    start: Vec3,
    direction: Vec3,
    max: f32,
    solid: &impl Fn(i32, i32, i32) -> bool,
) -> Option<f32> {
    let steps = (max / RAY_STEP).ceil() as u32;
    (1..=steps).map(|i| i as f32 * RAY_STEP).find(|&t| {
        let p = start + direction * t;
        solid(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32)
    })
}

pub fn clipped_distance(eye: Vec3, direction: Vec3, solid: &impl Fn(i32, i32, i32) -> bool) -> f32 {
    let mut distance = THIRD_PERSON_DISTANCE;
    for corner in 0..8u32 {
        let offset = Vec3::new(
            ((corner & 1) as f32 * 2.0 - 1.0) * CLIP_OFFSET,
            ((corner >> 1 & 1) as f32 * 2.0 - 1.0) * CLIP_OFFSET,
            ((corner >> 2 & 1) as f32 * 2.0 - 1.0) * CLIP_OFFSET,
        );
        let start = eye + offset;
        if let Some(t) = ray_hit(start, direction, THIRD_PERSON_DISTANCE, solid) {
            let hit = (start + direction * t - eye).length();
            distance = distance.min(hit);
        }
    }
    distance
}

pub fn render_camera(
    first: &Camera,
    perspective: Perspective,
    solid: impl Fn(i32, i32, i32) -> bool,
) -> Camera {
    let look = first.forward();
    match perspective {
        Perspective::First => first.shifted(-look * FIRST_PERSON_OFFSET),
        Perspective::Back => {
            let distance = clipped_distance(first.position, -look, &solid);
            first.shifted(-look * distance)
        }
        Perspective::Front => {
            let distance = clipped_distance(first.position, look, &solid);
            Camera {
                yaw: first.yaw + std::f32::consts::PI,
                pitch: -first.pitch,
                ..first.shifted(look * distance)
            }
        }
    }
}

fn angle_byte(degrees: f32) -> i8 {
    ((degrees * 256.0 / 360.0).floor() as i64 & 0xff) as u8 as i8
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

    pub fn update(&mut self, dt: f32, player: &Player) {
        let pos = FixedPos {
            x: (player.x * 32.0).round() as i32,
            y: (player.y * 32.0).round() as i32,
            z: (player.z * 32.0).round() as i32,
        };
        let (yaw, pitch) = (angle_byte(player.yaw), angle_byte(player.pitch));
        if self.entities.get(SELF_ID).is_none() {
            let entity = Entity::new(EntityKind::Player { uuid: 0 }, pos, yaw, pitch);
            self.entities.spawn(SELF_ID, entity);
        } else {
            self.entities
                .teleport(SELF_ID, pos, yaw, pitch, player.on_ground);
        }
        self.entities
            .head_look(SELF_ID, angle_byte(player.head_yaw));
        self.entities
            .set_flags(SELF_ID, if player.sneaking { FLAG_SNEAKING } else { 0 });
        self.animator.track(&self.entities);
        self.animator.advance(dt, &self.entities);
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
        let view = render_camera(&first, Perspective::First, |_, _, _| true);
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
        let back = render_camera(&first, Perspective::Back, |_, _, _| false);
        assert!((back.position.distance(first.position) - THIRD_PERSON_DISTANCE).abs() < 1e-4);
        assert!(back.forward().dot(first.forward()) > 0.999);
        assert!(back.position.z > first.position.z);
    }

    #[test]
    fn front_view_looks_back_at_the_player() {
        let mut first = camera();
        first.pitch = 0.3;
        let front = render_camera(&first, Perspective::Front, |_, _, _| false);
        assert!((front.position.distance(first.position) - THIRD_PERSON_DISTANCE).abs() < 1e-4);
        let to_player = (first.position - front.position).normalize();
        assert!(front.forward().dot(to_player) > 0.999);
    }

    #[test]
    fn walls_pull_the_camera_in() {
        let first = camera();
        let wall_at_z = |z: i32| move |_: i32, _: i32, bz: i32| bz >= z;
        let back = render_camera(&first, Perspective::Back, wall_at_z(3));
        let gap = back.position.distance(first.position);
        assert!((gap - 2.5).abs() < 0.2, "{gap}");
        let inside = render_camera(&first, Perspective::Back, |_, _, _| true);
        assert!(inside.position.distance(first.position) <= RAY_STEP + 0.2);
    }

    #[test]
    fn liquids_and_air_do_not_block_the_camera() {
        assert!(!blocks_camera(0));
        assert!(!blocks_camera(8) && !blocks_camera(9));
        assert!(!blocks_camera(10) && !blocks_camera(11));
        assert!(blocks_camera(1));
        assert!(blocks_camera(31));
    }

    #[test]
    fn own_model_walks_when_the_player_moves() {
        let mut model = SelfModel::default();
        assert!(model.sample().is_none());
        let mut player = Player::new(0.0, 64.0, 0.0, 0.0, 0.0);
        model.update(0.0, &player);
        for _ in 0..30 {
            player.x += 0.2;
            model.update(0.05, &player);
        }
        let sample = model.sample().unwrap();
        assert!(sample.limb_amount > 0.2);
        model.swing();
        model.update(0.05, &player);
        model.update(0.05, &player);
        assert!(model.sample().unwrap().swing > 0.0);
        model.clear();
        assert!(model.sample().is_none());
    }

    #[test]
    fn angles_wrap_into_bytes() {
        assert_eq!(angle_byte(0.0), 0);
        assert_eq!(angle_byte(90.0), 64);
        assert_eq!(angle_byte(-90.0), -64);
        assert_eq!(angle_byte(360.0 + 90.0), 64);
    }
}
