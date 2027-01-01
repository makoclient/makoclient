use std::cmp::Reverse;
use std::collections::HashMap;

use mako_physics::Aabb;
use mako_world::{Entities, Entity, EntityKind, FixedPos, World};

use super::ground::Ground;

const SIZES: [i32; 11] = [2477, 1237, 617, 307, 149, 73, 37, 17, 7, 3, 1];
const FIRST_ID: i32 = 0x5800_0000;
const DESPAWN_TICKS: u32 = 6000;
const GRAB_WIDTH: f64 = 1.0;
const GRAB_HEIGHT: f64 = 0.5;
const ORB_SIZE: f64 = 0.5;
const FIXED_SCALE: f64 = 32.0;
const VELOCITY_SCALE: f64 = 8000.0;
const MAX_ORBS: usize = 512;
const MAX_WAITING_ORBS: usize = 4096;
const PICKUP_COOLDOWN: u8 = 2;

pub fn orb_size(value: i32) -> i32 {
    SIZES
        .iter()
        .copied()
        .find(|size| value >= *size)
        .unwrap_or(1)
}

pub fn split(mut amount: i32) -> Vec<i32> {
    let mut orbs = Vec::new();
    while amount > 0 {
        let size = orb_size(amount);
        orbs.push(size);
        amount -= size;
    }
    orbs
}

#[derive(Default)]
pub struct OrbField {
    by_id: HashMap<i32, Orb>,
    next: i32,
    cooldown: u8,
}

struct Orb {
    value: i32,
    age: u32,
    waits: bool,
}

fn fixed(value: f64) -> i32 {
    (value * FIXED_SCALE).round() as i32
}

fn velocity(value: f64) -> i16 {
    (value * VELOCITY_SCALE).clamp(-32_000.0, 32_000.0) as i16
}

impl OrbField {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn spawn(
        &mut self,
        entities: &mut Entities,
        value: i32,
        at: [f64; 3],
        motion: [f64; 3],
    ) -> bool {
        if value < 1 || self.by_id.values().filter(|orb| !orb.waits).count() >= MAX_ORBS {
            return false;
        }
        let id = FIRST_ID + self.next;
        let pos = FixedPos {
            x: fixed(at[0]),
            y: fixed(at[1]),
            z: fixed(at[2]),
        };
        let count = value.min(i32::from(i16::MAX)) as i16;
        let entity = Entity::new(EntityKind::XpOrb { count }, pos, 0, 0);
        if !entities.spawn(id, entity) {
            return false;
        }
        entities.set_velocity(id, motion.map(velocity));
        self.next += 1;
        self.by_id.insert(
            id,
            Orb {
                value,
                age: 0,
                waits: false,
            },
        );
        true
    }

    /// Decides which orbs wait in the next tick. The oldest of too many waiting ones go.
    pub fn settle(
        &mut self,
        world: &mut World,
        ground: &Ground,
        place_of: impl Fn(i32) -> Option<[f64; 3]>,
    ) {
        for (id, orb) in &mut self.by_id {
            let at = place_of(*id).or_else(|| entity_position(&world.entities, *id));
            orb.waits = at.is_some_and(|at| !ground.ticks(world, at));
        }
        let waiting = self.by_id.iter().filter(|(_, orb)| orb.waits);
        let excess = waiting.clone().count().saturating_sub(MAX_WAITING_ORBS);
        if excess == 0 {
            return;
        }
        let mut oldest: Vec<_> = waiting.map(|(id, orb)| (Reverse(orb.age), *id)).collect();
        oldest.sort_unstable();
        for (_, id) in oldest.into_iter().take(excess) {
            self.by_id.remove(&id);
            world.entities.remove(id);
        }
    }

    pub fn tick(
        &mut self,
        entities: &mut Entities,
        player: &Aabb,
        position_of: impl Fn(i32) -> Option<[f64; 3]>,
    ) -> Option<(i32, [f64; 3])> {
        self.cooldown = self.cooldown.saturating_sub(1);
        let grab = player.expand(GRAB_WIDTH, GRAB_HEIGHT, GRAB_WIDTH);
        let mut gone = Vec::new();
        let mut taken = None;
        let mut ids: Vec<i32> = self.by_id.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let Some(orb) = self.by_id.get_mut(&id) else {
                continue;
            };
            if orb.waits {
                continue;
            }
            orb.age += 1;
            if orb.age >= DESPAWN_TICKS {
                gone.push(id);
                continue;
            }
            let Some(at) = position_of(id).or_else(|| entity_position(entities, id)) else {
                gone.push(id);
                continue;
            };
            if taken.is_some() || self.cooldown > 0 {
                continue;
            }
            let half = ORB_SIZE / 2.0;
            let bounds = Aabb::new(
                at[0] - half,
                at[1],
                at[2] - half,
                at[0] + half,
                at[1] + ORB_SIZE,
                at[2] + half,
            );
            if grab.intersects(&bounds) {
                taken = Some((orb.value, at));
                gone.push(id);
            }
        }
        if taken.is_some() {
            self.cooldown = PICKUP_COOLDOWN;
        }
        for id in gone {
            self.by_id.remove(&id);
            entities.remove(id);
        }
        taken
    }
}

fn entity_position(entities: &Entities, id: i32) -> Option<[f64; 3]> {
    let (x, y, z) = entities.get(id)?.pos.to_blocks();
    Some([x, y, z])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(field: &mut OrbField, entities: &mut Entities, player: &Aabb) -> Option<i32> {
        field
            .tick(entities, player, |_| None)
            .map(|(value, _)| value)
    }

    fn near(at: [f64; 3]) -> Aabb {
        Aabb::new(
            at[0] - 0.3,
            at[1],
            at[2] - 0.3,
            at[0] + 0.3,
            at[1] + 1.8,
            at[2] + 0.3,
        )
    }

    #[test]
    fn a_big_amount_splits_into_the_vanilla_orb_sizes() {
        assert_eq!(split(5), vec![3, 1, 1]);
        assert_eq!(split(0), Vec::<i32>::new());
        assert_eq!(split(2477 + 37 + 1), vec![2477, 37, 1]);
        assert_eq!(split(100), vec![73, 17, 7, 3]);
        assert_eq!(split(100).iter().sum::<i32>(), 100);
    }

    #[test]
    fn an_orb_waits_for_the_player_then_pays_its_value() {
        let mut field = OrbField::default();
        let mut entities = Entities::default();
        assert!(field.spawn(&mut entities, 7, [5.0, 64.0, 5.0], [0.0; 3]));
        let far = near([0.0, 64.0, 0.0]);
        assert_eq!(taken(&mut field, &mut entities, &far), None);
        assert_eq!(field.len(), 1);
        let close = near([5.2, 64.0, 5.2]);
        assert_eq!(taken(&mut field, &mut entities, &close), Some(7));
        assert_eq!(field.len(), 0);
        assert!(entities.is_empty());
    }

    #[test]
    fn only_one_orb_is_taken_every_two_ticks() {
        let mut field = OrbField::default();
        let mut entities = Entities::default();
        for _ in 0..3 {
            field.spawn(&mut entities, 1, [5.0, 64.0, 5.0], [0.0; 3]);
        }
        let close = near([5.0, 64.0, 5.0]);
        assert_eq!(taken(&mut field, &mut entities, &close), Some(1));
        assert_eq!(taken(&mut field, &mut entities, &close), None);
        assert_eq!(taken(&mut field, &mut entities, &close), Some(1));
        assert_eq!(field.len(), 1);
    }

    #[test]
    fn orbs_vanish_after_five_minutes_and_the_pool_is_capped() {
        let mut field = OrbField::default();
        let mut entities = Entities::default();
        field.spawn(&mut entities, 1, [5.0, 64.0, 5.0], [0.0; 3]);
        let far = near([0.0, 64.0, 0.0]);
        for _ in 0..DESPAWN_TICKS {
            field.tick(&mut entities, &far, |_| None);
        }
        assert_eq!(field.len(), 0);
        for _ in 0..MAX_ORBS + 5 {
            field.spawn(&mut entities, 1, [5.0, 64.0, 5.0], [0.0; 3]);
        }
        assert_eq!(field.len(), MAX_ORBS);
    }

    #[test]
    fn too_many_waiting_orbs_lose_their_oldest() {
        let mut field = OrbField::default();
        let mut world = World::new();
        let here = [5.0, 64.0, 5.0];
        let nowhere = Ground::default();
        let mut made = 0;
        while made < MAX_WAITING_ORBS + 10 {
            assert!(field.spawn(&mut world.entities, 1, here, [0.0; 3]));
            made += 1;
            if made == 10 {
                field.tick(&mut world.entities, &near([50.0, 64.0, 50.0]), |_| None);
            }
            if made % 500 == 0 {
                field.settle(&mut world, &nowhere, |_| None);
            }
        }
        assert_eq!(field.len(), made);
        field.settle(&mut world, &nowhere, |_| None);
        assert_eq!(field.len(), MAX_WAITING_ORBS);
        assert_eq!(world.entities.len(), MAX_WAITING_ORBS);
        assert!(field.by_id.values().all(|orb| orb.age == 0));
        assert!(field.spawn(&mut world.entities, 1, here, [0.0; 3]));
    }

    #[test]
    fn the_flying_position_decides_the_pickup() {
        let mut field = OrbField::default();
        let mut entities = Entities::default();
        field.spawn(&mut entities, 3, [50.0, 64.0, 50.0], [0.0; 3]);
        let close = near([5.0, 64.0, 5.0]);
        let hit = field.tick(&mut entities, &close, |_| Some([5.1, 64.0, 5.0]));
        assert_eq!(hit, Some((3, [5.1, 64.0, 5.0])));
    }
}
