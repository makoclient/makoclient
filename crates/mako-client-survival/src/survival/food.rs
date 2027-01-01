use mako_world::Effect;

use super::effects::{HUNGER, ITEM_GOLDEN_APPLE, NAUSEA, POISON};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Meal {
    pub food: i32,
    pub saturation: f32,
}

const ITEM_BOWL: u16 = 281;
const ITEM_RAW_FISH: u16 = 349;
const ITEM_COOKED_FISH: u16 = 350;
const SALMON: i16 = 1;
const CLOWNFISH: i16 = 2;
const PUFFERFISH: i16 = 3;

const fn meal(food: i32, saturation: f32) -> Option<Meal> {
    Some(Meal { food, saturation })
}

pub fn meal_of(item: u16, damage: i16) -> Option<Meal> {
    match item {
        ITEM_RAW_FISH if matches!(damage, CLOWNFISH | PUFFERFISH) => meal(1, 0.2),
        ITEM_COOKED_FISH if damage == SALMON => meal(6, 9.6),
        260 => meal(4, 2.4),
        282 => meal(6, 7.2),
        297 => meal(5, 6.0),
        319 | 363 => meal(3, 1.8),
        320 | 364 => meal(8, 12.8),
        322 => meal(4, 9.6),
        ITEM_RAW_FISH => meal(2, 0.4),
        ITEM_COOKED_FISH => meal(5, 6.0),
        357 => meal(2, 0.4),
        360 => meal(2, 1.2),
        365 | 394 => meal(2, 1.2),
        366 => meal(6, 7.2),
        367 => meal(4, 0.8),
        375 => meal(2, 3.2),
        391 => meal(3, 3.6),
        392 => meal(1, 0.6),
        393 => meal(5, 6.0),
        396 => meal(6, 14.4),
        400 => meal(8, 4.8),
        411 => meal(3, 1.8),
        412 => meal(5, 6.0),
        413 => meal(10, 12.0),
        423 => meal(2, 1.2),
        424 => meal(6, 9.6),
        _ => None,
    }
}

/// Eaten also with a full food bar.
pub fn always_edible(item: u16) -> bool {
    item == ITEM_GOLDEN_APPLE
}

pub fn leftover_of(item: u16) -> Option<u16> {
    matches!(item, 282 | 413).then_some(ITEM_BOWL)
}

pub fn side_effects(item: u16, damage: i16) -> Option<(f64, Vec<Effect>)> {
    let effect = |id, amplifier, seconds: i32| Effect {
        id,
        amplifier,
        duration: seconds * 20,
    };
    match item {
        ITEM_RAW_FISH if damage == PUFFERFISH => Some((
            1.0,
            vec![
                effect(HUNGER, 2, 15),
                effect(POISON, 3, 60),
                effect(NAUSEA, 1, 15),
            ],
        )),
        365 => Some((0.3, vec![effect(HUNGER, 0, 30)])),
        367 => Some((0.8, vec![effect(HUNGER, 0, 30)])),
        375 => Some((1.0, vec![effect(POISON, 0, 5)])),
        394 => Some((0.6, vec![effect(POISON, 0, 5)])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fish_kinds_and_side_effects_match_the_wiki_values() {
        assert_eq!(meal_of(349, 1), meal(2, 0.4));
        assert_eq!(meal_of(349, 2), meal(1, 0.2));
        assert_eq!(meal_of(349, 3), meal(1, 0.2));
        assert_eq!(meal_of(350, 1), meal(6, 9.6));
        assert_eq!(side_effects(349, 0), None);
        assert_eq!(side_effects(349, 3).unwrap().1.len(), 3);
        assert_eq!(side_effects(367, 0).unwrap().0, 0.8);
        assert_eq!(side_effects(365, 0).unwrap().0, 0.3);
        assert_eq!(side_effects(364, 0), None);
        assert_eq!(leftover_of(282), Some(281));
        assert_eq!(leftover_of(364), None);
    }

    #[test]
    fn common_foods_match_the_wiki_values() {
        assert_eq!(meal_of(260, 0), meal(4, 2.4));
        assert_eq!(meal_of(297, 0), meal(5, 6.0));
        assert_eq!(meal_of(364, 0), meal(8, 12.8));
        assert_eq!(meal_of(322, 0), meal(4, 9.6));
        assert_eq!(meal_of(392, 0), meal(1, 0.6));
        assert_eq!(meal_of(1, 0), None);
        assert_eq!(meal_of(276, 0), None);
    }

    #[test]
    fn every_edible_item_the_clicker_can_start_eating_has_a_meal() {
        for item in [
            260u16, 282, 297, 319, 320, 322, 349, 350, 357, 360, 363, 364, 365, 366, 367, 375, 391,
            392, 393, 394, 396, 400, 411, 412, 413, 423, 424,
        ] {
            assert!(meal_of(item, 0).is_some(), "item {item}");
        }
    }
}
