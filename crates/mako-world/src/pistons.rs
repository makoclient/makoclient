use crate::{BlockState, ColumnPos, SectionPos, WORLD_HEIGHT, World};

pub const PISTON: u16 = 33;
pub const STICKY_PISTON: u16 = 29;
pub const PISTON_HEAD: u16 = 34;
pub const PISTON_EXTENSION: u16 = 36;
pub const PUSH_LIMIT: usize = 12;
/// The client waits for a tick, moves by half a block in each of the next two and then puts the block down.
pub const MOVE_TICKS: u8 = 3;
const MAX_MOVING: usize = 1024;
const STICKY_HEAD: u8 = 8;
const EXTENDED: u8 = 8;
const DIRECTIONS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mobility {
    Normal,
    Destroy,
    Breaks,
    Blocked,
}

pub fn mobility(state: BlockState) -> Mobility {
    match state.id() {
        PISTON | STICKY_PISTON if state.meta() & 8 != 0 => Mobility::Blocked,
        7 | 34 | 36 | 49 | 90 | 119 | 120 | 145 | 166 => Mobility::Blocked,
        23 | 25 | 52 | 54 | 61 | 62 | 63 | 68 | 84 | 116 | 117 | 130 | 137 | 138 | 146 | 151
        | 154 | 158 | 176 | 177 | 178 => Mobility::Blocked,
        8..=11 | 18 | 51 | 92 | 161 => Mobility::Breaks,
        6
        | 26
        | 30
        | 31
        | 32
        | 37
        | 38
        | 39
        | 40
        | 50
        | 55
        | 59
        | 64
        | 65
        | 69
        | 70
        | 71
        | 72
        | 75
        | 76
        | 77
        | 78
        | 81
        | 83
        | 86
        | 91
        | 93
        | 94
        | 103
        | 104
        | 105
        | 106
        | 111
        | 115
        | 122
        | 127
        | 131
        | 132
        | 140
        | 141
        | 142
        | 143
        | 144
        | 147
        | 148
        | 149
        | 150
        | 175
        | 193..=197 => Mobility::Destroy,
        _ => Mobility::Normal,
    }
}

fn step(at: [i32; 3], facing: usize) -> [i32; 3] {
    let d = DIRECTIONS[facing];
    [at[0] + d[0], at[1] + d[1], at[2] + d[2]]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovingBlock {
    pub state: BlockState,
    pub from: [i32; 3],
    pub to: [i32; 3],
    age: u8,
}

impl MovingBlock {
    pub fn progress(&self, partial: f32) -> f32 {
        if self.age == 0 {
            return 0.0;
        }
        ((f32::from(self.age - 1) + partial) / f32::from(MOVE_TICKS - 1)).clamp(0.0, 1.0)
    }

    /// Whether a piston head is less than half a block away from its piston.
    pub fn near_piston(&self, partial: f32) -> bool {
        let out = step(self.from, usize::from(self.state.meta() & 7).min(5)) == self.to;
        let progress = self.progress(partial);
        if out { progress < 0.5 } else { progress >= 0.5 }
    }

    pub fn position(&self, partial: f32) -> [f32; 3] {
        let t = self.progress(partial);
        std::array::from_fn(|i| self.from[i] as f32 + (self.to[i] - self.from[i]) as f32 * t)
    }
}

#[derive(Debug, Default)]
pub struct MovingBlocks {
    items: Vec<MovingBlock>,
}

impl MovingBlocks {
    pub fn iter(&self) -> impl Iterator<Item = &MovingBlock> {
        self.items.iter()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }
}

impl World {
    fn is_loaded(&self, at: [i32; 3]) -> bool {
        (0..WORLD_HEIGHT).contains(&at[1])
            && self
                .column(ColumnPos {
                    x: at[0] >> 4,
                    z: at[2] >> 4,
                })
                .is_some()
    }

    fn put(&mut self, at: [i32; 3], state: BlockState, dirty: &mut Vec<SectionPos>) {
        self.set_block_lit(at[0], at[1], at[2], state, dirty);
    }

    fn start_moving(&mut self, state: BlockState, from: [i32; 3], to: [i32; 3]) {
        if self.moving.items.len() < MAX_MOVING {
            self.moving.items.push(MovingBlock {
                state,
                from,
                to,
                age: 0,
            });
        }
    }

    /// Runs a piston's Block Action on the client's own view of the world.
    /// Returns whether anything moved.
    pub fn piston_action(
        &mut self,
        at: [i32; 3],
        extend: bool,
        dirty: &mut Vec<SectionPos>,
    ) -> bool {
        let base = self.block(at[0], at[1], at[2]);
        if !matches!(base.id(), PISTON | STICKY_PISTON) || (base.meta() & 7) > 5 {
            return false;
        }
        let facing = usize::from(base.meta() & 7);
        if extend {
            self.piston_extend(at, base, facing, dirty)
        } else {
            self.piston_retract(at, base, facing, dirty)
        }
    }

    fn piston_extend(
        &mut self,
        at: [i32; 3],
        base: BlockState,
        facing: usize,
        dirty: &mut Vec<SectionPos>,
    ) -> bool {
        if base.meta() & EXTENDED != 0 {
            return false;
        }
        let mut line = Vec::with_capacity(PUSH_LIMIT);
        let mut cursor = step(at, facing);
        let mut crushed = None;
        loop {
            if !self.is_loaded(cursor) {
                return false;
            }
            let here = self.block(cursor[0], cursor[1], cursor[2]);
            if here.is_air() {
                break;
            }
            match mobility(here) {
                Mobility::Blocked => return false,
                Mobility::Destroy | Mobility::Breaks => {
                    crushed = Some(cursor);
                    break;
                }
                Mobility::Normal => {
                    if line.len() == PUSH_LIMIT {
                        return false;
                    }
                    line.push((cursor, here));
                }
            }
            cursor = step(cursor, facing);
        }
        if let Some(spot) = crushed {
            self.put(spot, BlockState::AIR, dirty);
        }
        for &(from, _) in &line {
            self.put(from, BlockState::AIR, dirty);
        }
        for &(from, state) in &line {
            let to = step(from, facing);
            self.put(to, BlockState::new(PISTON_EXTENSION, facing as u8), dirty);
            self.start_moving(state, from, to);
        }
        let head = step(at, facing);
        let sticky = if base.id() == STICKY_PISTON {
            STICKY_HEAD
        } else {
            0
        };
        self.put(head, BlockState::new(PISTON_EXTENSION, facing as u8), dirty);
        self.start_moving(
            BlockState::new(PISTON_HEAD, facing as u8 | sticky),
            at,
            head,
        );
        self.put(
            at,
            BlockState::new(base.id(), base.meta() | EXTENDED),
            dirty,
        );
        true
    }

    fn piston_retract(
        &mut self,
        at: [i32; 3],
        base: BlockState,
        facing: usize,
        dirty: &mut Vec<SectionPos>,
    ) -> bool {
        let head = step(at, facing);
        let here = self.block(head[0], head[1], head[2]);
        if base.meta() & EXTENDED == 0 && here.id() != PISTON_HEAD {
            return false;
        }
        self.put(at, BlockState::new(base.id(), base.meta() & 7), dirty);
        if here.id() != PISTON_HEAD || usize::from(here.meta() & 7) != facing {
            return true;
        }
        self.start_moving(here, head, at);
        let pulled = step(head, facing);
        let next = self.block(pulled[0], pulled[1], pulled[2]);
        if base.id() == STICKY_PISTON
            && !next.is_air()
            && self.is_loaded(pulled)
            && mobility(next) == Mobility::Normal
        {
            self.put(pulled, BlockState::AIR, dirty);
            self.put(head, BlockState::new(PISTON_EXTENSION, facing as u8), dirty);
            self.start_moving(next, pulled, head);
        } else {
            self.put(head, BlockState::AIR, dirty);
        }
        true
    }

    pub fn tick_moving(&mut self, dirty: &mut Vec<SectionPos>) {
        if self.moving.items.is_empty() {
            return;
        }
        let mut items = std::mem::take(&mut self.moving.items);
        items.retain_mut(|moving| {
            moving.age += 1;
            if moving.age < MOVE_TICKS {
                return true;
            }
            let [x, y, z] = moving.to;
            let there = self.block(x, y, z);
            if there.is_air() || there.id() == PISTON_EXTENSION {
                self.put(moving.to, moving.state, dirty);
            }
            false
        });
        items.append(&mut self.moving.items);
        self.moving.items = items;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Column;

    const STONE: BlockState = BlockState::new(1, 0);
    const Y: i32 = 70;

    fn world() -> World {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world
    }

    fn piston(world: &mut World, id: u16, line: &[BlockState]) {
        world.set_block(0, Y, 0, BlockState::new(id, 5));
        for (i, &state) in line.iter().enumerate() {
            world.set_block(1 + i as i32, Y, 0, state);
        }
    }

    fn finish(world: &mut World) -> Vec<SectionPos> {
        let mut dirty = Vec::new();
        for _ in 0..MOVE_TICKS {
            world.tick_moving(&mut dirty);
        }
        dirty
    }

    #[test]
    fn extending_slides_the_line_one_block_after_a_tick() {
        let mut world = world();
        piston(&mut world, PISTON, &[STONE, STONE]);
        let mut dirty = Vec::new();
        assert!(world.piston_action([0, Y, 0], true, &mut dirty));
        assert_eq!(world.block(0, Y, 0), BlockState::new(PISTON, 5 | 8));
        assert!(world.block(1, Y, 0).id() == PISTON_EXTENSION);
        assert!(world.block(2, Y, 0).id() == PISTON_EXTENSION);
        assert!(world.block(3, Y, 0).id() == PISTON_EXTENSION);
        let slide: Vec<_> = world
            .moving
            .iter()
            .filter(|m| m.state == STONE)
            .map(|m| m.position(0.0))
            .collect();
        assert_eq!(slide, [[1.0, Y as f32, 0.0], [2.0, Y as f32, 0.0]]);
        world.tick_moving(&mut dirty);
        world.tick_moving(&mut dirty);
        let half: Vec<_> = world
            .moving
            .iter()
            .filter(|m| m.state == STONE)
            .map(|m| m.position(0.0)[0])
            .collect();
        assert_eq!(half, [1.5, 2.5]);
        let later = world.moving.iter().next().unwrap().position(0.5)[0];
        assert_eq!(later, 1.75);
        world.tick_moving(&mut dirty);
        assert!(world.moving.is_empty());
        assert_eq!(world.block(1, Y, 0), BlockState::new(PISTON_HEAD, 5));
        assert_eq!(world.block(2, Y, 0), STONE);
        assert_eq!(world.block(3, Y, 0), STONE);
    }

    #[test]
    fn a_sticky_piston_head_carries_the_sticky_bit() {
        let mut world = world();
        piston(&mut world, STICKY_PISTON, &[]);
        assert!(world.piston_action([0, Y, 0], true, &mut Vec::new()));
        finish(&mut world);
        assert_eq!(world.block(1, Y, 0), BlockState::new(PISTON_HEAD, 5 | 8));
    }

    #[test]
    fn nothing_moves_when_the_line_is_blocked_or_too_long() {
        for line in [
            vec![STONE, BlockState::new(49, 0)],
            vec![STONE; PUSH_LIMIT + 1],
        ] {
            let mut world = world();
            piston(&mut world, PISTON, &line);
            assert!(!world.piston_action([0, Y, 0], true, &mut Vec::new()));
            assert_eq!(world.block(0, Y, 0), BlockState::new(PISTON, 5));
            assert!(world.moving.is_empty());
            assert_eq!(world.block(1, Y, 0), STONE);
        }
        let mut world = world();
        piston(&mut world, PISTON, &[STONE; PUSH_LIMIT]);
        assert!(world.piston_action([0, Y, 0], true, &mut Vec::new()));
        assert_eq!(world.moving.len(), PUSH_LIMIT + 1);
    }

    #[test]
    fn fragile_blocks_are_crushed_at_the_end_of_the_line() {
        let mut world = world();
        piston(&mut world, PISTON, &[STONE, BlockState::new(38, 0), STONE]);
        assert!(world.piston_action([0, Y, 0], true, &mut Vec::new()));
        finish(&mut world);
        assert_eq!(world.block(2, Y, 0), STONE);
        assert_eq!(world.block(3, Y, 0), STONE);
    }

    #[test]
    fn a_second_action_for_the_same_move_changes_nothing() {
        let mut world = world();
        piston(&mut world, PISTON, &[STONE]);
        assert!(world.piston_action([0, Y, 0], true, &mut Vec::new()));
        assert!(!world.piston_action([0, Y, 0], true, &mut Vec::new()));
        assert_eq!(world.moving.len(), 2);
    }

    #[test]
    fn retracting_a_sticky_piston_pulls_the_block_back() {
        let mut world = world();
        piston(&mut world, STICKY_PISTON, &[STONE]);
        world.piston_action([0, Y, 0], true, &mut Vec::new());
        finish(&mut world);
        assert!(world.piston_action([0, Y, 0], false, &mut Vec::new()));
        assert_eq!(world.block(0, Y, 0), BlockState::new(STICKY_PISTON, 5));
        assert_eq!(world.block(1, Y, 0).id(), PISTON_EXTENSION);
        assert!(world.block(2, Y, 0).is_air());
        let pulled = world.moving.iter().find(|m| m.state == STONE).unwrap();
        assert_eq!(pulled.position(0.0)[0], 2.0);
        finish(&mut world);
        assert_eq!(world.block(1, Y, 0), STONE);
    }

    #[test]
    fn retracting_a_plain_piston_leaves_the_block_and_removes_the_head() {
        let mut world = world();
        piston(&mut world, PISTON, &[STONE]);
        world.piston_action([0, Y, 0], true, &mut Vec::new());
        finish(&mut world);
        assert!(world.piston_action([0, Y, 0], false, &mut Vec::new()));
        assert!(world.block(1, Y, 0).is_air());
        assert_eq!(world.block(2, Y, 0), STONE);
        let head: Vec<_> = world.moving.iter().collect();
        assert_eq!(head.len(), 1);
        assert_eq!(
            (head[0].state.id(), head[0].from, head[0].to),
            (PISTON_HEAD, [1, Y, 0], [0, Y, 0])
        );
        finish(&mut world);
        assert!(world.moving.is_empty());
        assert_eq!(world.block(0, Y, 0).id(), PISTON);
        assert!(!world.piston_action([0, Y, 0], false, &mut Vec::new()));
    }

    #[test]
    fn a_block_the_server_already_replaced_is_not_overwritten() {
        let mut world = world();
        piston(&mut world, PISTON, &[STONE]);
        world.piston_action([0, Y, 0], true, &mut Vec::new());
        world.set_block(2, Y, 0, BlockState::new(5, 0));
        finish(&mut world);
        assert_eq!(world.block(2, Y, 0), BlockState::new(5, 0));
    }

    #[test]
    fn unloaded_cells_stop_the_push() {
        let mut world = world();
        world.set_block(15, Y, 0, BlockState::new(PISTON, 5));
        world.set_block(16, Y, 0, STONE);
        assert!(!world.piston_action([15, Y, 0], true, &mut Vec::new()));
    }
}
