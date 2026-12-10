use mako_world_v774::BlockRegistry;

use super::save::SavedVitalsV774;

pub const MAX_HEALTH: f32 = 20.0;
pub const MAX_FOOD: i32 = 20;
pub const DEFAULT_SATURATION: f32 = 5.0;

const REGEN_TICKS: i64 = 80;
const BOOST_TICKS: i64 = 10;
const EXHAUSTION_CAP: f32 = 4.0;
const REGEN_EXHAUSTION: f32 = 6.0;
const SPRINT_EXHAUSTION_PER_METER: f32 = 0.1;
const BREAK_EXHAUSTION: f32 = 0.005;
const SAFE_FALL_DISTANCE: f32 = 3.0;
const STARVATION_FLOOR_NORMAL: f32 = 1.0;
const SPRINT_MIN_PER_PACKET: f64 = 0.24;

const FALL_RESET_BLOCKS: &[&str] = &[
    "minecraft:water",
    "minecraft:cobweb",
    "minecraft:powder_snow",
    "minecraft:ladder",
    "minecraft:vine",
    "minecraft:twisting_vines",
    "minecraft:weeping_vines",
    "minecraft:scaffolding",
];

pub fn fall_reset_states(registry: &BlockRegistry) -> Vec<u32> {
    let mut out = Vec::new();
    for id in 0..registry.state_count() as u32 {
        if let Some(name) = registry.block_name(id)
            && FALL_RESET_BLOCKS.contains(&name)
        {
            out.push(id);
        }
    }
    out.sort_unstable();
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VitalsChange {
    pub vitals_changed: bool,
    pub damaged: bool,
    pub died: bool,
}

impl VitalsChange {
    pub const NONE: Self = Self {
        vitals_changed: false,
        damaged: false,
        died: false,
    };
}

impl std::ops::BitOrAssign for VitalsChange {
    fn bitor_assign(&mut self, other: Self) {
        self.vitals_changed |= other.vitals_changed;
        self.damaged |= other.damaged;
        self.died |= other.died;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vitals {
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
    pub exhaustion: f32,
    pub food_timer: i64,
    pub fall_distance: f32,
    pub dead: bool,
}

impl Vitals {
    pub fn new() -> Self {
        Self {
            health: MAX_HEALTH,
            food: MAX_FOOD,
            saturation: DEFAULT_SATURATION,
            exhaustion: 0.0,
            food_timer: 0,
            fall_distance: 0.0,
            dead: false,
        }
    }

    pub fn from_saved(saved: &SavedVitalsV774, dead: bool) -> Self {
        Self {
            health: saved.health,
            food: saved.food as i32,
            saturation: saved.saturation,
            exhaustion: saved.exhaustion,
            food_timer: saved.food_timer,
            fall_distance: saved.fall_distance,
            dead,
        }
    }

    pub fn to_saved(&self) -> SavedVitalsV774 {
        SavedVitalsV774 {
            health: self.health,
            food: i64::from(self.food),
            saturation: self.saturation,
            exhaustion: self.exhaustion,
            food_timer: self.food_timer,
            fall_distance: self.fall_distance,
        }
    }

    pub fn respawn(&mut self) {
        *self = Self::new();
    }

    pub fn reset_fall(&mut self) {
        self.fall_distance = 0.0;
    }

    pub fn broke_block(&mut self) {
        self.add_exhaustion(BREAK_EXHAUSTION);
    }

    fn add_exhaustion(&mut self, amount: f32) {
        self.exhaustion += amount;
    }

    pub(super) fn damage(&mut self, amount: f32) -> VitalsChange {
        if self.dead || amount <= 0.0 {
            return VitalsChange::NONE;
        }
        self.health = (self.health - amount).max(0.0);
        if self.health == 0.0 {
            self.dead = true;
            VitalsChange {
                vitals_changed: true,
                damaged: true,
                died: true,
            }
        } else {
            VitalsChange {
                vitals_changed: true,
                damaged: true,
                died: false,
            }
        }
    }

    pub fn tick(&mut self) -> VitalsChange {
        let mut change = VitalsChange::NONE;
        if self.dead {
            return change;
        }
        if self.exhaustion >= EXHAUSTION_CAP {
            self.exhaustion -= EXHAUSTION_CAP;
            if self.saturation > 0.0 {
                self.saturation = (self.saturation - 1.0).max(0.0);
            } else if self.food > 0 {
                self.food -= 1;
            }
            change.vitals_changed = true;
        }
        if self.food >= 18 || self.food == 0 {
            self.food_timer += 1;
            if self.food == MAX_FOOD && self.food_timer >= BOOST_TICKS {
                self.food_timer = 0;
                if self.health < MAX_HEALTH && self.saturation > 0.0 {
                    let heal = (self.saturation / 6.0).min(1.0);
                    self.health = (self.health + heal).min(MAX_HEALTH);
                    change.vitals_changed = true;
                }
            } else if self.food_timer >= REGEN_TICKS {
                self.food_timer = 0;
                if self.food == 0 {
                    if self.health > STARVATION_FLOOR_NORMAL {
                        change |= self.damage(1.0);
                    }
                } else if self.health < MAX_HEALTH {
                    self.health = (self.health + 1.0).min(MAX_HEALTH);
                    self.add_exhaustion(REGEN_EXHAUSTION);
                    change.vitals_changed = true;
                }
            }
        }
        change
    }

    pub fn on_move(
        &mut self,
        from: [f64; 3],
        to: [f64; 3],
        on_ground: bool,
        resets_fall: bool,
    ) -> VitalsChange {
        let mut change = VitalsChange::NONE;
        if self.dead {
            return change;
        }
        if resets_fall {
            self.fall_distance = 0.0;
        } else {
            let dy = to[1] - from[1];
            if !on_ground && dy < 0.0 {
                self.fall_distance += (-dy) as f32;
            }
        }
        if on_ground && self.fall_distance > 0.0 {
            let damage = (self.fall_distance - SAFE_FALL_DISTANCE).floor().max(0.0);
            self.fall_distance = 0.0;
            if damage > 0.0 {
                change |= self.damage(damage);
            }
        }
        if on_ground {
            let dx = to[0] - from[0];
            let dz = to[2] - from[2];
            let horizontal = (dx * dx + dz * dz).sqrt();
            if horizontal >= SPRINT_MIN_PER_PACKET {
                self.add_exhaustion((horizontal as f32) * SPRINT_EXHAUSTION_PER_METER);
            }
        }
        change
    }
}

impl Default for Vitals {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hurt(health: f32, food: i32, saturation: f32) -> Vitals {
        Vitals {
            health,
            food,
            saturation,
            ..Vitals::new()
        }
    }

    #[test]
    fn a_new_player_is_full() {
        let mut v = Vitals::new();
        assert_eq!(v.health, 20.0);
        assert_eq!(v.food, 20);
        assert_eq!(v.saturation, 5.0);
        assert!(!v.dead);
        assert_eq!(v.tick(), VitalsChange::NONE);
    }

    #[test]
    fn full_hunger_boosts_health_every_half_second() {
        let mut v = hurt(10.0, 20, 5.0);
        for _ in 0..9 {
            assert_eq!(v.tick(), VitalsChange::NONE);
        }
        let change = v.tick();
        assert!(change.vitals_changed);
        assert!(!change.damaged);
        assert!((v.health - (10.0 + 5.0 / 6.0)).abs() < 1.0e-6);
        assert_eq!(v.food_timer, 0);
        let mut v = hurt(19.5, 20, 5.0);
        for _ in 0..10 {
            v.tick();
        }
        assert!((v.health - 20.0).abs() < 1.0e-6, "healing caps at 20");
    }

    #[test]
    fn hunger_at_eighteen_regenerates_every_four_seconds() {
        let mut v = hurt(10.0, 18, 0.0);
        for _ in 0..79 {
            assert!(!v.tick().vitals_changed);
        }
        assert!(v.tick().vitals_changed);
        assert_eq!(v.health, 11.0);
        assert!((v.exhaustion - 6.0).abs() < 1.0e-6);
        for _ in 0..80 {
            v.tick();
        }
        assert_eq!(v.food, 17, "regeneration costs six exhaustion");
        assert_eq!(v.health, 11.0);
    }

    #[test]
    fn seventeen_hunger_does_not_regenerate() {
        let mut v = hurt(10.0, 17, 5.0);
        for _ in 0..400 {
            assert_eq!(v.tick(), VitalsChange::NONE);
        }
        assert_eq!(v.health, 10.0);
    }

    #[test]
    fn regeneration_exhaustion_drains_saturation_then_food() {
        let mut v = hurt(10.0, 18, 0.5);
        v.tick();
        for _ in 0..79 {
            v.tick();
        }
        assert_eq!(v.health, 11.0);
        let change = v.tick();
        assert!(change.vitals_changed);
        assert_eq!(v.saturation, 0.0);
        assert_eq!(v.food, 18);
        let mut v = hurt(10.0, 18, 0.0);
        v.tick();
        for _ in 0..79 {
            v.tick();
        }
        v.tick();
        assert_eq!(v.food, 17);
    }

    #[test]
    fn starvation_stops_at_one_heart_on_normal() {
        let mut v = hurt(3.0, 0, 0.0);
        for _ in 0..79 {
            assert!(!v.tick().damaged);
        }
        let change = v.tick();
        assert!(change.damaged);
        assert!(!change.died);
        assert_eq!(v.health, 2.0);
        for _ in 0..79 {
            v.tick();
        }
        v.tick();
        assert_eq!(v.health, 1.0);
        for _ in 0..800 {
            assert!(!v.tick().damaged);
        }
        assert_eq!(v.health, 1.0);
        assert!(!v.dead);
    }

    #[test]
    fn short_falls_are_free_and_long_falls_cost_hearts() {
        let mut v = Vitals::new();
        let mut y = 0.0;
        for _ in 0..3 {
            let from = [0.0, y, 0.0];
            y -= 1.0;
            assert_eq!(
                v.on_move(from, [0.0, y, 0.0], false, false),
                VitalsChange::NONE
            );
        }
        assert_eq!(
            v.on_move([0.0, y, 0.0], [0.0, y, 0.0], true, false),
            VitalsChange::NONE
        );
        assert_eq!(v.health, 20.0);

        let mut v = Vitals::new();
        let mut y = 10.0;
        while y > 0.0 {
            let from = [0.0, y, 0.0];
            y -= 0.5;
            v.on_move(from, [0.0, y, 0.0], false, false);
        }
        let change = v.on_move([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], true, false);
        assert!(change.damaged);
        assert_eq!(v.health, 13.0, "ten blocks cost seven hearts of damage");
        assert_eq!(v.fall_distance, 0.0);
    }

    #[test]
    fn fall_damage_rounds_down() {
        for (blocks, expected) in [(3.0f64, 20.0f32), (4.0, 19.0), (7.9, 16.0), (8.0, 15.0)] {
            let mut v = Vitals::new();
            let mut y = blocks;
            while y > 0.0 {
                let from = [0.0, y, 0.0];
                y -= 1.0f64.min(y);
                v.on_move(from, [0.0, y, 0.0], false, false);
            }
            v.on_move([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], true, false);
            assert_eq!(v.health, expected, "fall of {blocks} blocks");
        }
    }

    #[test]
    fn water_resets_the_fall() {
        let mut v = Vitals::new();
        let mut y = 30.0;
        while y > 1.0 {
            let from = [0.0, y, 0.0];
            y -= 1.0;
            v.on_move(from, [0.0, y, 0.0], false, false);
        }
        let change = v.on_move([0.0, 1.0, 0.0], [0.0, 0.5, 0.0], false, true);
        assert_eq!(change, VitalsChange::NONE);
        let change = v.on_move([0.0, 0.5, 0.0], [0.0, 0.5, 0.0], true, true);
        assert_eq!(change, VitalsChange::NONE);
        assert_eq!(v.health, 20.0);
    }

    #[test]
    fn rising_does_not_count_as_falling() {
        let mut v = Vitals::new();
        let change = v.on_move([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], false, false);
        assert_eq!(change, VitalsChange::NONE);
        assert_eq!(v.fall_distance, 0.0);
        v.on_move([0.0, 1.0, 0.0], [0.0, 0.6, 0.0], false, false);
        let change = v.on_move([0.0, 0.6, 0.0], [0.0, 0.6, 0.0], true, false);
        assert_eq!(change, VitalsChange::NONE);
        assert_eq!(v.health, 20.0);
    }

    #[test]
    fn fatal_falls_kill() {
        let mut v = Vitals::new();
        let mut y = 30.0;
        while y > 0.0 {
            let from = [0.0, y, 0.0];
            y -= 1.5;
            v.on_move(from, [0.0, y, 0.0], false, false);
        }
        let change = v.on_move([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], true, false);
        assert!(change.died);
        assert!(v.dead);
        assert_eq!(v.health, 0.0);
        assert_eq!(v.tick(), VitalsChange::NONE);
        assert_eq!(
            v.on_move([0.0, 0.0, 0.0], [0.0, -5.0, 0.0], false, false),
            VitalsChange::NONE
        );
    }

    #[test]
    fn respawn_restores_full_vitals() {
        let mut v = hurt(0.0, 0, 0.0);
        v.dead = true;
        v.fall_distance = 12.0;
        v.respawn();
        assert_eq!(v, Vitals::new());
    }

    #[test]
    fn sprinting_drains_exhaustion_but_walking_does_not() {
        let mut v = Vitals::new();
        for _ in 0..200 {
            v.on_move([0.0, 0.0, 0.0], [0.0, 0.0, 0.28], true, false);
            v.on_move([0.0, 0.0, 0.28], [0.0, 0.0, 0.0], true, false);
        }
        assert!(v.exhaustion > 10.0);
        assert_eq!(v.food, 20);
        for _ in 0..3 {
            v.tick();
        }
        assert!(v.saturation < 5.0);
        let mut v = Vitals::new();
        for _ in 0..500 {
            v.on_move([0.0, 0.0, 0.0], [0.0, 0.0, 0.2], true, false);
            v.on_move([0.0, 0.0, 0.2], [0.0, 0.0, 0.0], true, false);
        }
        assert_eq!(v.exhaustion, 0.0, "walking does not exhaust");
    }

    #[test]
    fn breaking_blocks_exhausts() {
        let mut v = Vitals::new();
        for _ in 0..810 {
            v.broke_block();
        }
        assert!(v.exhaustion >= 4.0);
        v.tick();
        assert_eq!(v.saturation, 4.0);
        assert!(v.exhaustion < 4.0);
        v.tick();
        assert_eq!(v.saturation, 4.0);
    }

    #[test]
    fn saved_vitals_round_trip() {
        let mut v = Vitals::new();
        v.on_move([0.0, 10.0, 0.0], [0.0, 9.0, 0.0], false, false);
        let saved = v.to_saved();
        let loaded = Vitals::from_saved(&saved, false);
        assert_eq!(loaded, v);
        let dead = Vitals::from_saved(&saved, true);
        assert!(dead.dead);
    }
}
