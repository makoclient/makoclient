//! How hard the world is: what mobs do to a player, and whether there are monsters at all.

/// The game difficulty; it scales what mobs do to a player and switches monsters off in peaceful.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Difficulty {
    Peaceful,
    Easy,
    #[default]
    Normal,
    Hard,
}

impl Difficulty {
    pub fn name(self) -> &'static str {
        match self {
            Self::Peaceful => "peaceful",
            Self::Easy => "easy",
            Self::Normal => "normal",
            Self::Hard => "hard",
        }
    }

    /// The protocol number: 0 peaceful, 1 easy, 2 normal, 3 hard.
    pub fn index(self) -> u8 {
        match self {
            Self::Peaceful => 0,
            Self::Easy => 1,
            Self::Normal => 2,
            Self::Hard => 3,
        }
    }

    pub fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(Self::Peaceful),
            1 => Some(Self::Easy),
            2 => Some(Self::Normal),
            3 => Some(Self::Hard),
            _ => None,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Peaceful, Self::Easy, Self::Normal, Self::Hard]
            .into_iter()
            .find(|d| d.name() == name)
    }

    /// Damage a mob does at this difficulty, from its Normal damage (Wiki: Difficulty).
    pub fn scale(self, normal: f32) -> f32 {
        match self {
            Self::Peaceful => 0.0,
            Self::Easy => (normal / 2.0 + 1.0).min(normal),
            Self::Normal => normal,
            Self::Hard => normal * 1.5,
        }
    }
}
