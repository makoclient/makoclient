//! The kinds of mobs and the facts of each: box, eyes, health, speed, sounds and loot.

use super::sounds::SoundEvent;
use crate::v774::items::Rng;
use crate::v774::mob_sounds as snd;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MobKind {
    Pig,
    Cow,
    Sheep,
    Chicken,
    Zombie,
    Skeleton,
    Creeper,
    Spider,
}

impl MobKind {
    pub const ALL: [MobKind; 8] = [
        MobKind::Pig,
        MobKind::Cow,
        MobKind::Sheep,
        MobKind::Chicken,
        MobKind::Zombie,
        MobKind::Skeleton,
        MobKind::Creeper,
        MobKind::Spider,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Pig => "minecraft:pig",
            Self::Cow => "minecraft:cow",
            Self::Sheep => "minecraft:sheep",
            Self::Chicken => "minecraft:chicken",
            Self::Zombie => "minecraft:zombie",
            Self::Skeleton => "minecraft:skeleton",
            Self::Creeper => "minecraft:creeper",
            Self::Spider => "minecraft:spider",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    pub fn hostile(self) -> bool {
        matches!(
            self,
            Self::Zombie | Self::Skeleton | Self::Creeper | Self::Spider
        )
    }

    pub fn max_health(self) -> f32 {
        match self {
            Self::Pig | Self::Cow => 10.0,
            Self::Sheep => 8.0,
            Self::Chicken => 4.0,
            Self::Zombie | Self::Skeleton | Self::Creeper => 20.0,
            Self::Spider => 16.0,
        }
    }

    /// Box width and height.
    pub fn size(self) -> (f64, f64) {
        match self {
            Self::Pig => (0.9, 0.9),
            Self::Cow => (0.9, 1.4),
            Self::Sheep => (0.9, 1.3),
            Self::Chicken => (0.4, 0.7),
            Self::Zombie => (0.6, 1.95),
            Self::Skeleton => (0.6, 1.99),
            Self::Creeper => (0.6, 1.7),
            Self::Spider => (1.4, 0.9),
        }
    }

    pub fn eye_height(self) -> f64 {
        match self {
            Self::Pig => 0.765,
            Self::Cow => 1.3,
            Self::Sheep => 1.235,
            Self::Chicken => 0.644,
            Self::Zombie => 1.74,
            Self::Skeleton => 1.74,
            Self::Creeper => 1.445,
            Self::Spider => 0.65,
        }
    }

    /// The movement speed attribute.
    pub fn speed(self) -> f64 {
        match self {
            Self::Pig => 0.25,
            Self::Cow => 0.2,
            Self::Sheep => 0.23,
            Self::Chicken => 0.25,
            Self::Zombie => 0.23,
            Self::Skeleton => 0.25,
            Self::Creeper => 0.25,
            Self::Spider => 0.3,
        }
    }

    /// Experience a kill gives: monsters 5, animals 1 to 3.
    pub(super) fn experience(self, rng: &mut Rng) -> i32 {
        if self.hostile() {
            5
        } else {
            1 + (rng.unit() * 3.0) as i32
        }
    }

    /// How far it notices a player.
    pub(super) fn follow_range(self) -> f64 {
        match self {
            Self::Zombie => 35.0,
            _ => 16.0,
        }
    }

    /// Wiki loot tables: (item, minimum, maximum).
    pub(super) fn loot(self) -> &'static [(&'static str, i32, i32)] {
        match self {
            Self::Pig => &[("minecraft:porkchop", 1, 3)],
            Self::Cow => &[("minecraft:leather", 0, 2), ("minecraft:beef", 1, 3)],
            Self::Sheep => &[("minecraft:mutton", 1, 2), ("minecraft:white_wool", 1, 1)],
            Self::Chicken => &[("minecraft:feather", 0, 2), ("minecraft:chicken", 1, 1)],
            Self::Zombie => &[("minecraft:rotten_flesh", 0, 2)],
            Self::Skeleton => &[("minecraft:bone", 0, 2), ("minecraft:arrow", 0, 2)],
            Self::Creeper => &[("minecraft:gunpowder", 0, 2)],
            Self::Spider => &[("minecraft:string", 0, 2)],
        }
    }

    /// Whether sunlight sets it on fire.
    pub(super) fn burns(self) -> bool {
        matches!(self, Self::Zombie | Self::Skeleton)
    }

    /// The sound event of this kind for `event`, when it has one.
    pub(super) fn sound(self, event: SoundEvent) -> Option<i32> {
        use SoundEvent::{Ambient, Death, Hurt, Step};
        Some(match (self, event) {
            (Self::Pig, Ambient) => snd::PIG_AMBIENT,
            (Self::Pig, Hurt) => snd::PIG_HURT,
            (Self::Pig, Death) => snd::PIG_DEATH,
            (Self::Pig, Step) => snd::PIG_STEP,
            (Self::Cow, Ambient) => snd::COW_AMBIENT,
            (Self::Cow, Hurt) => snd::COW_HURT,
            (Self::Cow, Death) => snd::COW_DEATH,
            (Self::Cow, Step) => snd::COW_STEP,
            (Self::Sheep, Ambient) => snd::SHEEP_AMBIENT,
            (Self::Sheep, Hurt) => snd::SHEEP_HURT,
            (Self::Sheep, Death) => snd::SHEEP_DEATH,
            (Self::Sheep, Step) => snd::SHEEP_STEP,
            (Self::Chicken, Ambient) => snd::CHICKEN_AMBIENT,
            (Self::Chicken, Hurt) => snd::CHICKEN_HURT,
            (Self::Chicken, Death) => snd::CHICKEN_DEATH,
            (Self::Chicken, Step) => snd::CHICKEN_STEP,
            (Self::Zombie, Ambient) => snd::ZOMBIE_AMBIENT,
            (Self::Zombie, Hurt) => snd::ZOMBIE_HURT,
            (Self::Zombie, Death) => snd::ZOMBIE_DEATH,
            (Self::Zombie, Step) => snd::ZOMBIE_STEP,
            (Self::Skeleton, Ambient) => snd::SKELETON_AMBIENT,
            (Self::Skeleton, Hurt) => snd::SKELETON_HURT,
            (Self::Skeleton, Death) => snd::SKELETON_DEATH,
            (Self::Skeleton, Step) => snd::SKELETON_STEP,
            (Self::Creeper, Hurt) => snd::CREEPER_HURT,
            (Self::Creeper, Death) => snd::CREEPER_DEATH,
            (Self::Spider, Ambient) => snd::SPIDER_AMBIENT,
            (Self::Spider, Hurt) => snd::SPIDER_HURT,
            (Self::Spider, Death) => snd::SPIDER_DEATH,
            (Self::Spider, Step) => snd::SPIDER_STEP,
            (Self::Creeper, Ambient | Step) => return None,
        })
    }

    /// The armour points it has without wearing any.
    pub(super) fn armour(self) -> f32 {
        match self {
            Self::Zombie => 2.0,
            _ => 0.0,
        }
    }

    /// Melee damage on Normal difficulty.
    pub(super) fn melee_damage(self) -> f32 {
        match self {
            Self::Zombie => 3.0,
            Self::Spider => 2.0,
            _ => 0.0,
        }
    }
}
