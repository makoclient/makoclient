//! The keyboard on the menus: Tab walks the widgets in their order and starts again, the arrow
//! keys go to the nearest one on their side (`1.21.11-screens-keys`, run 52150486932).

use winit::keyboard::KeyCode;

use crate::widgets::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Next,
    Back,
    Up,
    Down,
    Left,
    Right,
}

impl Way {
    pub fn of(code: KeyCode, shift: bool) -> Option<Self> {
        Some(match code {
            KeyCode::Tab if shift => Self::Back,
            KeyCode::Tab => Self::Next,
            KeyCode::ArrowUp => Self::Up,
            KeyCode::ArrowDown => Self::Down,
            KeyCode::ArrowLeft => Self::Left,
            KeyCode::ArrowRight => Self::Right,
            _ => return None,
        })
    }

    pub fn is_tab(self) -> bool {
        matches!(self, Self::Next | Self::Back)
    }
}

/// Where the keyboard goes from `from`; `None` where nothing lies on that side.
pub fn step<T: Copy + PartialEq>(spots: &[(T, Rect)], from: Option<T>, way: Way) -> Option<T> {
    let at = from.and_then(|from| spots.iter().position(|(spot, _)| *spot == from));
    let Some(at) = at else {
        let back = matches!(way, Way::Back | Way::Up | Way::Left);
        let start = if back { spots.last() } else { spots.first() };
        return start.map(|(spot, _)| *spot);
    };
    let index = match way {
        Way::Next => (at + 1) % spots.len(),
        Way::Back => (at + spots.len() - 1) % spots.len(),
        _ => beside(spots, at, way)?,
    };
    Some(spots[index].0)
}

fn beside<T>(spots: &[(T, Rect)], at: usize, way: Way) -> Option<usize> {
    let from = spots[at].1;
    let middle = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (x, y) = middle(from);
    spots
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != at)
        .filter_map(|(index, &(_, rect))| {
            let (cx, cy) = middle(rect);
            let level = rect.y < from.y + from.h && from.y < rect.y + rect.h;
            let (gap, aside) = match way {
                Way::Down => (rect.y - (from.y + from.h), (cx - x).abs()),
                Way::Up => (from.y - (rect.y + rect.h), (cx - x).abs()),
                Way::Right if level => (rect.x - (from.x + from.w), (cy - y).abs()),
                Way::Left if level => (from.x - (rect.x + rect.w), (cy - y).abs()),
                _ => return None,
            };
            (gap >= 0.0).then_some((index, gap, aside))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)))
        .map(|(index, ..)| index)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Game Menu with its eight buttons, by their places.
    fn menu() -> Vec<(&'static str, Rect)> {
        let full = |y| Rect::new(111.0, y, 204.0, 20.0);
        let half = |x, y| Rect::new(x, y, 98.0, 20.0);
        vec![
            ("back", full(68.0)),
            ("advancements", half(111.0, 92.0)),
            ("statistics", half(217.0, 92.0)),
            ("feedback", half(111.0, 116.0)),
            ("bugs", half(217.0, 116.0)),
            ("options", half(111.0, 140.0)),
            ("lan", half(217.0, 140.0)),
            ("quit", full(164.0)),
        ]
    }

    #[test]
    fn the_keys_walk_the_game_menu_like_the_real_client() {
        let spots = menu();
        let mut at = None;
        let mut press = |code| {
            let way = Way::of(code, false).unwrap();
            at = step(&spots, at, way).or(at);
            at.unwrap()
        };
        use KeyCode::{ArrowDown as D, ArrowLeft as L, ArrowRight as R, ArrowUp as U, Tab as T};
        let walked = [T, T, T, T, T, T, T, T, T, T, D, R, D, L, U, T, T].map(&mut press);
        assert_eq!(
            walked,
            [
                "back",
                "advancements",
                "statistics",
                "feedback",
                "bugs",
                "options",
                "lan",
                "quit",
                "back",
                "advancements",
                "feedback",
                "bugs",
                "lan",
                "options",
                "feedback",
                "bugs",
                "options"
            ]
        );
    }

    #[test]
    fn nothing_on_that_side_moves_nothing() {
        let spots = menu();
        assert_eq!(step(&spots, Some("back"), Way::Up), None);
        assert_eq!(step(&spots, Some("lan"), Way::Right), None);
        assert_eq!(step(&spots, None, Way::Back), Some("quit"));
        assert_eq!(step::<u8>(&[], None, Way::Next), None);
    }
}
