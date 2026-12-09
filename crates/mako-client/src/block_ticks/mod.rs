use std::collections::BTreeMap;

use mako_physics::floor_double;
use mako_world::{BlockState, ColumnPos, SectionPos, World};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::survival::rng::Rng;

mod falling;
mod fire;
mod growth;
mod leaves;
mod liquid;
mod pistons;
mod redstone;

type Pos = [i32; 3];

const RANDOM_RADIUS: i32 = 4;
const MIN_RADIUS: i32 = 2;
const MAX_RADIUS: i32 = 32;
const RANDOM_PICKS: usize = 3;
const MAX_SCHEDULED_PER_TICK: usize = 1000;
const RANDOM_BLOCKS: &[u16] = &[2, 6, 18, 161, 59, 60, 81, 83, 141, 142];
const NEIGHBOURS: [Pos; 7] = [
    [0, 0, 0],
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

#[derive(Debug, Default)]
pub struct Output {
    pub dirty: Vec<SectionPos>,
    pub broken: Vec<(Pos, BlockState)>,
    pub sounds: Vec<Sound>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sound {
    pub name: &'static str,
    pub at: [f64; 3],
    pub volume: f32,
    pub pitch: f32,
}

pub struct BlockTicks {
    now: u64,
    queue: BTreeMap<u64, Vec<Pos>>,
    due: FxHashMap<Pos, u64>,
    moving: FxHashSet<Pos>,
    rng: Rng,
    generator: u32,
    raining: bool,
    difficulty: u8,
    changes: Vec<Pos>,
    picks: Vec<Pos>,
    out: Output,
    redstone: redstone::Redstone,
    radius: i32,
}

impl BlockTicks {
    pub fn new(world: &mut World, generator: u32) -> Self {
        world.track_changes();
        Self::with_rng(Rng::from_clock(), generator)
    }

    fn with_rng(rng: Rng, generator: u32) -> Self {
        Self {
            now: 0,
            queue: BTreeMap::new(),
            due: FxHashMap::default(),
            moving: FxHashSet::default(),
            rng,
            generator,
            raining: false,
            difficulty: 2,
            changes: Vec::new(),
            picks: Vec::new(),
            out: Output::default(),
            redstone: redstone::Redstone::default(),
            radius: RANDOM_RADIUS,
        }
    }

    pub fn set_raining(&mut self, raining: bool) {
        self.raining = raining;
    }

    pub fn set_difficulty(&mut self, difficulty: u8) {
        self.difficulty = difficulty;
    }

    pub fn set_radius(&mut self, chunks: u8) {
        self.radius = i32::from(chunks).clamp(MIN_RADIUS, MAX_RADIUS);
    }

    pub fn output(&mut self) -> &mut Output {
        &mut self.out
    }

    pub fn tick(&mut self, world: &mut World, around: [f64; 2], sky_dim: u8) {
        self.now += 1;
        self.react_to_changes(world);
        self.press_plates(world);
        self.redstone_flush(world);
        self.run_scheduled(world);
        self.redstone_flush(world);
        let centre = ColumnPos {
            x: floor_double(around[0]) >> 4,
            z: floor_double(around[1]) >> 4,
        };
        let radius = self.radius;
        sample_random_blocks(
            world,
            centre,
            radius,
            &mut self.rng,
            &mut self.picks,
            |id| RANDOM_BLOCKS.contains(&id),
        );
        let mut picks = std::mem::take(&mut self.picks);
        for pos in picks.drain(..) {
            self.random_tick(world, pos, sky_dim);
        }
        self.picks = picks;
    }

    pub fn adopt_column(&mut self, world: &World, column: ColumnPos) {
        self.adopt_fires(world, column);
    }

    pub fn schedule(&mut self, pos: Pos, delay: u64) {
        let at = self.now + delay.max(1);
        if self.due.get(&pos).is_some_and(|&queued| queued <= at) {
            return;
        }
        self.due.insert(pos, at);
        self.queue.entry(at).or_default().push(pos);
    }

    fn react_to_changes(&mut self, world: &mut World) {
        let mut changes = std::mem::take(&mut self.changes);
        world.take_changes(&mut changes);
        for at in changes.drain(..) {
            self.redstone_around(at);
            for offset in NEIGHBOURS {
                let near = [at[0] + offset[0], at[1] + offset[1], at[2] + offset[2]];
                self.neighbour_changed(world, near);
            }
        }
        self.changes = changes;
    }

    fn neighbour_changed(&mut self, world: &mut World, at: Pos) {
        let Some(state) = state_at(world, at) else {
            return;
        };
        match state.id() {
            id if liquid::kind(id).is_some() => self.liquid_changed(world, at, state),
            id if falling::falls(id) => self.falling_changed(at),
            fire::FIRE => self.fire_changed(world, at),
            _ => {}
        }
    }

    fn run_scheduled(&mut self, world: &mut World) {
        let mut budget = MAX_SCHEDULED_PER_TICK;
        while let Some(entry) = self.queue.first_entry() {
            let at = *entry.key();
            if at > self.now {
                break;
            }
            for pos in entry.remove() {
                if self.due.get(&pos) != Some(&at) {
                    continue;
                }
                if budget == 0 {
                    self.due.insert(pos, self.now + 1);
                    self.queue.entry(self.now + 1).or_default().push(pos);
                    continue;
                }
                budget -= 1;
                self.due.remove(&pos);
                self.scheduled_tick(world, pos);
            }
        }
    }

    fn scheduled_tick(&mut self, world: &mut World, at: Pos) {
        let Some(state) = state_at(world, at) else {
            return;
        };
        match state.id() {
            id if liquid::kind(id).is_some() => self.liquid_tick(world, at, state),
            id if falling::falls(id) => self.falling_tick(world, at, state),
            fire::FIRE => self.fire_tick(world, at, state),
            id if redstone::ticks(id) => self.redstone_tick(world, at, state),
            _ => {}
        }
    }

    fn random_tick(&mut self, world: &mut World, at: Pos, sky_dim: u8) {
        let Some(state) = state_at(world, at) else {
            return;
        };
        match state.id() {
            id if leaves::is_leaves(id) => self.leaves_tick(world, at, state),
            _ if growth::grows(state.id()) => self.growth_tick(world, at, state, sky_dim),
            _ => {}
        }
    }

    fn put(&mut self, world: &mut World, at: Pos, state: BlockState) -> bool {
        world.set_block_lit(at[0], at[1], at[2], state, &mut self.out.dirty)
    }

    fn replace(&mut self, world: &mut World, at: Pos, old: BlockState, state: BlockState) -> bool {
        if !old.is_air() {
            self.out.broken.push((at, old));
        }
        self.put(world, at, state)
    }
}

pub fn sky_dimming(time_of_day: f64) -> u8 {
    let angle = mako_render::daylight::celestial_angle(time_of_day);
    let dark = (1.0 - ((angle * std::f32::consts::TAU).cos() * 2.0 + 0.2)).clamp(0.0, 1.0);
    (dark * 11.0) as u8
}

fn light_at(world: &World, at: Pos, sky_dim: u8) -> u8 {
    world
        .sky_light_at(at[0], at[1], at[2])
        .saturating_sub(sky_dim)
        .max(world.block_light_at(at[0], at[1], at[2]))
}

fn state_at(world: &World, at: Pos) -> Option<BlockState> {
    if !(0..mako_world::WORLD_HEIGHT).contains(&at[1]) {
        return None;
    }
    world.column(ColumnPos {
        x: at[0] >> 4,
        z: at[2] >> 4,
    })?;
    Some(world.block(at[0], at[1], at[2]))
}

fn sample_random_blocks(
    world: &World,
    centre: ColumnPos,
    radius: i32,
    rng: &mut Rng,
    picks: &mut Vec<Pos>,
    wanted: impl Fn(u16) -> bool,
) {
    picks.clear();
    for dz in -radius..=radius {
        for dx in -radius..=radius {
            let column = ColumnPos {
                x: centre.x + dx,
                z: centre.z + dz,
            };
            let Some(data) = world.column(column) else {
                continue;
            };
            for (sy, slot) in data.sections.iter().enumerate() {
                let Some(section) = slot.as_ref().filter(|section| !section.is_empty()) else {
                    continue;
                };
                for _ in 0..RANDOM_PICKS {
                    let bits = rng.next_u32();
                    let (lx, ly, lz) = (
                        (bits & 15) as usize,
                        ((bits >> 4) & 15) as usize,
                        ((bits >> 8) & 15) as usize,
                    );
                    if wanted(section.get(lx, ly, lz).id()) {
                        picks.push([
                            column.x * 16 + lx as i32,
                            sy as i32 * 16 + ly as i32,
                            column.z * 16 + lz as i32,
                        ]);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use mako_world::Column;

    use super::*;

    pub(super) const STONE: BlockState = BlockState::new(1, 0);

    pub(super) fn flat_world(floor_y: i32, half: i32) -> World {
        let mut world = World::new();
        for cx in -half..=half {
            for cz in -half..=half {
                world.insert_column(ColumnPos { x: cx, z: cz }, Column::empty());
            }
        }
        for x in -half * 16..half * 16 {
            for z in -half * 16..half * 16 {
                world.set_block(x, floor_y, z, STONE);
            }
        }
        world
    }

    pub(super) fn run(ticks: &mut BlockTicks, world: &mut World, count: u32) {
        for _ in 0..count {
            ticks.tick(world, [0.0, 0.0], 0);
        }
    }

    pub(super) fn ticks(world: &mut World) -> BlockTicks {
        ticks_for(world, 1)
    }

    pub(super) fn ticks_for(world: &mut World, generator: u32) -> BlockTicks {
        let mut ticks = BlockTicks::with_rng(Rng::new(7), generator);
        world.track_changes();
        ticks.out = Output::default();
        ticks
    }

    #[test]
    fn a_scheduled_tick_waits_for_its_delay_and_keeps_the_earliest_request() {
        let mut world = flat_world(60, 1);
        let mut ticks = ticks(&mut world);
        ticks.schedule([0, 61, 0], 5);
        ticks.schedule([0, 61, 0], 9);
        ticks.schedule([0, 61, 0], 3);
        assert_eq!(ticks.due.get(&[0, 61, 0]), Some(&3));
        for _ in 0..2 {
            ticks.tick(&mut world, [0.0, 0.0], 0);
        }
        assert_eq!(ticks.due.len(), 1);
        ticks.tick(&mut world, [0.0, 0.0], 0);
        assert!(ticks.due.is_empty());
    }

    #[test]
    fn the_scheduled_work_per_tick_is_bounded() {
        let mut world = flat_world(60, 1);
        let mut ticks = ticks(&mut world);
        for x in 0..(MAX_SCHEDULED_PER_TICK as i32 + 50) {
            ticks.schedule([x % 16, 61 + x / 16 % 4, x / 64], 1);
        }
        let queued = ticks.due.len();
        ticks.tick(&mut world, [0.0, 0.0], 0);
        assert_eq!(ticks.due.len(), queued - MAX_SCHEDULED_PER_TICK);
        ticks.tick(&mut world, [0.0, 0.0], 0);
        assert!(ticks.due.is_empty());
    }

    #[test]
    fn random_ticks_reach_as_far_as_the_view_distance() {
        let world = flat_world(60, 10);
        let mut ticks = BlockTicks::with_rng(Rng::new(5), 2);
        assert_eq!(ticks.radius, RANDOM_RADIUS);
        ticks.set_radius(8);
        assert_eq!(ticks.radius, 8);
        let mut picks = Vec::new();
        sample_random_blocks(
            &world,
            ColumnPos { x: 0, z: 0 },
            ticks.radius,
            &mut ticks.rng,
            &mut picks,
            |_| true,
        );
        let reach = picks
            .iter()
            .map(|pos| (pos[0] >> 4).abs().max((pos[2] >> 4).abs()))
            .max();
        assert_eq!(reach, Some(8));
        ticks.set_radius(0);
        assert_eq!(ticks.radius, MIN_RADIUS);
        ticks.set_radius(200);
        assert_eq!(ticks.radius, MAX_RADIUS);
        ticks.set_radius(64);
        assert_eq!(ticks.radius, 32);
    }

    #[test]
    fn random_picks_cover_three_cells_per_filled_section_near_the_centre_only() {
        let world = flat_world(60, 6);
        let mut rng = Rng::new(3);
        let mut picks = Vec::new();
        sample_random_blocks(
            &world,
            ColumnPos { x: 0, z: 0 },
            RANDOM_RADIUS,
            &mut rng,
            &mut picks,
            |_| true,
        );
        let sections = (2 * RANDOM_RADIUS + 1).pow(2) as usize;
        assert!(picks.len() <= sections * RANDOM_PICKS);
        assert!(picks.len() > sections);
        for pos in &picks {
            assert!((pos[0] >> 4).abs() <= RANDOM_RADIUS && (pos[2] >> 4).abs() <= RANDOM_RADIUS);
            assert!((48..64).contains(&pos[1]));
        }
        sample_random_blocks(
            &world,
            ColumnPos { x: 0, z: 0 },
            RANDOM_RADIUS,
            &mut rng,
            &mut picks,
            |id| id == 1,
        );
        assert!(!picks.is_empty());
        sample_random_blocks(
            &world,
            ColumnPos { x: 0, z: 0 },
            RANDOM_RADIUS,
            &mut rng,
            &mut picks,
            |id| id == 2,
        );
        assert!(picks.is_empty());
    }

    #[test]
    fn the_sky_dims_at_night_and_not_at_noon() {
        assert_eq!(sky_dimming(6000.0), 0);
        assert!(sky_dimming(18_000.0) >= 9);
    }
}
