//! Lightning of the 1.8.9 client: a bolt shows for some ticks, some of them again with another shape.

use mako_physics::JavaRandom;

const FLASH_TICKS: i32 = 2;

#[derive(Debug, Clone, Copy)]
struct Strike {
    at: [f64; 3],
    seed: i64,
    ticks: i32,
    again: i32,
}

#[derive(Debug)]
pub struct Lightning {
    random: JavaRandom,
    strikes: Vec<Strike>,
    flash: i32,
}

impl Default for Lightning {
    fn default() -> Self {
        Self {
            random: JavaRandom::new(0),
            strikes: Vec::new(),
            flash: 0,
        }
    }
}

impl Lightning {
    pub fn clear(&mut self) {
        self.strikes.clear();
        self.flash = 0;
    }

    pub fn strike(&mut self, at: [f64; 3]) {
        let random = &mut self.random;
        self.strikes.push(Strike {
            at,
            seed: random.next_long(),
            ticks: 2,
            again: random.next_int(3) + 1,
        });
    }

    pub fn tick(&mut self) {
        self.flash = (self.flash - 1).max(0);
        let (random, flash) = (&mut self.random, &mut self.flash);
        self.strikes.retain_mut(|strike| {
            strike.ticks -= 1;
            if strike.ticks < 0 {
                if strike.again == 0 {
                    return false;
                }
                if strike.ticks < -random.next_int(10) {
                    strike.again -= 1;
                    strike.ticks = 1;
                    strike.seed = random.next_long();
                }
            }
            if strike.ticks >= 0 {
                *flash = FLASH_TICKS;
            }
            true
        });
    }

    /// How much the sky lights up, `partial` into a tick.
    pub fn flash(&self, partial: f32) -> f32 {
        (self.flash as f32 - partial).clamp(0.0, 1.0)
    }

    /// Where bolts are and the seeds of their shapes.
    pub fn bolts(&self) -> impl Iterator<Item = ([f64; 3], i64)> {
        self.strikes.iter().map(|strike| (strike.at, strike.seed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strike_lights_up_the_sky_and_ends() {
        let mut lightning = Lightning::default();
        assert_eq!(lightning.flash(0.0), 0.0);
        lightning.strike([0.0; 3]);
        lightning.tick();
        assert_eq!((lightning.flash(0.0), lightning.bolts().count()), (1.0, 1));
        for _ in 0..60 {
            lightning.tick();
        }
        assert_eq!((lightning.flash(0.0), lightning.bolts().count()), (0.0, 0));
    }
}
