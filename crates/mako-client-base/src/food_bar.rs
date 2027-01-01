use mako_render::{Ui, rgba};

const MAX_FOOD: i32 = 20;
const ICONS: u32 = 10;
const ICON_STEP: f32 = 8.0;
const ICON_SIZE: f32 = 9.0;
const LINE_WIDTH: f32 = ICONS as f32 * ICON_STEP + 1.0;
const TRACK: u32 = 0x0000_0000;
const TRACK_ALPHA: f32 = 0.5;
const GOLD: u32 = 0x00ff_c83d;

/// What the Saturation mod adds to the food bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoodBarStyle {
    pub line: bool,
    pub held_food: bool,
}

/// What an item gives when it is eaten.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FoodValue {
    pub food: i32,
    pub saturation: f32,
    pub always_edible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FoodBar {
    food: i32,
    saturation: f32,
    line: bool,
    /// Food and saturation after eating the held food, if it can be eaten now.
    after: Option<(i32, f32)>,
}

impl FoodBar {
    pub fn new(style: FoodBarStyle, food: i32, saturation: f32, held: Option<FoodValue>) -> Self {
        let food = food.clamp(0, MAX_FOOD);
        let saturation = points(saturation);
        let after = held
            .filter(|held| style.held_food && (food < MAX_FOOD || held.always_edible))
            .map(|held| {
                let full = food.saturating_add(held.food.max(0)).min(MAX_FOOD);
                let fed = (saturation + points(held.saturation)).min(full as f32);
                (full, fed.max(saturation))
            });
        Self {
            food,
            saturation,
            line: style.line,
            after,
        }
    }

    /// The food points the icons reach while the held food is shown.
    pub fn food_after(&self) -> Option<i32> {
        self.after
            .map(|(food, _)| food)
            .filter(|food| *food > self.food)
    }

    /// The line sits in the free row between the food icons and the experience bar. `right` is the
    /// right edge of the food bar, `top` the top of its icons.
    pub fn draw_line(&self, ui: &mut Ui, right: f32, top: f32, pulse: f32) {
        if !self.line {
            return;
        }
        let y = top + ICON_SIZE;
        let mut piece = |from: f32, to: f32, color, alpha| {
            if to > from {
                ui.rect(right - to, y, to - from, 1.0, rgba(color, alpha), 0.0);
            }
        };
        let now = length(self.saturation);
        let after = self.after.map_or(now, |(_, fed)| length(fed)).max(now);
        piece(after, LINE_WIDTH, TRACK, TRACK_ALPHA);
        piece(now, after, TRACK, TRACK_ALPHA);
        piece(now, after, GOLD, pulse);
        piece(0.0, now, GOLD, 1.0);
    }
}

fn points(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, MAX_FOOD as f32)
    } else {
        0.0
    }
}

fn length(saturation: f32) -> f32 {
    (saturation / MAX_FOOD as f32 * LINE_WIDTH).round()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: FoodBarStyle = FoodBarStyle {
        line: true,
        held_food: true,
    };
    const STEAK: FoodValue = FoodValue {
        food: 8,
        saturation: 12.8,
        always_edible: false,
    };

    fn rects(bar: &FoodBar) -> usize {
        let mut ui = Ui::new();
        ui.begin(1920, 1080, 2.0);
        bar.draw_line(&mut ui, 500.0, 400.0, 0.5);
        ui.vertex_count() / 4
    }

    #[test]
    fn saturation_never_goes_above_the_food_after_eating() {
        let bar = FoodBar::new(BOTH, 6, 0.0, Some(STEAK));
        assert_eq!(bar.after, Some((14, 12.8)));
        let bar = FoodBar::new(BOTH, 2, 0.0, Some(STEAK));
        assert_eq!(bar.after, Some((10, 10.0)));
        let bar = FoodBar::new(BOTH, 18, 5.0, Some(STEAK));
        assert_eq!(bar.after, Some((20, 17.8)));
    }

    #[test]
    fn a_full_player_sees_only_food_that_can_always_be_eaten() {
        assert_eq!(FoodBar::new(BOTH, 20, 3.0, Some(STEAK)).after, None);
        let apple = FoodValue {
            food: 4,
            saturation: 9.6,
            always_edible: true,
        };
        let bar = FoodBar::new(BOTH, 20, 3.0, Some(apple));
        assert_eq!(bar.after, Some((20, 12.6)));
        assert_eq!(bar.food_after(), None);
    }

    #[test]
    fn each_part_can_be_turned_off() {
        let line = FoodBarStyle {
            held_food: false,
            ..BOTH
        };
        assert_eq!(FoodBar::new(line, 6, 2.0, Some(STEAK)).after, None);
        let held = FoodBarStyle {
            line: false,
            ..BOTH
        };
        let bar = FoodBar::new(held, 6, 2.0, Some(STEAK));
        assert_eq!(bar.food_after(), Some(14));
        assert_eq!(rects(&bar), 0);
    }

    #[test]
    fn the_line_has_a_track_and_grows_with_the_held_food() {
        assert_eq!(rects(&FoodBar::new(BOTH, 20, 0.0, None)), 1);
        assert_eq!(rects(&FoodBar::new(BOTH, 20, 20.0, None)), 1);
        assert_eq!(rects(&FoodBar::new(BOTH, 20, 10.0, None)), 2);
        assert_eq!(rects(&FoodBar::new(BOTH, 10, 4.0, Some(STEAK))), 4);
    }

    #[test]
    fn broken_numbers_from_a_server_draw_an_empty_line() {
        for value in [f32::NAN, f32::INFINITY, -4.0] {
            let bar = FoodBar::new(BOTH, i32::MIN, value, None);
            assert_eq!((bar.food, bar.saturation), (0, 0.0));
        }
        let odd = FoodValue {
            food: i32::MAX,
            saturation: f32::NAN,
            always_edible: false,
        };
        let bar = FoodBar::new(BOTH, 5, 1.0, Some(odd));
        assert_eq!(bar.after, Some((20, 1.0)));
    }
}
