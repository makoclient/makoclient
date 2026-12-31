use crate::ui::Color;

pub const BADGE_WIDTH: f32 = 10.0;
pub const BADGE_ADVANCE: f32 = 12.0;

const CELL: f32 = 0.125;
pub const BADGE_LIGHT: Color = [238.0 / 255.0, 244.0 / 255.0, 250.0 / 255.0, 1.0];
const BLUE: Color = [10.0 / 255.0, 116.0 / 255.0, 210.0 / 255.0, 1.0];

/// The owner's badge: the blue of the logo turns gold. No other player has it.
pub const OWNER_GOLD: Color = [1.0, 184.0 / 255.0, 28.0 / 255.0, 1.0];

/// Which badge a label draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Badge {
    #[default]
    None,
    Mako,
    Owner,
}

impl Badge {
    pub fn is_some(self) -> bool {
        self != Self::None
    }

    /// The colour of one run of the badge art.
    pub fn tint(self, color: Color) -> Color {
        if self == Self::Owner && color != BADGE_LIGHT {
            OWNER_GOLD
        } else {
            color
        }
    }
}

impl From<bool> for Badge {
    fn from(badge: bool) -> Self {
        if badge { Self::Mako } else { Self::None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BadgeRun {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub color: Color,
}

const fn run(x: u8, y: u8, width: u8, height: u8, color: Color) -> BadgeRun {
    BadgeRun {
        x: x as f32 * CELL,
        y: y as f32 * CELL,
        width: width as f32 * CELL,
        height: height as f32 * CELL,
        color,
    }
}

pub const BADGE_RUNS: [BadgeRun; 97] = [
    run(25, 0, 5, 1, BADGE_LIGHT),
    run(25, 1, 8, 1, BADGE_LIGHT),
    run(26, 2, 9, 1, BADGE_LIGHT),
    run(26, 3, 11, 1, BADGE_LIGHT),
    run(27, 4, 12, 1, BADGE_LIGHT),
    run(27, 5, 13, 1, BADGE_LIGHT),
    run(28, 6, 14, 1, BADGE_LIGHT),
    run(28, 7, 15, 1, BADGE_LIGHT),
    run(28, 8, 16, 1, BADGE_LIGHT),
    run(56, 8, 11, 1, BADGE_LIGHT),
    run(28, 9, 17, 1, BADGE_LIGHT),
    run(49, 9, 25, 1, BADGE_LIGHT),
    run(29, 10, 49, 1, BADGE_LIGHT),
    run(29, 11, 51, 1, BADGE_LIGHT),
    run(29, 12, 33, 1, BADGE_LIGHT),
    run(62, 12, 1, 1, BLUE),
    run(63, 12, 17, 1, BADGE_LIGHT),
    run(29, 13, 34, 1, BADGE_LIGHT),
    run(63, 13, 7, 1, BLUE),
    run(70, 13, 10, 1, BADGE_LIGHT),
    run(29, 14, 36, 1, BADGE_LIGHT),
    run(65, 14, 1, 1, BLUE),
    run(66, 14, 12, 1, BADGE_LIGHT),
    run(78, 14, 2, 1, BLUE),
    run(29, 15, 47, 1, BADGE_LIGHT),
    run(76, 15, 3, 1, BLUE),
    run(28, 16, 46, 1, BADGE_LIGHT),
    run(74, 16, 4, 1, BLUE),
    run(26, 17, 44, 1, BADGE_LIGHT),
    run(71, 17, 6, 1, BLUE),
    run(24, 18, 43, 1, BADGE_LIGHT),
    run(70, 18, 6, 1, BLUE),
    run(23, 19, 30, 1, BADGE_LIGHT),
    run(68, 19, 7, 1, BLUE),
    run(21, 20, 25, 1, BADGE_LIGHT),
    run(65, 20, 8, 1, BLUE),
    run(19, 21, 22, 1, BADGE_LIGHT),
    run(58, 21, 14, 1, BLUE),
    run(18, 22, 19, 1, BADGE_LIGHT),
    run(52, 22, 18, 1, BLUE),
    run(17, 23, 16, 1, BADGE_LIGHT),
    run(48, 23, 20, 1, BLUE),
    run(15, 24, 15, 1, BADGE_LIGHT),
    run(46, 24, 21, 1, BLUE),
    run(14, 25, 13, 1, BADGE_LIGHT),
    run(44, 25, 20, 1, BLUE),
    run(13, 26, 11, 1, BADGE_LIGHT),
    run(43, 26, 19, 1, BLUE),
    run(11, 27, 10, 1, BADGE_LIGHT),
    run(32, 27, 1, 1, BLUE),
    run(42, 27, 18, 1, BLUE),
    run(10, 28, 9, 1, BADGE_LIGHT),
    run(28, 28, 5, 1, BLUE),
    run(40, 28, 17, 1, BLUE),
    run(9, 29, 8, 1, BADGE_LIGHT),
    run(25, 29, 8, 1, BLUE),
    run(40, 29, 14, 1, BLUE),
    run(8, 30, 6, 1, BADGE_LIGHT),
    run(22, 30, 11, 1, BLUE),
    run(39, 30, 13, 1, BLUE),
    run(7, 31, 6, 1, BADGE_LIGHT),
    run(20, 31, 13, 1, BLUE),
    run(38, 31, 12, 1, BLUE),
    run(6, 32, 5, 1, BADGE_LIGHT),
    run(17, 32, 16, 1, BLUE),
    run(37, 32, 12, 1, BLUE),
    run(5, 33, 4, 1, BADGE_LIGHT),
    run(14, 33, 19, 1, BLUE),
    run(37, 33, 10, 1, BLUE),
    run(4, 34, 3, 1, BADGE_LIGHT),
    run(12, 34, 21, 1, BLUE),
    run(36, 34, 10, 1, BLUE),
    run(3, 35, 2, 1, BADGE_LIGHT),
    run(10, 35, 24, 1, BLUE),
    run(36, 35, 9, 1, BLUE),
    run(2, 36, 2, 1, BADGE_LIGHT),
    run(8, 36, 4, 1, BLUE),
    run(23, 36, 11, 1, BLUE),
    run(35, 36, 10, 1, BLUE),
    run(1, 37, 1, 1, BADGE_LIGHT),
    run(6, 37, 2, 1, BLUE),
    run(25, 37, 19, 1, BLUE),
    run(27, 38, 17, 1, BLUE),
    run(28, 39, 15, 1, BLUE),
    run(29, 40, 14, 1, BLUE),
    run(31, 41, 12, 1, BLUE),
    run(32, 42, 11, 1, BLUE),
    run(33, 43, 10, 1, BLUE),
    run(34, 44, 9, 1, BLUE),
    run(35, 45, 8, 1, BLUE),
    run(37, 46, 7, 1, BLUE),
    run(38, 47, 6, 1, BLUE),
    run(40, 48, 5, 1, BLUE),
    run(41, 49, 4, 1, BLUE),
    run(43, 50, 3, 1, BLUE),
    run(44, 51, 3, 1, BLUE),
    run(47, 52, 1, 1, BLUE),
];

#[cfg(test)]
mod tests {
    use super::*;

    const COLUMNS: usize = 80;
    const ROWS: usize = 53;

    fn cell(value: f32) -> usize {
        (value / CELL).round() as usize
    }

    #[test]
    fn the_runs_fit_the_badge_box_and_never_overlap() {
        let mut covered = vec![[false; COLUMNS]; ROWS];
        for run in BADGE_RUNS {
            assert!(run.color == BADGE_LIGHT || run.color == BLUE);
            assert!(run.x >= 0.0 && run.x + run.width <= BADGE_WIDTH);
            assert!(run.width > 0.0 && run.height > 0.0);
            let (x, y) = (cell(run.x), cell(run.y));
            for row in &mut covered[y..y + cell(run.height)] {
                for pixel in &mut row[x..x + cell(run.width)] {
                    assert!(!*pixel);
                    *pixel = true;
                }
            }
        }
        assert!(covered.iter().flatten().filter(|&&on| on).count() > COLUMNS * ROWS / 5);
        const { assert!(BADGE_ADVANCE > BADGE_WIDTH) };
    }

    #[test]
    fn the_badge_uses_both_logo_colors() {
        assert!(BADGE_RUNS.iter().any(|run| run.color == BADGE_LIGHT));
        assert!(BADGE_RUNS.iter().any(|run| run.color == BLUE));
    }
}
