//! What feeding does to animals: hearts and sparks.

use std::collections::HashMap;

use mako_particles::living::{self, Body};
use mako_particles::spawns::Spawn;
use mako_physics::JavaRandom;
use mako_world::{Entities, Entity, EntityKind};

use crate::entity_particles::{FLAGS, WOLF};

const HORSE: u8 = 100;
const AGE: usize = 12;
const LOVE_TICKS: i32 = 600;
const GROW_TICKS: i32 = 40;
const TAMED_WOLF: i32 = 4;
const WOLF_HEALTH: usize = 18;
const TAMED_HORSE: i32 = 2;

/// What the player made of the animals they fed.
#[derive(Debug, Default)]
pub struct Fed {
    love: HashMap<i32, i32>,
    growth: HashMap<i32, i32>,
}

impl Fed {
    pub fn clear(&mut self) {
        self.love.clear();
        self.growth.clear();
    }

    pub fn feed(&mut self, id: i32, animal: &Entity, item: u16) {
        if !eats(animal, item) {
            return;
        }
        match animal.meta_int(AGE) {
            0 => self.love.entry(id).or_insert(LOVE_TICKS),
            ..0 => self.growth.entry(id).or_insert(GROW_TICKS),
            _ => return,
        };
    }

    pub fn forget_gone(&mut self, entities: &Entities) {
        for left in [&mut self.love, &mut self.growth] {
            left.retain(|id, ticks| *ticks > 0 && entities.get(*id).is_some());
        }
    }

    pub fn tick(
        &mut self,
        id: i32,
        entity: &Entity,
        body: &Body,
        rng: &mut JavaRandom,
        out: &mut Vec<Spawn>,
    ) {
        if entity.meta_int(AGE) != 0 {
            self.love.remove(&id);
        }
        if let Some(ticks) = self.love.get_mut(&id) {
            *ticks -= 1;
            if *ticks % 10 == 0 {
                living::love_heart(body, rng, out);
            }
        }
        if let Some(ticks) = self.growth.get_mut(&id) {
            if *ticks % 4 == 0 {
                living::growth_spark(body, rng, out);
            }
            *ticks -= 1;
        }
    }
}

/// Whether this breeds an animal, or lets a young one grow.
fn eats(animal: &Entity, item: u16) -> bool {
    let EntityKind::Mob { kind } = animal.kind else {
        return false;
    };
    let flags = animal.meta_int(FLAGS);
    match kind {
        90 => item == 391,
        91 | 92 | 96 => item == 296,
        93 => item == 295,
        WOLF => {
            let heals = flags & TAMED_WOLF != 0 && animal.meta_float(WOLF_HEALTH) < 20.0;
            !heals && matches!(item, 319 | 320 | 363..=367 | 411 | 412 | 423 | 424)
        }
        98 => item == 349,
        HORSE => flags & TAMED_HORSE != 0 && matches!(item, 322 | 396),
        101 => matches!(item, 37 | 391 | 396),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world::FixedPos;

    fn animal(kind: u8, age: i32) -> Entity {
        let at = FixedPos { x: 0, y: 0, z: 0 };
        let mut entity = Entity::new(EntityKind::Mob { kind }, at, 0, 0);
        entity.meta[AGE] = age;
        entity
    }

    #[test]
    fn a_fed_animal_shows_hearts_and_a_young_one_sparks() {
        let mut fed = Fed::default();
        fed.feed(1, &animal(92, 0), 296);
        fed.feed(2, &animal(92, -1), 296);
        fed.feed(3, &animal(92, 0), 391);
        fed.feed(4, &animal(92, 1), 296);
        assert_eq!((fed.love.len(), fed.growth.len()), (1, 1));
        let mut out = Vec::new();
        let mut rng = JavaRandom::new(1);
        for _ in 0..GROW_TICKS {
            fed.tick(1, &animal(92, 0), &Body::default(), &mut rng, &mut out);
        }
        assert_eq!(out.len(), 4);
        out.clear();
        for _ in 0..GROW_TICKS {
            fed.tick(2, &animal(92, -1), &Body::default(), &mut rng, &mut out);
        }
        assert_eq!(out.len(), 10);
    }
}
