const TICK_SECONDS: f64 = 0.05;
const MAX_CATCH_UP_TICKS: u32 = 5;
const LOW_HEALTH: i32 = 4;
const REGENERATION_CYCLE: u32 = 25;
const BLINK_AFTER_DAMAGE: u32 = 20;
const BLINK_AFTER_HEAL: u32 = 10;
const BLINK_PERIOD: u32 = 3;
const PREVIEW_CYCLE: u32 = 32;
const SEED: u32 = 0x2545_f491;

#[derive(Debug, Clone, Copy, Default)]
pub struct Tick {
    pub health: Option<i32>,
    pub food: Option<i32>,
    pub saturation: f32,
}

#[derive(Debug, Clone)]
pub struct Vitals {
    accumulator: f64,
    tick: u32,
    seed: u32,
    last_health: Option<i32>,
    old_health: i32,
    blink_until: u32,
    food_shake: bool,
    low_health: bool,
}

impl Default for Vitals {
    fn default() -> Self {
        Self {
            accumulator: 0.0,
            tick: 0,
            seed: SEED,
            last_health: None,
            old_health: 0,
            blink_until: 0,
            food_shake: false,
            low_health: false,
        }
    }
}

impl Vitals {
    pub fn advance(&mut self, dt: f32, input: Tick) {
        self.accumulator += f64::from(dt.max(0.0));
        let mut ticks = 0;
        while self.accumulator >= TICK_SECONDS {
            self.accumulator -= TICK_SECONDS;
            ticks += 1;
            if ticks > MAX_CATCH_UP_TICKS {
                self.accumulator = 0.0;
                break;
            }
            self.step(input);
        }
    }

    pub fn step(&mut self, input: Tick) {
        self.tick = self.tick.wrapping_add(1);
        self.seed = next_seed(self.seed);
        match (self.last_health, input.health) {
            (Some(last), Some(health)) if health != last => {
                self.old_health = last;
                self.blink_until = self.tick
                    + if health < last {
                        BLINK_AFTER_DAMAGE
                    } else {
                        BLINK_AFTER_HEAL
                    };
            }
            _ => {}
        }
        self.last_health = input.health;
        self.low_health = input.health.is_some_and(|health| health <= LOW_HEALTH);
        self.food_shake = input.saturation <= 0.0
            && input
                .food
                .is_some_and(|food| self.tick.is_multiple_of(food.max(0) as u32 * 3 + 1));
    }

    pub fn regeneration_index(&self) -> u32 {
        self.tick % REGENERATION_CYCLE
    }

    /// The heart that is lifted by the regeneration wave: the tick counter
    /// modulo the max health plus five, so a 20 health bar cycles every 25 ticks.
    pub fn regeneration_wave(&self, max_health: f32) -> u32 {
        self.tick % ((max_health + 5.0).ceil().max(1.0) as u32)
    }

    pub fn blinking(&self) -> bool {
        self.blink_until > self.tick && ((self.blink_until - self.tick) / BLINK_PERIOD) % 2 == 1
    }

    /// A slow wave between 0.2 and 0.8, for what is only a preview.
    pub fn preview_pulse(&self) -> f32 {
        let ticks = (self.tick % PREVIEW_CYCLE) as f32 + (self.accumulator / TICK_SECONDS) as f32;
        0.5 - 0.3 * (ticks / PREVIEW_CYCLE as f32 * std::f32::consts::TAU).cos()
    }

    pub fn old_health(&self) -> i32 {
        self.old_health
    }

    pub fn heart_offset(&self, index: u32) -> f32 {
        if self.low_health {
            self.noise(index, 2) as f32
        } else {
            0.0
        }
    }

    /// Drowning: once the air is gone each bubble sits one GUI pixel lower on some ticks
    /// (real client: offsets of 0 or 1 px, about 40 % lowered).
    pub fn air_offset(&self, index: u32) -> f32 {
        self.noise(index + 128, 2) as f32
    }

    pub fn food_offset(&self, index: u32) -> f32 {
        if self.food_shake {
            self.noise(index + 64, 3) as f32 - 1.0
        } else {
            0.0
        }
    }

    fn noise(&self, index: u32, bound: u32) -> u32 {
        let mut h = self.seed ^ index.wrapping_mul(0x9e37_79b9);
        h ^= h >> 15;
        h = h.wrapping_mul(0x85eb_ca6b);
        h ^= h >> 13;
        (h >> 8) % bound
    }
}

fn next_seed(mut x: u32) -> u32 {
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick(health: i32, food: i32, saturation: f32) -> Tick {
        Tick {
            health: Some(health),
            food: Some(food),
            saturation,
        }
    }

    #[test]
    fn damage_blinks_for_twenty_ticks_and_healing_for_ten() {
        let mut vitals = Vitals::default();
        vitals.step(tick(20, 20, 5.0));
        assert!(!vitals.blinking());
        vitals.step(tick(14, 20, 5.0));
        assert_eq!(vitals.old_health(), 20);
        let mut flashes = Vec::new();
        for _ in 0..22 {
            flashes.push(vitals.blinking());
            vitals.step(tick(14, 20, 5.0));
        }
        assert_eq!(flashes.iter().filter(|&&f| f).count(), 9);
        assert!(!flashes[0]);
        assert!(flashes[3] && flashes[4] && flashes[5]);
        assert!(!flashes[6]);
        assert!(!vitals.blinking());
        vitals.step(tick(18, 20, 5.0));
        assert_eq!(vitals.old_health(), 14);
        assert_eq!(vitals.blink_until - vitals.tick, BLINK_AFTER_HEAL);
    }

    #[test]
    fn the_regeneration_wave_period_follows_the_max_health() {
        let mut vitals = Vitals::default();
        for _ in 0..24 {
            vitals.step(tick(20, 20, 5.0));
        }
        assert_eq!(vitals.regeneration_wave(20.0), 24);
        vitals.step(tick(20, 20, 5.0));
        assert_eq!(vitals.regeneration_wave(20.0), 0);
        assert_eq!(vitals.regeneration_wave(40.0), 25);
    }

    #[test]
    fn low_health_shakes_hearts_by_zero_or_one_pixel() {
        let mut vitals = Vitals::default();
        vitals.step(tick(8, 20, 5.0));
        assert!((0..20).all(|i| vitals.heart_offset(i) == 0.0));
        vitals.step(tick(4, 20, 5.0));
        let offsets: Vec<f32> = (0..20).map(|i| vitals.heart_offset(i)).collect();
        assert!(offsets.iter().all(|&o| o == 0.0 || o == 1.0));
        assert!(offsets.contains(&0.0) && offsets.contains(&1.0));
    }

    #[test]
    fn shake_is_deterministic() {
        let mut a = Vitals::default();
        let mut b = Vitals::default();
        for _ in 0..30 {
            a.step(tick(2, 3, 0.0));
            b.step(tick(2, 3, 0.0));
            assert_eq!(a.heart_offset(4), b.heart_offset(4));
            assert_eq!(a.food_offset(4), b.food_offset(4));
        }
    }

    #[test]
    fn hunger_shakes_only_without_saturation_on_every_third_tick_of_food() {
        let mut vitals = Vitals::default();
        let mut shaking = Vec::new();
        for _ in 0..20 {
            vitals.step(tick(20, 2, 0.0));
            shaking.push((0..10).any(|i| vitals.food_offset(i) != 0.0));
        }
        assert!(shaking.iter().any(|&s| s));
        assert!(shaking.iter().filter(|&&s| s).count() <= 4);
        let mut calm = Vitals::default();
        for _ in 0..20 {
            calm.step(tick(20, 2, 1.0));
            assert!((0..10).all(|i| calm.food_offset(i) == 0.0));
        }
        let mut offsets = Vec::new();
        for _ in 0..40 {
            vitals.step(tick(20, 2, 0.0));
            offsets.extend((0..10).map(|i| vitals.food_offset(i)));
        }
        assert!(offsets.iter().all(|&o| (-1.0..=1.0).contains(&o)));
    }

    #[test]
    fn regeneration_index_cycles_every_twenty_five_ticks() {
        let mut vitals = Vitals::default();
        for _ in 0..24 {
            vitals.step(tick(20, 20, 5.0));
        }
        assert_eq!(vitals.regeneration_index(), 24);
        vitals.step(tick(20, 20, 5.0));
        assert_eq!(vitals.regeneration_index(), 0);
    }

    #[test]
    fn frames_advance_at_twenty_hertz() {
        let mut vitals = Vitals::default();
        let input = tick(20, 20, 5.0);
        for _ in 0..60 {
            vitals.advance(0.016, input);
        }
        assert_eq!(vitals.tick, 19);
        vitals.advance(5.0, input);
        assert_eq!(vitals.tick, 24);
    }
}
