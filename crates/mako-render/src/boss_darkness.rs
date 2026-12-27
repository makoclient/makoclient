//! How a wither in view slowly darkens the light and the fog of 1.8.9.

use crate::daylight::TICKS_PER_SECOND;

const RISE: f32 = 0.05;
const FALL: f32 = 0.0125;
const LEFT: [f32; 3] = [0.7, 0.6, 0.6];

#[derive(Debug, Default)]
pub struct BossDarkness {
    value: f32,
    previous: f32,
    pending: f64,
}

impl BossDarkness {
    pub fn advance(&mut self, seconds: f32, wither_in_view: bool) {
        self.pending = (self.pending + f64::from(seconds) * TICKS_PER_SECOND).min(4.0);
        while self.pending >= 1.0 {
            self.pending -= 1.0;
            self.previous = self.value;
            self.value = if wither_in_view {
                (self.value + RISE).min(1.0)
            } else {
                (self.value - FALL).max(0.0)
            };
        }
    }

    pub fn value(&self) -> f32 {
        self.previous + (self.value - self.previous) * self.pending as f32
    }
}

pub(crate) fn darkened(color: [f32; 3], darkness: f32) -> [f32; 3] {
    std::array::from_fn(|i| color[i] * (1.0 - darkness) + color[i] * LEFT[i] * darkness)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_darkens_in_a_second_and_clears_in_four() {
        let mut dark = BossDarkness::default();
        for _ in 0..21 {
            dark.advance(0.05, true);
        }
        assert!(dark.value() > 0.95);
        for _ in 0..82 {
            dark.advance(0.05, false);
        }
        assert_eq!(dark.value(), 0.0);
    }
}
