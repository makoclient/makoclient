//! How the 1.8.9 client squashes slimes and lets squids swim.

use std::f32::consts::{FRAC_PI_4, PI, TAU};

use mako_physics::JavaRandom;

const LANDED: f32 = -0.5;
const JUMPED: f32 = 1.0;
const SLIME_CALMS: f32 = 0.6;
const MAGMA_CALMS: f32 = 0.9;
const ON_LAND: f32 = -90.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Slime {
    pub stretch: f32,
    pub landed: bool,
    target: f32,
    was_on_ground: bool,
}

impl Slime {
    pub fn tick(&mut self, on_ground: bool, magma: bool) {
        self.stretch += (self.target - self.stretch) * 0.5;
        self.landed = on_ground && !self.was_on_ground;
        if self.landed {
            self.target = LANDED;
        } else if !on_ground && self.was_on_ground {
            self.target = JUMPED;
        }
        self.was_on_ground = on_ground;
        self.target *= if magma { MAGMA_CALMS } else { SLIME_CALMS };
    }
}

/// Angles in degrees, but for the tentacles.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Swim {
    pub tilt: f32,
    pub roll: f32,
    pub tentacles: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Squid {
    now: Swim,
    before: Swim,
    thrust: f32,
    turning: f32,
}

impl Squid {
    /// The server says when a new stroke starts.
    pub fn stroke(&mut self) {
        self.thrust = 0.0;
    }

    pub fn tick(&mut self, id: i32, in_water: bool, [vx, vy, vz]: [f32; 3]) {
        self.before = self.now;
        let speed = 0.2 / (JavaRandom::new(1 + i64::from(id)).next_float() + 1.0);
        self.thrust = (self.thrust + speed).min(TAU);
        if !in_water {
            self.now.tentacles = self.thrust.sin().abs() * FRAC_PI_4;
            self.now.tilt += (ON_LAND - self.now.tilt) * 0.02;
            return;
        }
        if self.thrust < PI {
            let done = self.thrust / PI;
            self.now.tentacles = (done * done * PI).sin() * FRAC_PI_4;
            if done > 0.75 {
                self.turning = 1.0;
            } else {
                self.turning *= 0.8;
            }
        } else {
            self.now.tentacles = 0.0;
            self.turning *= 0.99;
        }
        self.now.roll += PI * self.turning * 1.5;
        let up = -vx.hypot(vz).atan2(vy).to_degrees();
        self.now.tilt += (up - self.now.tilt) * 0.1;
    }

    pub fn at(&self, t: f32) -> Swim {
        let ease = |a: f32, b: f32| a + (b - a) * t;
        Swim {
            tilt: ease(self.before.tilt, self.now.tilt),
            roll: ease(self.before.roll, self.now.roll),
            tentacles: ease(self.before.tentacles, self.now.tentacles),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slime_flattens_when_it_lands_and_calms_down() {
        let mut slime = Slime::default();
        slime.tick(true, false);
        slime.tick(true, false);
        assert!((slime.stretch + 0.15).abs() < 1e-6);
        for _ in 0..30 {
            slime.tick(true, false);
        }
        assert!(slime.stretch.abs() < 1e-3);
        slime.tick(false, false);
        slime.tick(false, false);
        assert!(slime.stretch > 0.25);
    }

    #[test]
    fn a_rising_squid_stands_up_and_a_stranded_one_lies_down() {
        let mut squid = Squid::default();
        for _ in 0..100 {
            squid.tick(1, true, [0.0, 0.1, 0.0]);
        }
        assert!(squid.at(1.0).tilt.abs() < 1.0);
        for _ in 0..400 {
            squid.tick(1, false, [0.0; 3]);
        }
        assert!((squid.at(1.0).tilt - ON_LAND).abs() < 1.0);
    }
}
