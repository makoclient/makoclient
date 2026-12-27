use mako_physics::{
    Aabb, Attribute, Modifier, OP_MULTIPLY, SLOWNESS_POTION_UUID, SPEED_POTION_UUID,
};
use mako_world::{Effect, Effects};

pub const SPEED: u8 = 1;
pub const SLOWNESS: u8 = 2;
pub const STRENGTH: u8 = 5;
pub const JUMP_BOOST: u8 = 8;
pub const REGENERATION: u8 = 10;
pub const RESISTANCE: u8 = 11;
pub const FIRE_RESISTANCE: u8 = 12;
pub const WATER_BREATHING: u8 = 13;
pub const NAUSEA: u8 = 9;
pub const HUNGER: u8 = 17;
pub const SATURATION: u8 = 23;
pub const INVISIBILITY: u8 = 14;
pub const NIGHT_VISION: u8 = 16;
pub const WEAKNESS: u8 = 18;
pub const POISON: u8 = 19;
pub const WITHER: u8 = 20;
pub const ABSORPTION: u8 = 22;

pub const ITEM_POTION: u16 = 373;
pub const ITEM_MILK: u16 = 335;
pub const ITEM_GOLDEN_APPLE: u16 = 322;

const SPLASH_FLAG: i16 = 0x4000;
const LEVEL_TWO_FLAG: i16 = 0x20;
const EXTENDED_FLAG: i16 = 0x40;
const KIND_MASK: i16 = 0x0f;
const SPLASH_SHARE: f64 = 0.75;
pub const SPLASH_RADIUS: f64 = 4.0;
const SHORTEST_SPLASH: i32 = 20;

const SPEED_PER_LEVEL: f64 = 0.20000000298023224;
const SLOWNESS_PER_LEVEL: f64 = -0.15000000596046448;
const STRENGTH_PER_LEVEL: f32 = 1.3;
const WEAKNESS_PER_LEVEL: f32 = 0.5;
const ABSORPTION_PER_LEVEL: f32 = 4.0;
const HEAL_BASE: i32 = 4;
const HARM_BASE: i32 = 6;
const REGENERATION_INTERVAL: i32 = 50;
const POISON_INTERVAL: i32 = 25;
const WITHER_INTERVAL: i32 = 40;

const SECONDS: i32 = 20;
const MINUTES: i32 = 60 * SECONDS;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Dose {
    Lasting(Effect),
    Heal(f32),
    Harm(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Brew {
    Lasting {
        effect: u8,
        ticks: i32,
        levels: bool,
    },
    Heal,
    Harm,
}

fn brew(kind: i16) -> Option<Brew> {
    let lasting = |effect, ticks, levels| {
        Some(Brew::Lasting {
            effect,
            ticks,
            levels,
        })
    };
    match kind {
        1 => lasting(REGENERATION, 45 * SECONDS, true),
        2 => lasting(SPEED, 3 * MINUTES, true),
        3 => lasting(FIRE_RESISTANCE, 3 * MINUTES, false),
        4 => lasting(POISON, 45 * SECONDS, true),
        5 => Some(Brew::Heal),
        6 => lasting(NIGHT_VISION, 3 * MINUTES, false),
        8 => lasting(WEAKNESS, 90 * SECONDS, false),
        9 => lasting(STRENGTH, 3 * MINUTES, true),
        10 => lasting(SLOWNESS, 90 * SECONDS, false),
        11 => lasting(JUMP_BOOST, 3 * MINUTES, true),
        12 => Some(Brew::Harm),
        13 => lasting(WATER_BREATHING, 3 * MINUTES, false),
        14 => lasting(INVISIBILITY, 3 * MINUTES, false),
        _ => None,
    }
}

pub fn is_splash(damage: i16) -> bool {
    damage & SPLASH_FLAG != 0
}

pub fn potion(damage: i16, potency: f64) -> Option<Dose> {
    let potency = potency.clamp(0.0, 1.0);
    let level_two = damage & LEVEL_TWO_FLAG != 0;
    let share = if is_splash(damage) { SPLASH_SHARE } else { 1.0 };
    match brew(damage & KIND_MASK)? {
        Brew::Lasting {
            effect,
            ticks,
            levels,
        } => {
            let upgraded = levels && level_two;
            let mut ticks = ticks;
            if damage & EXTENDED_FLAG != 0 {
                ticks = ticks * 8 / 3;
            }
            if upgraded {
                ticks /= 2;
            }
            let full = f64::from(ticks) * share;
            let ticks = if potency < 1.0 {
                let scaled = (potency * full + 0.5) as i32;
                if scaled <= SHORTEST_SPLASH {
                    return None;
                }
                scaled
            } else {
                full as i32
            };
            Some(Dose::Lasting(Effect {
                id: effect,
                amplifier: i8::from(upgraded),
                duration: ticks,
            }))
        }
        Brew::Heal => instant(HEAL_BASE, level_two, potency).map(Dose::Heal),
        Brew::Harm => instant(HARM_BASE, level_two, potency).map(Dose::Harm),
    }
}

fn instant(base: i32, level_two: bool, potency: f64) -> Option<f32> {
    let amount = (potency * f64::from(base << u8::from(level_two)) + 0.5) as i32;
    (amount > 0).then_some(amount as f32)
}

pub fn golden_apple(damage: i16) -> Vec<Effect> {
    let effect = |id, amplifier, duration| Effect {
        id,
        amplifier,
        duration,
    };
    if damage == 0 {
        vec![
            effect(REGENERATION, 1, 5 * SECONDS),
            effect(ABSORPTION, 0, 2 * MINUTES),
        ]
    } else {
        vec![
            effect(REGENERATION, 4, 30 * SECONDS),
            effect(ABSORPTION, 0, 2 * MINUTES),
            effect(RESISTANCE, 0, 5 * MINUTES),
            effect(FIRE_RESISTANCE, 0, 5 * MINUTES),
        ]
    }
}

pub fn splash_potency(body: &Aabb, at: [f64; 3]) -> Option<f64> {
    let nearest = [
        at[0].clamp(body.min_x, body.max_x),
        at[1].clamp(body.min_y, body.max_y),
        at[2].clamp(body.min_z, body.max_z),
    ];
    let distance = (0..3)
        .map(|axis| (at[axis] - nearest[axis]).powi(2))
        .sum::<f64>()
        .sqrt();
    (distance < SPLASH_RADIUS).then_some(1.0 - distance / SPLASH_RADIUS)
}

fn levels(effect: Effect) -> i32 {
    i32::from(effect.amplifier).max(0) + 1
}

pub fn absorption_of(effect: Option<Effect>) -> f32 {
    effect
        .filter(|effect| effect.id == ABSORPTION)
        .map_or(0.0, |effect| ABSORPTION_PER_LEVEL * levels(effect) as f32)
}

fn pulses(effect: Effect, interval: i32, ticks_before: i32) -> bool {
    let shift = u32::try_from(effect.amplifier.max(0)).unwrap_or(0).min(31);
    let every = interval >> shift;
    every <= 0 || ticks_before % every == 0
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pulse {
    pub heal: f32,
    pub poison: f32,
    pub wither: f32,
    pub exhaustion: f32,
    pub food: i32,
}

const HUNGER_EXHAUSTION: f32 = 0.025;

pub fn pulse(effects: &Effects) -> Pulse {
    let mut out = Pulse::default();
    for effect in effects.iter() {
        let ticks_before = effect.duration + 1;
        let due = |interval| pulses(*effect, interval, ticks_before);
        match effect.id {
            REGENERATION if due(REGENERATION_INTERVAL) => out.heal += 1.0,
            POISON if due(POISON_INTERVAL) => out.poison += 1.0,
            WITHER if due(WITHER_INTERVAL) => out.wither += 1.0,
            HUNGER => out.exhaustion += HUNGER_EXHAUSTION * levels(*effect) as f32,
            SATURATION => out.food += levels(*effect),
            _ => {}
        }
    }
    out
}

pub fn expired(effects: &Effects) -> Vec<Effect> {
    effects
        .iter()
        .filter(|effect| effect.duration <= 0)
        .copied()
        .collect()
}

pub fn resistance_levels(effects: &Effects) -> i32 {
    effects.get(RESISTANCE).map_or(0, levels)
}

pub fn melee_damage(base: f32, effects: &Effects) -> f32 {
    let weakness = effects
        .get(WEAKNESS)
        .map_or(0.0, |effect| WEAKNESS_PER_LEVEL * levels(effect) as f32);
    let strength = effects
        .get(STRENGTH)
        .map_or(0.0, |effect| STRENGTH_PER_LEVEL * levels(effect) as f32);
    ((base - weakness) * (1.0 + strength)).max(0.0)
}

pub fn sync_movement(effects: &Effects, speed: &mut Attribute) {
    let amount = |id, per_level: f64| {
        effects
            .get(id)
            .map(|effect| per_level * f64::from(levels(effect)))
    };
    sync_modifier(speed, SPEED_POTION_UUID, amount(SPEED, SPEED_PER_LEVEL));
    sync_modifier(
        speed,
        SLOWNESS_POTION_UUID,
        amount(SLOWNESS, SLOWNESS_PER_LEVEL),
    );
}

fn sync_modifier(attribute: &mut Attribute, uuid: u128, amount: Option<f64>) {
    let current = attribute.get(uuid).map(|modifier| modifier.amount);
    match amount {
        Some(amount) if current != Some(amount) => attribute.apply(Modifier {
            uuid,
            amount,
            operation: OP_MULTIPLY,
        }),
        None if current.is_some() => attribute.remove(uuid),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lasting(dose: Option<Dose>) -> Effect {
        match dose {
            Some(Dose::Lasting(effect)) => effect,
            other => panic!("not a lasting effect: {other:?}"),
        }
    }

    fn effects(list: &[Effect]) -> Effects {
        let mut effects = Effects::default();
        for effect in list {
            effects.apply(*effect);
        }
        effects
    }

    fn effect(id: u8, amplifier: i8, duration: i32) -> Effect {
        Effect {
            id,
            amplifier,
            duration,
        }
    }

    #[test]
    fn drinkable_potions_follow_the_wiki_durations() {
        assert_eq!(lasting(potion(8193, 1.0)), effect(REGENERATION, 0, 900));
        assert_eq!(lasting(potion(8257, 1.0)), effect(REGENERATION, 0, 2400));
        assert_eq!(lasting(potion(8225, 1.0)), effect(REGENERATION, 1, 450));
        assert_eq!(lasting(potion(8194, 1.0)), effect(SPEED, 0, 3600));
        assert_eq!(lasting(potion(8258, 1.0)), effect(SPEED, 0, 9600));
        assert_eq!(lasting(potion(8226, 1.0)), effect(SPEED, 1, 1800));
        assert_eq!(lasting(potion(8195, 1.0)), effect(FIRE_RESISTANCE, 0, 3600));
        assert_eq!(lasting(potion(8196, 1.0)), effect(POISON, 0, 900));
        assert_eq!(lasting(potion(8198, 1.0)), effect(NIGHT_VISION, 0, 3600));
        assert_eq!(lasting(potion(8200, 1.0)), effect(WEAKNESS, 0, 1800));
        assert_eq!(lasting(potion(8264, 1.0)), effect(WEAKNESS, 0, 4800));
        assert_eq!(lasting(potion(8233, 1.0)), effect(STRENGTH, 1, 1800));
        assert_eq!(lasting(potion(8202, 1.0)), effect(SLOWNESS, 0, 1800));
        assert_eq!(lasting(potion(8203, 1.0)), effect(JUMP_BOOST, 0, 3600));
        assert_eq!(lasting(potion(8205, 1.0)), effect(WATER_BREATHING, 0, 3600));
        assert_eq!(lasting(potion(8270, 1.0)), effect(INVISIBILITY, 0, 9600));
        assert_eq!(lasting(potion(8289, 1.0)), effect(REGENERATION, 1, 1200));
        assert_eq!(lasting(potion(8297, 1.0)), effect(STRENGTH, 1, 4800));
        assert_eq!(potion(16, 1.0), None);
        assert_eq!(potion(0, 1.0), None);
    }

    #[test]
    fn reverted_potions_keep_level_one() {
        assert_eq!(lasting(potion(8238, 1.0)), effect(INVISIBILITY, 0, 3600));
        assert_eq!(lasting(potion(8227, 1.0)), effect(FIRE_RESISTANCE, 0, 3600));
    }

    #[test]
    fn instant_potions_heal_four_and_harm_six_doubling_per_level() {
        assert_eq!(potion(8197, 1.0), Some(Dose::Heal(4.0)));
        assert_eq!(potion(8229, 1.0), Some(Dose::Heal(8.0)));
        assert_eq!(potion(8204, 1.0), Some(Dose::Harm(6.0)));
        assert_eq!(potion(8236, 1.0), Some(Dose::Harm(12.0)));
    }

    #[test]
    fn splash_potions_last_three_quarters_and_fade_with_distance() {
        assert!(is_splash(16385));
        assert!(!is_splash(8193));
        assert_eq!(lasting(potion(16385, 1.0)), effect(REGENERATION, 0, 675));
        assert_eq!(lasting(potion(16386, 0.5)), effect(SPEED, 0, 1350));
        assert_eq!(potion(16385, 0.02), None);
        assert_eq!(potion(16389, 0.5), Some(Dose::Heal(2.0)));
        assert_eq!(potion(16396, 0.25), Some(Dose::Harm(2.0)));
        assert_eq!(potion(16396, 0.0), None);
    }

    #[test]
    fn splash_potency_measures_to_the_nearest_point_of_the_body() {
        let body = Aabb::new(-0.3, 0.0, -0.3, 0.3, 1.8, 0.3);
        assert_eq!(splash_potency(&body, [0.0, 1.0, 0.0]), Some(1.0));
        let near = splash_potency(&body, [2.3, 1.0, 0.0]).unwrap_or(0.0);
        assert!((near - 0.5).abs() < 1e-9, "{near}");
        assert_eq!(splash_potency(&body, [4.4, 1.0, 0.0]), None);
    }

    #[test]
    fn golden_apples_give_the_1_8_effects() {
        assert_eq!(
            golden_apple(0),
            vec![effect(REGENERATION, 1, 100), effect(ABSORPTION, 0, 2400)]
        );
        assert_eq!(
            golden_apple(1),
            vec![
                effect(REGENERATION, 4, 600),
                effect(ABSORPTION, 0, 2400),
                effect(RESISTANCE, 0, 6000),
                effect(FIRE_RESISTANCE, 0, 6000),
            ]
        );
    }

    fn pulses_over(list: &[Effect], ticks: i32, pick: fn(&Pulse) -> f32) -> f32 {
        let mut active = effects(list);
        let mut total = 0.0;
        for _ in 0..ticks {
            active.tick();
            total += pick(&pulse(&active));
        }
        total
    }

    #[test]
    fn regeneration_heals_every_fifty_ticks_halved_per_level() {
        assert_eq!(
            pulses_over(&[effect(REGENERATION, 0, 900)], 900, |p| p.heal),
            18.0
        );
        assert_eq!(
            pulses_over(&[effect(REGENERATION, 1, 100)], 100, |p| p.heal),
            4.0
        );
        assert_eq!(
            pulses_over(&[effect(REGENERATION, 4, 30)], 30, |p| p.heal),
            10.0
        );
        assert_eq!(
            pulses_over(&[effect(REGENERATION, 6, 10)], 10, |p| p.heal),
            10.0
        );
    }

    #[test]
    fn poison_and_wither_tick_at_their_wiki_rates() {
        assert_eq!(
            pulses_over(&[effect(POISON, 0, 900)], 900, |p| p.poison),
            36.0
        );
        assert_eq!(
            pulses_over(&[effect(POISON, 1, 450)], 450, |p| p.poison),
            37.0
        );
        assert_eq!(
            pulses_over(&[effect(WITHER, 0, 200)], 200, |p| p.wither),
            5.0
        );
        assert_eq!(
            pulses_over(&[effect(WITHER, 1, 200)], 200, |p| p.wither),
            10.0
        );
    }

    #[test]
    fn expired_effects_are_the_ones_at_zero() {
        let mut active = effects(&[effect(SPEED, 0, 1), effect(SLOWNESS, 0, 5)]);
        active.tick();
        assert_eq!(expired(&active), vec![effect(SPEED, 0, 0)]);
    }

    #[test]
    fn strength_adds_130_percent_and_weakness_takes_half_a_point_per_level() {
        let none = Effects::default();
        assert_eq!(melee_damage(7.0, &none), 7.0);
        let strong = effects(&[effect(STRENGTH, 0, 10)]);
        assert!((melee_damage(7.0, &strong) - 16.1).abs() < 1e-5);
        let stronger = effects(&[effect(STRENGTH, 1, 10)]);
        assert!((melee_damage(7.0, &stronger) - 25.2).abs() < 1e-5);
        let weak = effects(&[effect(WEAKNESS, 0, 10)]);
        assert_eq!(melee_damage(1.0, &weak), 0.5);
        let weaker = effects(&[effect(WEAKNESS, 2, 10)]);
        assert_eq!(melee_damage(1.0, &weaker), 0.0);
    }

    #[test]
    fn speed_and_slowness_become_movement_modifiers_and_go_away() {
        let mut speed = Attribute::movement_speed();
        let base = speed.value();
        sync_movement(&effects(&[effect(SPEED, 1, 10)]), &mut speed);
        assert_eq!(speed.value(), base * (1.0 + SPEED_PER_LEVEL * 2.0));
        sync_movement(&effects(&[effect(SLOWNESS, 0, 10)]), &mut speed);
        assert!(speed.get(SPEED_POTION_UUID).is_none());
        assert_eq!(speed.value(), base * (1.0 + SLOWNESS_PER_LEVEL));
        sync_movement(&Effects::default(), &mut speed);
        assert_eq!(speed, Attribute::movement_speed());
    }

    #[test]
    fn absorption_is_four_points_per_level_and_resistance_counts_levels() {
        assert_eq!(absorption_of(Some(effect(ABSORPTION, 0, 10))), 4.0);
        assert_eq!(absorption_of(Some(effect(ABSORPTION, 3, 10))), 16.0);
        assert_eq!(absorption_of(Some(effect(SPEED, 3, 10))), 0.0);
        assert_eq!(absorption_of(None), 0.0);
        assert_eq!(resistance_levels(&effects(&[effect(RESISTANCE, 1, 5)])), 2);
        assert_eq!(resistance_levels(&Effects::default()), 0);
    }
}
