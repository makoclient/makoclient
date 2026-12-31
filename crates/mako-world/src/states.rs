use std::cell::OnceCell;
use std::ops::{Deref, Index, Range, RangeFull};
use std::sync::Arc;

use crate::{BlockState, SECTION_SIZE, SECTION_VOLUME};

const FEW: usize = 16;
const MANY: usize = 256;
const HASH_SLOTS: usize = 512;

#[derive(Debug, Clone)]
pub(crate) struct Few {
    palette: [BlockState; FEW],
    used: u8,
    cells: [u8; SECTION_VOLUME / 2],
}

#[derive(Debug, Clone)]
pub(crate) struct Many {
    palette: [BlockState; MANY],
    used: u16,
    cells: [u8; SECTION_VOLUME],
}

/// The blocks of one section in the smallest form that holds them: one state for all cells,
/// 4 or 8 bits per cell into a palette, or every state written out. The palette comes first
/// in its allocation and an index always fits it, so a lookup has no extra bounds check.
/// Changes add to the palette and never take from it; a full palette is packed again.
#[derive(Debug, Clone)]
pub(crate) enum States {
    One(BlockState),
    Few(Arc<Few>),
    Many(Arc<Many>),
    All(Arc<[BlockState; SECTION_VOLUME]>),
}

fn write_nibble(cells: &mut [u8; SECTION_VOLUME / 2], index: usize, slot: u8) {
    let shift = (index & 1) * 4;
    let byte = &mut cells[index >> 1];
    *byte = (*byte & !(15 << shift)) | (slot << shift);
}

fn slot_for(palette: &[BlockState], used: usize, state: BlockState) -> Option<usize> {
    palette[..used]
        .iter()
        .position(|known| *known == state)
        .or_else(|| (used < palette.len()).then_some(used))
}

impl States {
    pub(crate) fn pack(row_at: impl Fn(usize) -> [BlockState; SECTION_SIZE]) -> (Self, u16) {
        let mut palette = Palette::new();
        let mut cells = [0u8; SECTION_VOLUME];
        let mut last = row_at(0)[0];
        let mut slot = palette.slot(last).unwrap_or(0);
        let mut air = 0usize;
        let rows = cells.as_chunks_mut::<SECTION_SIZE>().0;
        for (row, out) in rows.iter_mut().enumerate() {
            let states = row_at(row);
            if states.iter().fold(0, |diff, s| diff | (s.0 ^ last.0)) == 0 {
                out.fill(slot);
                air += if last.is_air() { SECTION_SIZE } else { 0 };
                continue;
            }
            for (cell, state) in out.iter_mut().zip(states) {
                if state != last {
                    let Some(found) = palette.slot(state) else {
                        return Self::all(row_at);
                    };
                    (last, slot) = (state, found);
                }
                *cell = slot;
                air += usize::from(state.is_air());
            }
        }
        (palette.finish(last, &cells), (SECTION_VOLUME - air) as u16)
    }

    fn all(row_at: impl Fn(usize) -> [BlockState; SECTION_SIZE]) -> (Self, u16) {
        let mut states = Box::new([BlockState::AIR; SECTION_VOLUME]);
        let rows = states.as_chunks_mut::<SECTION_SIZE>().0;
        for (row, out) in rows.iter_mut().enumerate() {
            *out = row_at(row);
        }
        let non_air = states.iter().filter(|state| !state.is_air()).count() as u16;
        (Self::All(Arc::from(states)), non_air)
    }

    #[inline]
    pub(crate) fn at(&self, index: usize) -> &BlockState {
        match self {
            Self::Few(few) => {
                let slot = (few.cells[index >> 1] >> ((index & 1) * 4)) & 15;
                &few.palette[usize::from(slot)]
            }
            Self::Many(many) => &many.palette[usize::from(many.cells[index])],
            Self::One(state) => state,
            Self::All(states) => &states[index],
        }
    }

    pub(crate) fn set(&mut self, index: usize, state: BlockState) {
        match self {
            Self::One(current) => {
                let mut few = Few {
                    palette: [BlockState::AIR; FEW],
                    used: 2,
                    cells: [0; SECTION_VOLUME / 2],
                };
                few.palette[0] = *current;
                few.palette[1] = state;
                write_nibble(&mut few.cells, index, 1);
                *self = Self::Few(Arc::new(few));
                return;
            }
            Self::Few(few) => {
                if let Some(slot) = slot_for(&few.palette, usize::from(few.used), state) {
                    let few = Arc::make_mut(few);
                    few.palette[slot] = state;
                    few.used = few.used.max(slot as u8 + 1);
                    write_nibble(&mut few.cells, index, slot as u8);
                    return;
                }
            }
            Self::Many(many) => {
                if let Some(slot) = slot_for(&many.palette, usize::from(many.used), state) {
                    let many = Arc::make_mut(many);
                    many.palette[slot] = state;
                    many.used = many.used.max(slot as u16 + 1);
                    many.cells[index] = slot as u8;
                    return;
                }
            }
            Self::All(states) => {
                Arc::make_mut(states)[index] = state;
                return;
            }
        }
        let mut states = Box::new([BlockState::AIR; SECTION_VOLUME]);
        self.copy_to(&mut states);
        states[index] = state;
        let rows = states.as_chunks::<SECTION_SIZE>().0;
        *self = Self::pack(|row| rows[row]).0;
    }

    pub(crate) fn row(&self, start: usize) -> [BlockState; SECTION_SIZE] {
        match self {
            Self::One(state) => [*state; SECTION_SIZE],
            Self::Few(few) => {
                let mut bytes = [0u8; SECTION_SIZE / 2];
                bytes.copy_from_slice(&few.cells[start >> 1..(start >> 1) + SECTION_SIZE / 2]);
                let packed = u64::from_le_bytes(bytes);
                let state = |x: usize| few.palette[((packed >> (x * 4)) & 15) as usize];
                if packed == (packed & 15) * 0x1111_1111_1111_1111 {
                    [state(0); SECTION_SIZE]
                } else {
                    std::array::from_fn(state)
                }
            }
            Self::Many(many) => {
                let cells = &many.cells[start..start + SECTION_SIZE];
                std::array::from_fn(|x| many.palette[usize::from(cells[x])])
            }
            Self::All(states) => {
                let mut out = [BlockState::AIR; SECTION_SIZE];
                out.copy_from_slice(&states[start..start + SECTION_SIZE]);
                out
            }
        }
    }

    pub(crate) fn copy_to(&self, out: &mut [BlockState; SECTION_VOLUME]) {
        let rows = out.as_chunks_mut::<SECTION_SIZE>().0;
        for (row, out) in rows.iter_mut().enumerate() {
            *out = self.row(row * SECTION_SIZE);
        }
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::One(a), Self::One(b)) => return a == b,
            (Self::Few(a), Self::Few(b)) if Arc::ptr_eq(a, b) => return true,
            (Self::Many(a), Self::Many(b)) if Arc::ptr_eq(a, b) => return true,
            (Self::All(a), Self::All(b)) if Arc::ptr_eq(a, b) => return true,
            _ => {}
        }
        (0..SECTION_VOLUME)
            .step_by(SECTION_SIZE)
            .all(|start| self.row(start) == other.row(start))
    }

    pub(crate) fn may_contain(&self, mut wanted: impl FnMut(BlockState) -> bool) -> bool {
        let known: &[BlockState] = match self {
            Self::One(state) => std::slice::from_ref(state),
            Self::Few(few) => &few.palette[..usize::from(few.used)],
            Self::Many(many) => &many.palette[..usize::from(many.used)],
            Self::All(states) => &states[..],
        };
        known.iter().any(|state| wanted(*state))
    }

    pub(crate) fn iter(&self) -> BlockIter<'_> {
        BlockIter {
            states: self,
            row: [BlockState::AIR; SECTION_SIZE],
            next: 0,
        }
    }
}

struct Palette {
    states: [BlockState; MANY],
    used: usize,
    slots: [u16; HASH_SLOTS],
}

impl Palette {
    fn new() -> Self {
        Self {
            states: [BlockState::AIR; MANY],
            used: 0,
            slots: [0; HASH_SLOTS],
        }
    }

    fn slot(&mut self, state: BlockState) -> Option<u8> {
        let mut at = usize::from(state.0.wrapping_mul(0x9E37) >> 7);
        loop {
            match self.slots[at] {
                0 if self.used == MANY => return None,
                0 => {
                    self.states[self.used] = state;
                    self.used += 1;
                    self.slots[at] = self.used as u16;
                    return Some((self.used - 1) as u8);
                }
                slot if self.states[usize::from(slot) - 1] == state => {
                    return Some((slot - 1) as u8);
                }
                _ => at = (at + 1) % HASH_SLOTS,
            }
        }
    }

    fn finish(&self, last: BlockState, cells: &[u8; SECTION_VOLUME]) -> States {
        if self.used == 1 {
            return States::One(last);
        }
        if self.used > FEW {
            return States::Many(Arc::new(Many {
                palette: self.states,
                used: self.used as u16,
                cells: *cells,
            }));
        }
        let mut few = Few {
            palette: [BlockState::AIR; FEW],
            used: self.used as u8,
            cells: [0; SECTION_VOLUME / 2],
        };
        few.palette.copy_from_slice(&self.states[..FEW]);
        for (byte, pair) in few.cells.iter_mut().zip(cells.as_chunks::<2>().0) {
            *byte = pair[0] | (pair[1] << 4);
        }
        States::Few(Arc::new(few))
    }
}

/// A view of a section's blocks as one flat array. Indexing one cell and iterating read the
/// packed form directly; anything that needs a slice writes all states out once per view.
/// `Section::row`, `Section::states` and `Section::copy_states` are cheaper for whole sections.
#[derive(Debug)]
pub struct Blocks<'a> {
    states: &'a States,
    flat: OnceCell<Box<[BlockState; SECTION_VOLUME]>>,
}

impl<'a> Blocks<'a> {
    pub(crate) fn new(states: &'a States) -> Self {
        Self {
            states,
            flat: OnceCell::new(),
        }
    }
}

impl Deref for Blocks<'_> {
    type Target = [BlockState; SECTION_VOLUME];

    fn deref(&self) -> &Self::Target {
        match self.states {
            States::All(states) => states,
            packed => self.flat.get_or_init(|| {
                let mut flat = Box::new([BlockState::AIR; SECTION_VOLUME]);
                packed.copy_to(&mut flat);
                flat
            }),
        }
    }
}

impl Index<usize> for Blocks<'_> {
    type Output = BlockState;

    #[inline]
    fn index(&self, index: usize) -> &BlockState {
        self.states.at(index)
    }
}

impl Index<Range<usize>> for Blocks<'_> {
    type Output = [BlockState];

    fn index(&self, range: Range<usize>) -> &[BlockState] {
        &self.deref()[range]
    }
}

impl Index<RangeFull> for Blocks<'_> {
    type Output = [BlockState];

    fn index(&self, _: RangeFull) -> &[BlockState] {
        self.deref()
    }
}

impl<'a> IntoIterator for Blocks<'a> {
    type Item = BlockState;
    type IntoIter = BlockIter<'a>;

    fn into_iter(self) -> BlockIter<'a> {
        self.states.iter()
    }
}

/// The states of a section in index order.
#[derive(Debug, Clone)]
pub struct BlockIter<'a> {
    states: &'a States,
    row: [BlockState; SECTION_SIZE],
    next: usize,
}

impl Iterator for BlockIter<'_> {
    type Item = BlockState;

    #[inline]
    fn next(&mut self) -> Option<BlockState> {
        if self.next == SECTION_VOLUME {
            return None;
        }
        let x = self.next % SECTION_SIZE;
        if x == 0 {
            self.row = self.states.row(self.next);
        }
        self.next += 1;
        Some(self.row[x])
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = SECTION_VOLUME - self.next;
        (left, Some(left))
    }
}

impl ExactSizeIterator for BlockIter<'_> {}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(f: impl Fn(usize) -> u16) -> Box<[BlockState; SECTION_VOLUME]> {
        Box::new(std::array::from_fn(|index| BlockState(f(index))))
    }

    fn packed(states: &[BlockState; SECTION_VOLUME]) -> (States, u16) {
        States::pack(|row| states.as_chunks::<SECTION_SIZE>().0[row])
    }

    fn assert_same(states: &States, wanted: &[BlockState; SECTION_VOLUME]) {
        for (index, state) in wanted.iter().enumerate() {
            assert_eq!(states.at(index), state, "cell {index}");
        }
        assert!(states.iter().eq(wanted.iter().copied()));
        assert_eq!(states.iter().len(), SECTION_VOLUME);
        let mut out = Box::new([BlockState::AIR; SECTION_VOLUME]);
        states.copy_to(&mut out);
        assert!(out[..] == wanted[..]);
        let view = Blocks::new(states);
        assert_eq!(view[77], wanted[77]);
        assert!(view[160..176] == wanted[160..176]);
        assert!(view[..] == wanted[..]);
        assert!(view.into_iter().eq(wanted.iter().copied()));
    }

    #[test]
    fn every_form_gives_back_what_went_in() {
        let one = flat(|_| 16);
        let (states, non_air) = packed(&one);
        assert!(matches!(states, States::One(BlockState(16))));
        assert_eq!(usize::from(non_air), SECTION_VOLUME);
        assert_same(&states, &one);

        let few = flat(|index| (index as u16 / 5 % 16) * 16);
        let (states, non_air) = packed(&few);
        assert!(matches!(&states, States::Few(few) if few.used == 16));
        let air = few.iter().filter(|state| state.is_air()).count();
        assert_eq!(usize::from(non_air), SECTION_VOLUME - air);
        assert_same(&states, &few);

        let many = flat(|index| index as u16 % 256 * 17);
        let (states, _) = packed(&many);
        assert!(matches!(&states, States::Many(many) if many.used == 256));
        assert_same(&states, &many);

        let all = flat(|index| index as u16 % 257);
        let (states, non_air) = packed(&all);
        assert!(matches!(states, States::All(_)));
        let air = all.iter().filter(|state| state.is_air()).count();
        assert_eq!(usize::from(non_air), SECTION_VOLUME - air);
        assert_same(&states, &all);
    }

    #[test]
    fn changes_match_a_flat_array_in_every_form() {
        let mut wanted = flat(|_| 0);
        let mut states = States::One(BlockState::AIR);
        let mut seed = 0x9E37_79B9u32;
        for (kinds, changes) in [(3, 200), (16, 600), (40, 900), (400, 3000), (2, 5000)] {
            for _ in 0..changes {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let index = seed as usize % SECTION_VOLUME;
                let state = BlockState((seed >> 16) as u16 % kinds * 7);
                states.set(index, state);
                wanted[index] = state;
            }
            assert_same(&states, &wanted);
        }
    }

    #[test]
    fn a_full_palette_forgets_states_that_are_gone() {
        let (mut states, _) = packed(&flat(|index| index as u16 % 16));
        let before = states.clone();
        for index in (3..SECTION_VOLUME).step_by(16) {
            states.set(index, BlockState(4));
        }
        states.set(0, BlockState(900));
        assert!(matches!(states, States::Few(_)));
        assert_eq!(*states.at(0), BlockState(900));
        assert!(!states.may_contain(|state| state == BlockState(3)));
        assert_eq!(*before.at(3), BlockState(3));
        states.set(1, BlockState(901));
        assert!(matches!(states, States::Many(_)));
        assert_eq!(
            (*states.at(0), *states.at(1)),
            (BlockState(900), BlockState(901))
        );
    }
}
