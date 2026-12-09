use glam::{DVec3, Vec3};
use mako_render::{CAPE_SEGMENTS, CapeShape, CapeSwing};

const SHOULDER_BACK: f64 = 0.3;
const SNAP: f64 = 5.0;
const FLOW_FOLLOW: f32 = 0.6;
const AIR: f32 = 3.2;
const FALL_LIFT: f32 = 45.0;
const SPRING: f32 = 0.3;
const DAMPING: f32 = 0.55;
const PULL: f32 = 0.25;
const SNEAK_LIFT: f32 = 25.0;
const MIN_FALL_LIFT: f32 = -6.0;
const MAX_FALL_LIFT: f32 = 90.0;
const MAX_LIFT: f32 = 115.0;
const MAX_SIDE: f32 = 35.0;
const RIPPLE_DEGREES: f32 = 4.0;
const RIPPLE_FULL_SPEED: f32 = 0.28;
const RIPPLE_RATE: f32 = 0.8;
const RIPPLE_PHASE: f32 = 0.9;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CapeCloth {
    anchor: DVec3,
    flow: Vec3,
    prev_flow: Vec3,
    shape: CapeShape,
    prev_shape: CapeShape,
    velocity: CapeShape,
}

fn anchor(feet: [f64; 3], body_yaw: f32) -> DVec3 {
    let (sin, cos) = f64::from(body_yaw).to_radians().sin_cos();
    DVec3::from_array(feet) + DVec3::new(sin, 0.0, -cos) * SHOULDER_BACK
}

impl CapeCloth {
    pub fn new(feet: [f64; 3], body_yaw: f32) -> Self {
        let still = [CapeSwing {
            lift: 0.0,
            side: 0.0,
        }; CAPE_SEGMENTS];
        Self {
            anchor: anchor(feet, body_yaw),
            flow: Vec3::ZERO,
            prev_flow: Vec3::ZERO,
            shape: [CapeSwing::REST; CAPE_SEGMENTS],
            prev_shape: [CapeSwing::REST; CAPE_SEGMENTS],
            velocity: still,
        }
    }

    pub fn tick(&mut self, feet: [f64; 3], body_yaw: f32, sneaking: bool) {
        let at = anchor(feet, body_yaw);
        let moved = at - self.anchor;
        if moved.length() > SNAP {
            *self = Self::new(feet, body_yaw);
            return;
        }
        self.anchor = at;
        self.prev_shape = self.shape;
        self.prev_flow = self.flow;
        self.flow = self.flow.lerp(moved.as_vec3(), FLOW_FOLLOW);

        let (sin, cos) = body_yaw.to_radians().sin_cos();
        let forward = Vec3::new(-sin, 0.0, cos);
        let right = Vec3::new(-cos, 0.0, -sin);
        let rest = CapeSwing::REST.lift;
        let floor = if sneaking { rest + SNEAK_LIFT } else { rest };
        let ahead = (self.flow.dot(forward).max(0.0) * AIR).atan().to_degrees();
        let fall = (-self.flow.y * FALL_LIFT).clamp(MIN_FALL_LIFT, MAX_FALL_LIFT);
        let target = CapeSwing {
            lift: (rest + ahead + fall).clamp(floor, MAX_LIFT),
            side: (-self.flow.dot(right) * AIR)
                .atan()
                .to_degrees()
                .clamp(-MAX_SIDE, MAX_SIDE),
        };

        let mut parent = target;
        for (swing, velocity) in self.shape.iter_mut().zip(&mut self.velocity) {
            let goal_lift = parent.lift + (target.lift - parent.lift) * PULL;
            let goal_side = parent.side + (target.side - parent.side) * PULL;
            velocity.lift = velocity.lift * DAMPING + (goal_lift - swing.lift) * SPRING;
            velocity.side = velocity.side * DAMPING + (goal_side - swing.side) * SPRING;
            swing.lift += velocity.lift;
            swing.side = (swing.side + velocity.side).clamp(-MAX_SIDE, MAX_SIDE);
            if swing.lift < floor || swing.lift > MAX_LIFT {
                swing.lift = swing.lift.clamp(floor, MAX_LIFT);
                velocity.lift = 0.0;
            }
            parent = *swing;
        }
    }

    pub fn sample(&self, t: f32, age: f32) -> CapeShape {
        let flow = self.prev_flow.lerp(self.flow, t);
        let speed = (flow.length() / RIPPLE_FULL_SPEED).min(1.0);
        std::array::from_fn(|i| {
            let (from, to) = (self.prev_shape[i], self.shape[i]);
            let reach = i as f32 / (CAPE_SEGMENTS - 1) as f32;
            let ripple = (age * RIPPLE_RATE - i as f32 * RIPPLE_PHASE).sin()
                * RIPPLE_DEGREES
                * reach
                * speed;
            CapeSwing {
                lift: from.lift + (to.lift - from.lift) * t + ripple,
                side: from.side + (to.side - from.side) * t,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(cloth: &mut CapeCloth, feet: &mut [f64; 3], step: [f64; 3], ticks: u32) {
        for _ in 0..ticks {
            for (p, s) in feet.iter_mut().zip(step) {
                *p += s;
            }
            cloth.tick(*feet, 0.0, false);
        }
    }

    fn tip(cloth: &CapeCloth) -> CapeSwing {
        cloth.shape[CAPE_SEGMENTS - 1]
    }

    #[test]
    fn a_cape_trails_when_running_and_settles_when_standing() {
        let mut feet = [0.0; 3];
        let mut cloth = CapeCloth::new(feet, 0.0);
        run(&mut cloth, &mut feet, [0.0; 3], 20);
        assert_eq!(cloth.shape, [CapeSwing::REST; CAPE_SEGMENTS]);
        run(&mut cloth, &mut feet, [0.0, 0.0, 0.216], 40);
        let walking = tip(&cloth).lift;
        assert!((30.0..55.0).contains(&walking), "{walking}");
        run(&mut cloth, &mut feet, [0.0, 0.0, 0.28], 40);
        assert!(tip(&cloth).lift > walking);
        run(&mut cloth, &mut feet, [0.0; 3], 40);
        assert!((tip(&cloth).lift - CapeSwing::REST.lift).abs() < 0.5);
    }

    #[test]
    fn the_top_of_the_cape_moves_before_the_bottom() {
        let mut feet = [0.0; 3];
        let mut cloth = CapeCloth::new(feet, 0.0);
        run(&mut cloth, &mut feet, [0.0, 0.0, 0.28], 2);
        assert!(cloth.shape[0].lift > tip(&cloth).lift);
    }

    #[test]
    fn walking_backwards_never_pushes_the_cape_into_the_back() {
        let mut feet = [0.0; 3];
        let mut cloth = CapeCloth::new(feet, 0.0);
        run(&mut cloth, &mut feet, [0.0, 0.0, -0.2], 30);
        assert!(cloth.shape.iter().all(|s| s.lift >= CapeSwing::REST.lift));
    }

    #[test]
    fn turning_swings_the_cape_to_the_side() {
        let mut cloth = CapeCloth::new([0.0; 3], 0.0);
        let mut widest = 0.0_f32;
        for step in 1..=8 {
            cloth.tick([0.0; 3], (step.min(5) * 18) as f32, false);
            widest = widest.max(tip(&cloth).side.abs());
        }
        assert!(widest > 8.0, "{widest}");
        for _ in 0..60 {
            cloth.tick([0.0; 3], 90.0, false);
        }
        assert!(tip(&cloth).side.abs() < 0.5);
    }

    #[test]
    fn falling_lifts_the_cape_and_sneaking_holds_it_out() {
        let mut feet = [0.0; 3];
        let mut cloth = CapeCloth::new(feet, 0.0);
        run(&mut cloth, &mut feet, [0.0, -2.0, 0.0], 30);
        assert!(tip(&cloth).lift > 80.0);
        assert!(tip(&cloth).lift <= MAX_LIFT);
        let mut cloth = CapeCloth::new([0.0; 3], 0.0);
        cloth.tick([0.0; 3], 0.0, true);
        assert!(cloth.shape.iter().all(|s| s.lift >= 31.0));
    }

    #[test]
    fn a_teleport_resets_the_cape() {
        let mut feet = [0.0; 3];
        let mut cloth = CapeCloth::new(feet, 0.0);
        run(&mut cloth, &mut feet, [0.0, 0.0, 0.28], 20);
        cloth.tick([100.0, 0.0, 0.0], 0.0, false);
        assert_eq!(cloth.shape, [CapeSwing::REST; CAPE_SEGMENTS]);
    }
}
