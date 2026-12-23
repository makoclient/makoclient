//! How the mob in a spawner turns: faster the sooner the next ones appear.

const FIRST_DELAY: i32 = 20;
/// The client's guess of the delay after a spawn.
pub const RESTART_DELAY: i32 = 200;
const FULL_TURN: f64 = 360.0;
/// The client turns by tenfold of its angle.
const ANGLE_SCALE: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnerSpin {
    pub delay: i32,
    before: f64,
    now: f64,
}

impl Default for SpawnerSpin {
    fn default() -> Self {
        Self {
            delay: FIRST_DELAY,
            before: 0.0,
            now: 0.0,
        }
    }
}

impl SpawnerSpin {
    pub fn tick(&mut self) {
        self.delay = (self.delay - 1).max(0);
        self.before = self.now;
        self.now = (self.now + f64::from(1000.0 / (self.delay as f32 + 200.0))) % FULL_TURN;
    }

    /// Of a spawner that has been near a player for that long and has not spawned anything.
    pub fn after(ticks: u32) -> Self {
        let mut spin = Self::default();
        let whole = FULL_TURN as u32 / 5;
        let ticks = if ticks > 2 * whole {
            whole + ticks % whole
        } else {
            ticks
        };
        for _ in 0..ticks {
            spin.tick();
        }
        spin
    }

    /// In degrees. Like the client's, it jumps back for a tick after a full turn.
    pub fn degrees(&self, partial: f32) -> f32 {
        let angle = self.before + (self.now - self.before) * f64::from(partial);
        angle as f32 * ANGLE_SCALE as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_turns_faster_until_the_next_spawn() {
        let mut spin = SpawnerSpin::default();
        spin.tick();
        let first = spin.degrees(1.0);
        for _ in 0..FIRST_DELAY {
            spin.tick();
        }
        let last = spin.degrees(1.0) - spin.degrees(0.0);
        assert!((first - 10_000.0 / 219.0).abs() < 1e-3);
        assert!((last - 50.0).abs() < 1e-2);
    }

    #[test]
    fn long_waits_are_shortened_to_the_same_angle() {
        let mut slow = SpawnerSpin::default();
        for _ in 0..1000 {
            slow.tick();
        }
        let gap = slow.degrees(1.0) - SpawnerSpin::after(1000).degrees(1.0);
        assert!(gap.abs() < 1e-2, "{gap}");
    }
}
