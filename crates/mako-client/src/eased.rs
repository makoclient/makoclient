//! Values of 1.8.9 mobs that move a little every tick.

use mako_render::mob_dragon::SPINE;

use crate::animation::lerp_angle;

pub const TRAIL: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Eased {
    pub now: f32,
    pub before: f32,
}

impl Eased {
    pub fn set(&mut self, now: f32) {
        self.before = self.now;
        self.now = now;
    }

    pub fn at(self, t: f32) -> f32 {
        self.before + (self.now - self.before) * t
    }

    pub fn toward_one(&mut self, rate: f32) {
        self.set((self.now + (1.0 - self.now) * rate + 0.05).min(1.0));
    }

    pub fn toward_zero(&mut self, rate: f32) {
        self.set((self.now - self.now * rate - 0.05).max(0.0));
    }
}

/// Where a dragon has been, one entry a tick.
#[derive(Debug, Clone, PartialEq)]
pub struct Flight {
    pub trail: [[f32; 2]; TRAIL],
    pub newest: usize,
    pub wing: Eased,
}

impl Flight {
    pub fn spine(&self, t: f32) -> [[f32; 2]; SPINE] {
        std::array::from_fn(|back| {
            let entry = |back: usize| self.trail[(self.newest + TRAIL - back) % TRAIL];
            let ([yaw, y], [old_yaw, old_y]) = (entry(back), entry(back + 1));
            [lerp_angle(old_yaw, yaw, t), old_y + (y - old_y) * t]
        })
    }
}
