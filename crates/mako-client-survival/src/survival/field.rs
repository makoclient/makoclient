use std::collections::HashMap;

use mako_integrated_server::SavedDrop;
use mako_inventory::items::max_stack;
use mako_physics::Aabb;
use mako_world::inventory::{HOTBAR_SIZE, HOTBAR_START, MAIN_START};
use mako_world::{
    Entities, Entity, EntityKind, FixedPos, Inventory, ItemStack, MetaValue, OBJECT_ITEM,
    SLOT_HELD, World, Worn,
};

use super::ground::Ground;
use super::persist::{finite_in_range, restored_stack, saved_stack};

pub const PICKUP_DELAY: u32 = 10;
pub const DEATH_PICKUP_DELAY: u32 = 40;
const MAX_SAVED_DROPS: usize = 4096;
/// A player file over 128 MiB does not open. Beyond so many items the data of written books counts.
const ALWAYS_SAVED_DROPS: usize = 256;
const MAX_SAVED_TAGS: usize = 8 * 1024 * 1024;
const MAX_MOTION: f64 = 3.9;
const DESPAWN_TICKS: u32 = 6000;
const FIRST_ID: i32 = 0x4000_0000;
const HELD_META: u8 = 10;
const FIXED_SCALE: f64 = 32.0;
const VELOCITY_SCALE: f64 = 8000.0;
const ITEM_SIZE: f64 = 0.25;
const GRAB_WIDTH: f64 = 1.0;
const GRAB_HEIGHT: f64 = 0.5;
const MERGE_STILL: u32 = 40;
const MERGE_MOVING: u32 = 2;
const MERGE_REACH: f64 = 0.75;

struct Dropped {
    stack: ItemStack,
    age: u32,
    delay: u32,
    cell: Option<[i32; 3]>,
    waits: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pickup {
    Item { at: [f64; 3], worn: Worn, count: u8 },
    Orb { at: [f64; 3], value: i16 },
}

#[derive(Default)]
pub struct DropField {
    by_id: HashMap<i32, Dropped>,
    next: i32,
    pickups: Vec<Pickup>,
}

fn fixed(value: f64) -> i32 {
    (value * FIXED_SCALE).round() as i32
}

fn velocity(value: f64) -> i16 {
    (value * VELOCITY_SCALE).clamp(-32_000.0, 32_000.0) as i16
}

fn mergeable(a: &ItemStack, b: &ItemStack) -> bool {
    a.item == b.item
        && a.damage == b.damage
        && a.tag_hash == b.tag_hash
        && a.enchantments == b.enchantments
}

pub fn store(inventory: &mut Inventory, mut stack: ItemStack) -> Option<ItemStack> {
    let limit = max_stack(stack.item);
    let order =
        (HOTBAR_START..HOTBAR_START + usize::from(HOTBAR_SIZE)).chain(MAIN_START..HOTBAR_START);
    for index in order.clone() {
        if let Some(held) = inventory.slot_mut(index)
            && mergeable(held, &stack)
            && held.count < limit
        {
            let moved = (limit - held.count).min(stack.count);
            held.count += moved;
            stack.count -= moved;
            if stack.count == 0 {
                return None;
            }
        }
    }
    for index in order {
        if inventory.slot(index).is_none() {
            let mut placed = stack.clone();
            placed.count = stack.count.min(limit);
            stack.count -= placed.count;
            inventory.set_slot(index, Some(placed));
            if stack.count == 0 {
                return None;
            }
        }
    }
    Some(stack)
}

impl DropField {
    pub fn spawn(
        &mut self,
        entities: &mut Entities,
        stack: ItemStack,
        at: [f64; 3],
        motion: [f64; 3],
        delay: u32,
    ) -> bool {
        let id = FIRST_ID + self.next;
        let pos = FixedPos {
            x: fixed(at[0]),
            y: fixed(at[1]),
            z: fixed(at[2]),
        };
        let mut entity = Entity::new(
            EntityKind::Object {
                kind: OBJECT_ITEM,
                data: 1,
            },
            pos,
            0,
            0,
        );
        entity.equipment[SLOT_HELD] = Some(Worn::from_stack(&stack));
        entity.count = stack.count.max(1);
        entity.velocity = motion.map(velocity);
        if !entities.spawn(id, entity) {
            return false;
        }
        self.next += 1;
        self.by_id.insert(
            id,
            Dropped {
                stack,
                age: 0,
                delay,
                cell: None,
                waits: false,
            },
        );
        true
    }

    /// `flight_of` says where an item is now and how it moves.
    pub fn saved(
        &self,
        entities: &Entities,
        near: [f64; 3],
        flight_of: impl Fn(i32) -> Option<([f64; 3], [f64; 3])>,
    ) -> Vec<SavedDrop> {
        let mut found: Vec<_> = self
            .by_id
            .iter()
            .filter_map(|(id, item)| {
                let (position, motion) = flight_of(*id).or_else(|| {
                    let motion = entities.get(*id)?.velocity;
                    let motion = motion.map(|v| f64::from(v) / VELOCITY_SCALE);
                    Some((entity_position(entities, *id)?, motion))
                })?;
                let distance = (0..3).map(|i| (position[i] - near[i]).powi(2)).sum::<f64>();
                let drop = SavedDrop {
                    position,
                    motion,
                    age: i64::from(item.age),
                    delay: i64::from(item.delay),
                    stack: saved_stack(&item.stack),
                };
                Some((distance, *id, drop))
            })
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut tags = 0;
        found
            .into_iter()
            .take(MAX_SAVED_DROPS)
            .map(|(_, _, drop)| drop)
            .enumerate()
            .take_while(|(index, drop)| {
                tags += drop.stack.tag.as_ref().map_or(0, String::len);
                *index < ALWAYS_SAVED_DROPS || tags <= MAX_SAVED_TAGS
            })
            .map(|(_, drop)| drop)
            .collect()
    }

    pub fn restore(&mut self, entities: &mut Entities, saved: &[SavedDrop]) {
        for drop in saved.iter().take(MAX_SAVED_DROPS) {
            let Some(stack) = restored_stack(&drop.stack) else {
                continue;
            };
            let spot = drop.position;
            if !finite_in_range(&spot)
                || !drop.motion.iter().all(|v| v.is_finite())
                || !(0..i64::from(DESPAWN_TICKS)).contains(&drop.age)
            {
                continue;
            }
            let motion = drop.motion.map(|v| v.clamp(-MAX_MOTION, MAX_MOTION));
            let delay = drop.delay.clamp(0, i64::from(DEATH_PICKUP_DELAY)) as u32;
            let id = FIRST_ID + self.next;
            if self.spawn(entities, stack, spot, motion, delay)
                && let Some(item) = self.by_id.get_mut(&id)
            {
                item.age = drop.age as u32;
            }
        }
    }

    /// Decides which items wait in the next tick.
    pub fn settle(
        &mut self,
        world: &World,
        ground: &Ground,
        place_of: impl Fn(i32) -> Option<[f64; 3]>,
    ) {
        for (id, item) in &mut self.by_id {
            let at = place_of(*id).or_else(|| entity_position(&world.entities, *id));
            item.waits = at.is_some_and(|at| !ground.ticks(world, at));
        }
    }

    pub fn tick(
        &mut self,
        entities: &mut Entities,
        inventory: &mut Inventory,
        player: &Aabb,
        position_of: impl Fn(i32) -> Option<[f64; 3]>,
    ) -> usize {
        let grab = player.expand(GRAB_WIDTH, GRAB_HEIGHT, GRAB_WIDTH);
        let mut picked = 0;
        let mut gone = Vec::new();
        let mut flights = Vec::new();
        for (id, item) in &mut self.by_id {
            if item.waits {
                continue;
            }
            item.age += 1;
            item.delay = item.delay.saturating_sub(1);
            if item.age >= DESPAWN_TICKS {
                gone.push(*id);
                continue;
            }
            let Some(at) = position_of(*id).or_else(|| entity_position(entities, *id)) else {
                gone.push(*id);
                continue;
            };
            let half = ITEM_SIZE / 2.0;
            let bounds = Aabb::new(
                at[0] - half,
                at[1],
                at[2] - half,
                at[0] + half,
                at[1] + ITEM_SIZE,
                at[2] + half,
            );
            if item.delay > 0 || !grab.intersects(&bounds) {
                continue;
            }
            let before = item.stack.count;
            match store(inventory, item.stack.clone()) {
                None => {
                    gone.push(*id);
                    flights.push(Pickup::Item {
                        at,
                        worn: Worn::from_stack(&item.stack),
                        count: before,
                    });
                }
                Some(rest) if rest.count < before => {
                    flights.push(Pickup::Item {
                        at,
                        worn: Worn::from_stack(&item.stack),
                        count: before - rest.count,
                    });
                    item.stack = rest;
                    entities.apply_meta(*id, HELD_META, MetaValue::Slot(Some(item.stack.clone())));
                }
                Some(_) => continue,
            }
            picked += 1;
        }
        for id in gone {
            self.by_id.remove(&id);
            entities.remove(id);
        }
        self.pickups.extend(flights);
        self.merge(entities, &position_of);
        picked
    }

    pub fn take_pickups(&mut self) -> Vec<Pickup> {
        std::mem::take(&mut self.pickups)
    }

    fn merge(&mut self, entities: &mut Entities, position_of: &impl Fn(i32) -> Option<[f64; 3]>) {
        let moving = self.by_id.iter().filter(|(_, item)| !item.waits);
        let mut ids: Vec<i32> = moving.map(|(id, _)| *id).collect();
        ids.sort_unstable();
        let places: HashMap<i32, [f64; 3]> = ids
            .iter()
            .filter_map(|id| {
                let at = position_of(*id).or_else(|| entity_position(entities, *id))?;
                Some((*id, at))
            })
            .collect();
        for id in &ids {
            let Some(at) = places.get(id).copied() else {
                continue;
            };
            let Some(item) = self.by_id.get_mut(id) else {
                continue;
            };
            let cell = at.map(|v| v.floor() as i32);
            let interval = if item.cell == Some(cell) {
                MERGE_STILL
            } else {
                MERGE_MOVING
            };
            item.cell = Some(cell);
            let room = item.stack.count < max_stack(item.stack.item);
            if !room || !item.age.is_multiple_of(interval) {
                continue;
            }
            let found = ids.iter().copied().find(|other| {
                other != id
                    && places.get(other).is_some_and(|there| {
                        (there[0] - at[0]).abs() < MERGE_REACH
                            && (there[2] - at[2]).abs() < MERGE_REACH
                            && (there[1] - at[1]).abs() < ITEM_SIZE
                    })
                    && self.by_id.get(other).is_some_and(|candidate| {
                        let this = &self.by_id[id];
                        mergeable(&candidate.stack, &this.stack)
                            && u32::from(candidate.stack.count) + u32::from(this.stack.count)
                                <= u32::from(max_stack(this.stack.item))
                    })
            });
            let Some(other) = found else {
                continue;
            };
            let (keep, lose) = if self.by_id[&other].stack.count < self.by_id[id].stack.count {
                (*id, other)
            } else {
                (other, *id)
            };
            let Some(lost) = self.by_id.remove(&lose) else {
                continue;
            };
            entities.remove(lose);
            if let Some(kept) = self.by_id.get_mut(&keep) {
                kept.stack.count += lost.stack.count;
                kept.delay = kept.delay.max(lost.delay);
                kept.age = kept.age.min(lost.age);
                entities.apply_meta(keep, HELD_META, MetaValue::Slot(Some(kept.stack.clone())));
            }
        }
    }
}

fn entity_position(entities: &Entities, id: i32) -> Option<[f64; 3]> {
    let (x, y, z) = entities.get(id)?.pos.to_blocks();
    Some([x, y, z])
}

#[cfg(test)]
mod tests {
    use mako_integrated_server::SavedStack;

    use super::*;

    fn stack(item: u16, count: u8) -> ItemStack {
        ItemStack::new(item, count, 0)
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
    fn stores_into_the_hotbar_first_and_merges_before_using_an_empty_slot() {
        let mut inventory = Inventory::default();
        inventory.set_slot(HOTBAR_START + 2, Some(stack(4, 60)));
        assert!(store(&mut inventory, stack(4, 10)).is_none());
        assert_eq!(inventory.slot(HOTBAR_START + 2).unwrap().count, 64);
        assert_eq!(inventory.slot(HOTBAR_START).unwrap().count, 6);
        assert!(inventory.slot(MAIN_START).is_none());
    }

    #[test]
    fn a_full_inventory_hands_back_the_rest() {
        let mut inventory = Inventory::default();
        for slot in MAIN_START..HOTBAR_START + 9 {
            inventory.set_slot(slot, Some(stack(1, 64)));
        }
        let rest = store(&mut inventory, stack(4, 3)).unwrap();
        assert_eq!(rest.count, 3);
        let sword = ItemStack::new(276, 1, 0);
        assert!(store(&mut inventory, sword).is_some());
    }

    #[test]
    fn damaged_and_different_items_do_not_merge() {
        let mut inventory = Inventory::default();
        inventory.set_slot(HOTBAR_START, Some(ItemStack::new(5, 3, 1)));
        assert!(store(&mut inventory, ItemStack::new(5, 1, 2)).is_none());
        assert_eq!(inventory.slot(HOTBAR_START).unwrap().count, 3);
        assert_eq!(inventory.slot(HOTBAR_START + 1).unwrap().damage, 2);
    }

    #[test]
    fn a_dropped_item_waits_out_its_delay_then_joins_the_inventory() {
        let mut field = DropField::default();
        let mut entities = Entities::default();
        let mut inventory = Inventory::default();
        let at = [0.5, 70.0, 0.5];
        assert!(field.spawn(&mut entities, stack(4, 1), at, [0.0; 3], PICKUP_DELAY));
        assert_eq!(entities.len(), 1);
        for _ in 0..PICKUP_DELAY - 1 {
            assert_eq!(
                field.tick(&mut entities, &mut inventory, &near(at), |_| Some(at)),
                0
            );
        }
        assert!(inventory.slot(HOTBAR_START).is_none());
        assert_eq!(
            field.tick(&mut entities, &mut inventory, &near(at), |_| Some(at)),
            1
        );
        assert_eq!(inventory.slot(HOTBAR_START).unwrap().item, 4);
        assert_eq!(entities.len(), 0);
        assert_eq!(field.by_id.len(), 0);
    }

    #[test]
    fn items_out_of_reach_stay_on_the_ground() {
        let mut field = DropField::default();
        let mut entities = Entities::default();
        let mut inventory = Inventory::default();
        let at = [5.5, 70.0, 0.5];
        field.spawn(&mut entities, stack(4, 1), at, [0.0; 3], 0);
        let player = near([0.5, 70.0, 0.5]);
        assert_eq!(
            field.tick(&mut entities, &mut inventory, &player, |_| Some(at)),
            0
        );
        assert_eq!(entities.len(), 1);
    }

    #[test]
    fn a_partly_taken_stack_keeps_its_remainder_on_the_ground() {
        let mut field = DropField::default();
        let mut entities = Entities::default();
        let mut inventory = Inventory::default();
        for slot in MAIN_START..HOTBAR_START + 9 {
            inventory.set_slot(slot, Some(stack(4, 64)));
        }
        inventory.set_slot(HOTBAR_START, Some(stack(4, 62)));
        let at = [0.5, 70.0, 0.5];
        field.spawn(&mut entities, stack(4, 5), at, [0.0; 3], 0);
        field.tick(&mut entities, &mut inventory, &near(at), |_| Some(at));
        assert_eq!(inventory.slot(HOTBAR_START).unwrap().count, 64);
        let (_, left) = entities.iter().next().unwrap();
        assert_eq!(left.count, 3);
        let flown = field.take_pickups();
        assert!(
            matches!(flown.as_slice(), [Pickup::Item { count: 2, .. }]),
            "the taken part flies to the player: {flown:?}"
        );
    }

    #[test]
    fn items_vanish_after_five_minutes() {
        let mut field = DropField::default();
        let mut entities = Entities::default();
        let mut inventory = Inventory::default();
        let at = [0.5, 70.0, 0.5];
        let far = near([50.0, 70.0, 50.0]);
        field.spawn(&mut entities, stack(4, 1), at, [0.0; 3], 0);
        for _ in 0..DESPAWN_TICKS - 1 {
            field.tick(&mut entities, &mut inventory, &far, |_| Some(at));
        }
        assert_eq!(entities.len(), 1);
        field.tick(&mut entities, &mut inventory, &far, |_| Some(at));
        assert_eq!(entities.len(), 0);
    }

    #[test]
    fn dropped_items_survive_a_save() {
        let mut field = DropField::default();
        let mut entities = Entities::default();
        let at = [3.5, 70.25, -2.5];
        field.spawn(
            &mut entities,
            ItemStack::new(276, 1, 9),
            at,
            [0.1, 0.2, -0.1],
            7,
        );
        field.spawn(&mut entities, stack(4, 12), [100.0, 70.0, 0.0], [0.0; 3], 0);
        let mut inventory = Inventory::default();
        let far = near([50.0, 70.0, 50.0]);
        for _ in 0..30 {
            field.tick(&mut entities, &mut inventory, &far, |_| None);
        }
        let saved = field.saved(&entities, [0.0, 70.0, 0.0], |_| None);
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].stack.item, 276);
        let text = serde_json::to_string(&saved).expect("json");
        let parsed: Vec<SavedDrop> = serde_json::from_str(&text).expect("parse");

        let mut again = DropField::default();
        let mut fresh = Entities::default();
        again.restore(&mut fresh, &parsed);
        assert_eq!(fresh.len(), 2);
        let back = again.saved(&fresh, [0.0, 70.0, 0.0], |_| None);
        assert_eq!(back, saved);
        assert_eq!(back[0].age, 30);
        assert_eq!(back[0].delay, 0);
    }

    #[test]
    fn broken_drops_are_skipped() {
        let drop = |item: i64, count: i64, x: f64, age: i64| SavedDrop {
            position: [x, 70.0, 0.0],
            motion: [0.0; 3],
            age,
            delay: 0,
            stack: SavedStack {
                item,
                count,
                ..SavedStack::default()
            },
        };
        let mut field = DropField::default();
        let mut entities = Entities::default();
        field.restore(
            &mut entities,
            &[
                drop(4, 1, f64::NAN, 0),
                drop(4, 1, 1.0e12, 0),
                drop(4, 0, 1.0, 0),
                drop(60_000, 1, 1.0, 0),
                drop(4, 1, 1.0, -1),
                drop(4, 1, 1.0, i64::from(DESPAWN_TICKS)),
                drop(4, 500, 1.0, 5),
            ],
        );
        assert_eq!(entities.len(), 1);
        assert_eq!(entities.iter().next().expect("drop").1.count, 64);
    }

    fn settle(field: &mut DropField, entities: &mut Entities, ticks: u32) {
        let mut inventory = Inventory::default();
        let away = near([500.0, 70.0, 500.0]);
        for _ in 0..ticks {
            field.tick(entities, &mut inventory, &away, |_| None);
        }
    }

    fn counts(entities: &Entities) -> Vec<u8> {
        let mut found: Vec<_> = entities.iter().map(|(_, e)| e.count).collect();
        found.sort_unstable();
        found
    }

    #[test]
    fn close_stacks_of_one_item_merge_into_the_bigger_one() {
        let mut field = DropField::default();
        let mut entities = Entities::default();
        field.spawn(&mut entities, stack(4, 3), [10.5, 70.0, 10.5], [0.0; 3], 10);
        field.spawn(&mut entities, stack(4, 5), [10.9, 70.0, 10.5], [0.0; 3], 20);
        settle(&mut field, &mut entities, 40);
        assert_eq!(counts(&entities), vec![8]);
        let kept = field.by_id.values().next().expect("one stack");
        assert_eq!(kept.stack.count, 8);
    }

    #[test]
    fn stacks_that_differ_are_too_far_or_would_overflow_stay_apart() {
        let mut field = DropField::default();
        let mut entities = Entities::default();
        field.spawn(&mut entities, stack(4, 3), [10.5, 70.0, 10.5], [0.0; 3], 10);
        field.spawn(&mut entities, stack(3, 3), [10.5, 70.0, 10.5], [0.0; 3], 10);
        field.spawn(&mut entities, stack(4, 3), [14.5, 70.0, 10.5], [0.0; 3], 10);
        field.spawn(
            &mut entities,
            stack(4, 63),
            [20.5, 70.0, 10.5],
            [0.0; 3],
            10,
        );
        field.spawn(&mut entities, stack(4, 5), [20.7, 70.0, 10.5], [0.0; 3], 10);
        settle(&mut field, &mut entities, 80);
        assert_eq!(counts(&entities), vec![3, 3, 3, 5, 63]);
    }

    #[test]
    fn a_still_stack_looks_for_company_every_forty_ticks() {
        let mut field = DropField::default();
        let mut entities = Entities::default();
        field.spawn(&mut entities, stack(4, 3), [10.5, 70.0, 10.5], [0.0; 3], 10);
        settle(&mut field, &mut entities, 5);
        field.spawn(&mut entities, stack(4, 5), [10.7, 70.0, 10.5], [0.0; 3], 10);
        settle(&mut field, &mut entities, 1);
        assert_eq!(entities.len(), 2);
        settle(&mut field, &mut entities, 70);
        assert_eq!(counts(&entities), vec![8]);
    }

    #[test]
    fn a_taken_stack_leaves_a_flight_for_the_pickup_animation() {
        let mut field = DropField::default();
        let mut entities = Entities::default();
        let mut inventory = Inventory::default();
        field.spawn(&mut entities, stack(4, 3), [10.5, 70.0, 10.5], [0.0; 3], 1);
        field.tick(
            &mut entities,
            &mut inventory,
            &near([10.5, 70.0, 10.5]),
            |_| None,
        );
        let flights = field.take_pickups();
        assert_eq!(flights.len(), 1);
        assert!(matches!(flights[0], Pickup::Item { count: 3, .. }));
        assert!(field.take_pickups().is_empty());
    }

    #[test]
    fn a_save_holds_many_items_but_never_more_than_can_be_opened() {
        let saved = |tag: usize| {
            let mut field = DropField::default();
            let mut entities = Entities::default();
            for x in 0..MAX_SAVED_DROPS + 1 {
                let mut book = stack(387, 1);
                book.raw_tag = (tag > 0).then(|| vec![7; tag].into_boxed_slice());
                let at = [x as f64, 70.0, 0.5];
                assert!(field.spawn(&mut entities, book, at, [0.0; 3], 0));
            }
            field.saved(&entities, [0.0; 3], |_| None)
        };
        let plain = saved(0);
        assert_eq!(plain.len(), MAX_SAVED_DROPS);
        let mut entities = Entities::default();
        DropField::default().restore(&mut entities, &plain);
        assert_eq!(entities.len(), MAX_SAVED_DROPS);
        for tag in [2_000, 32 * 1024] {
            let books = saved(tag);
            assert!((ALWAYS_SAVED_DROPS..MAX_SAVED_DROPS).contains(&books.len()));
            assert!(serde_json::to_vec(&books).unwrap().len() < 14 * 1024 * 1024);
        }
    }

    #[test]
    fn a_stack_does_not_merge_with_one_that_waits_and_nothing_is_lost() {
        let mut world = World::new();
        for x in -1..=2 {
            for z in -1..=1 {
                world.insert_column(mako_world::ColumnPos { x, z }, mako_world::Column::empty());
            }
        }
        let mut field = DropField::default();
        let mut inventory = Inventory::default();
        for (x, count) in [(15.8, 3), (16.2, 5)] {
            let at = [x, 70.0, 8.5];
            assert!(field.spawn(&mut world.entities, stack(4, count), at, [0.0; 3], 300));
        }
        let mut run = |world: &mut World, player: f64, ticks: u32| {
            let ground = Ground::around([player, 8.5], 6);
            for _ in 0..ticks {
                field.settle(world, &ground, |_| None);
                let far = near([player, 70.0, 8.5]);
                field.tick(&mut world.entities, &mut inventory, &far, |_| None);
            }
            let mut left: Vec<_> = field
                .by_id
                .values()
                .map(|item| (item.stack.count, item.age, item.delay))
                .collect();
            left.sort_unstable();
            left
        };
        assert_eq!(
            run(&mut world, -56.5, 100),
            vec![(3, 100, 200), (5, 0, 300)]
        );
        assert_eq!(
            run(&mut world, -500.0, 100),
            vec![(3, 100, 200), (5, 0, 300)]
        );
        assert_eq!(run(&mut world, -40.5, 80), vec![(8, 80, 220)]);
        assert_eq!(world.entities.len(), 1);
    }
}
