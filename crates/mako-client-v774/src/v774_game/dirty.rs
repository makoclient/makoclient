//! The sections waiting for a new mesh, kept by column and nearest-first
//! around the camera's chunk without sorting or allocating every frame.

use std::ops::Range;

use mako_world::SectionPos;
use rustc_hash::FxHashMap;

/// Rings past this distance share the last bucket; their order is not worth
/// keeping when the camera is that far from them.
const MAX_RING: usize = 64;

#[derive(Default)]
pub struct DirtyQueue {
    /// The section y of the waiting sections, by column. Never an empty list.
    columns: FxHashMap<(i32, i32), Vec<i32>>,
    /// `rings[d]` holds the waiting columns `d` columns from `center`
    /// (Chebyshev distance, capped at `MAX_RING`). A column that no longer
    /// waits stays in its ring until `nearest` passes it.
    rings: Vec<Vec<(i32, i32)>>,
    center: (i32, i32),
    /// No ring below this index holds a waiting column.
    first: usize,
}

fn ring(center: (i32, i32), column: (i32, i32)) -> usize {
    let d = column.0.abs_diff(center.0).max(column.1.abs_diff(center.1));
    (d as usize).min(MAX_RING)
}

fn place(
    rings: &mut Vec<Vec<(i32, i32)>>,
    first: &mut usize,
    center: (i32, i32),
    column: (i32, i32),
) {
    let d = ring(center, column);
    if rings.len() <= d {
        rings.resize_with(d + 1, Vec::new);
    }
    rings[d].push(column);
    *first = (*first).min(d);
}

impl DirtyQueue {
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    pub fn len(&self) -> usize {
        self.columns.values().map(Vec::len).sum()
    }

    /// Whether a section of the column is still waiting for its mesh.
    pub fn has_column(&self, x: i32, z: i32) -> bool {
        self.columns.contains_key(&(x, z))
    }

    pub fn contains(&self, pos: SectionPos) -> bool {
        self.columns
            .get(&(pos.x, pos.z))
            .is_some_and(|ys| ys.contains(&pos.y))
    }

    pub fn insert(&mut self, pos: SectionPos) {
        let column = (pos.x, pos.z);
        let ys = self.columns.entry(column).or_default();
        let new = ys.is_empty();
        if !ys.contains(&pos.y) {
            ys.push(pos.y);
        }
        if new {
            place(&mut self.rings, &mut self.first, self.center, column);
        }
    }

    /// Every section of a column, from the lowest to the highest in `ys`.
    pub fn insert_column(&mut self, x: i32, z: i32, ys: Range<i32>) {
        if ys.is_empty() {
            return;
        }
        let waiting = self.columns.entry((x, z)).or_default();
        let new = waiting.is_empty();
        waiting.clear();
        waiting.extend(ys);
        if new {
            place(&mut self.rings, &mut self.first, self.center, (x, z));
        }
    }

    pub fn remove_column(&mut self, x: i32, z: i32) {
        self.columns.remove(&(x, z));
        self.forget_empty_rings();
    }

    /// Takes one section out of the queue; false when it was not waiting.
    pub fn take(&mut self, pos: SectionPos) -> bool {
        let column = (pos.x, pos.z);
        let Some(ys) = self.columns.get_mut(&column) else {
            return false;
        };
        let Some(at) = ys.iter().position(|&y| y == pos.y) else {
            return false;
        };
        ys.remove(at);
        if ys.is_empty() {
            self.columns.remove(&column);
            self.forget_empty_rings();
        }
        true
    }

    fn forget_empty_rings(&mut self) {
        if self.columns.is_empty() {
            self.clear();
        }
    }

    pub fn clear(&mut self) {
        self.columns.clear();
        for ring in &mut self.rings {
            ring.clear();
        }
        self.first = 0;
    }

    /// Moves the queue's center; columns are rebucketed only when the
    /// camera enters another chunk column.
    pub fn set_center(&mut self, center: (i32, i32)) {
        if center == self.center {
            return;
        }
        self.center = center;
        for ring in &mut self.rings {
            ring.clear();
        }
        self.first = self.rings.len();
        for &column in self.columns.keys() {
            place(&mut self.rings, &mut self.first, center, column);
        }
    }

    /// The waiting column nearest to the center.
    fn nearest(&mut self) -> Option<(i32, i32)> {
        while let Some(ring) = self.rings.get_mut(self.first) {
            while let Some(&column) = ring.last() {
                if self.columns.contains_key(&column) {
                    return Some(column);
                }
                ring.pop();
            }
            self.first += 1;
        }
        self.first = 0;
        None
    }

    /// A waiting section of the column nearest to the center, removed from the queue.
    pub fn pop(&mut self) -> Option<SectionPos> {
        let (x, z) = self.nearest()?;
        let ys = self.columns.get_mut(&(x, z))?;
        let y = ys.pop()?;
        if ys.is_empty() {
            self.columns.remove(&(x, z));
        }
        Some(SectionPos { x, y, z })
    }

    /// The waiting column nearest to the center with the y of its waiting sections, removed
    /// from the queue.
    pub fn pop_column(&mut self) -> Option<((i32, i32), Vec<i32>)> {
        let column = self.nearest()?;
        let ys = self.columns.remove(&column)?;
        Some((column, ys))
    }
}

/// Marks every section whose mesh reads light from a section the update
/// changed: the changed light section and its 26 neighbours (the mesher
/// pads each section with one cell from all of them). `light_ys` are the
/// section y coordinates the update's masks name; `loaded` says whether a
/// column is present; sections outside `min_y..min_y + sections` are skipped.
pub fn mark_light(
    queue: &mut DirtyQueue,
    chunk: (i32, i32),
    light_ys: impl IntoIterator<Item = i32>,
    sections: (i32, i32),
    loaded: impl Fn(i32, i32) -> bool,
) {
    let (min_y, count) = sections;
    let mut columns = [(0i32, 0i32, false); 9];
    for (i, column) in columns.iter_mut().enumerate() {
        let (dx, dz) = (i as i32 % 3 - 1, i as i32 / 3 - 1);
        let (x, z) = (chunk.0 + dx, chunk.1 + dz);
        *column = (x, z, loaded(x, z));
    }
    for y in light_ys {
        for sy in (y - 1).max(min_y)..=(y + 1).min(min_y + count - 1) {
            for &(x, z, present) in &columns {
                if present {
                    queue.insert(SectionPos { x, y: sy, z });
                }
            }
        }
    }
}

/// Marks a loaded column and its four sides. With `again`, when it was already loaded and now has
/// other contents, also the four columns diagonally across: their corners were built with the old
/// ones. After a first load the mesh pool sees to those. `loaded` and `sections` are as for
/// [`mark_light`].
pub fn mark_column(
    queue: &mut DirtyQueue,
    chunk: (i32, i32),
    again: bool,
    sections: (i32, i32),
    loaded: impl Fn(i32, i32) -> bool,
) {
    let (min_y, count) = sections;
    for dz in -1..=1 {
        for dx in -1..=1 {
            let (x, z) = (chunk.0 + dx, chunk.1 + dz);
            let diagonal = dx != 0 && dz != 0;
            if (again || !diagonal) && loaded(x, z) {
                queue.insert_column(x, z, min_y..min_y + count);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(x: i32, y: i32, z: i32) -> SectionPos {
        SectionPos { x, y, z }
    }

    fn drain(queue: &mut DirtyQueue) -> Vec<SectionPos> {
        std::iter::from_fn(|| queue.pop()).collect()
    }

    fn distance(center: (i32, i32), p: SectionPos) -> i32 {
        (p.x - center.0).abs().max((p.z - center.1).abs())
    }

    #[test]
    fn pops_nearest_columns_first_and_each_member_once() {
        let mut queue = DirtyQueue::default();
        queue.set_center((0, 0));
        for p in [pos(5, 0, 0), pos(0, 3, 0), pos(-2, 1, 1), pos(1, 0, -1)] {
            queue.insert(p);
        }
        queue.insert(pos(5, 0, 0));
        assert_eq!(queue.len(), 4);
        let order = drain(&mut queue);
        assert_eq!(order.len(), 4);
        let distances: Vec<i32> = order.iter().map(|p| distance((0, 0), *p)).collect();
        assert_eq!(distances, vec![0, 1, 2, 5]);
        assert!(queue.is_empty());
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn moving_the_center_reorders_the_members() {
        let mut queue = DirtyQueue::default();
        for x in -10..=10 {
            queue.insert(pos(x, 0, 0));
        }
        queue.set_center((10, 0));
        let order = drain(&mut queue);
        let xs: Vec<i32> = order.iter().map(|p| p.x).collect();
        assert_eq!(xs, (-10..=10).rev().collect::<Vec<_>>());
    }

    #[test]
    fn popping_part_way_then_inserting_nearer_sections_serves_them_next() {
        let mut queue = DirtyQueue::default();
        queue.insert(pos(3, 0, 0));
        queue.insert(pos(4, 0, 0));
        assert_eq!(queue.pop(), Some(pos(3, 0, 0)));
        queue.insert(pos(0, 0, 0));
        assert_eq!(queue.pop(), Some(pos(0, 0, 0)));
        assert_eq!(queue.pop(), Some(pos(4, 0, 0)));
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn far_sections_share_the_last_ring_and_still_pop() {
        let mut queue = DirtyQueue::default();
        queue.insert(pos(1000, 0, 0));
        queue.insert(pos(-5000, 2, 7));
        queue.insert(pos(2, 0, 0));
        assert_eq!(queue.pop(), Some(pos(2, 0, 0)));
        let mut rest = drain(&mut queue);
        rest.sort_by_key(|p| p.x);
        assert_eq!(rest, vec![pos(-5000, 2, 7), pos(1000, 0, 0)]);
    }

    #[test]
    fn removing_a_column_and_clearing_drop_members_everywhere() {
        let mut queue = DirtyQueue::default();
        for x in 0..4 {
            for y in 0..3 {
                queue.insert(pos(x, y, 0));
            }
        }
        queue.remove_column(1, 0);
        assert_eq!(queue.len(), 9);
        let order = drain(&mut queue);
        assert!(order.iter().all(|p| p.x != 1));
        assert_eq!(order.len(), 9);
        queue.insert(pos(0, 0, 0));
        queue.clear();
        assert!(queue.is_empty());
        assert_eq!(queue.pop(), None);
        queue.insert(pos(0, 0, 0));
        assert_eq!(queue.pop(), Some(pos(0, 0, 0)));
    }

    #[test]
    fn a_popped_section_can_be_queued_again() {
        let mut queue = DirtyQueue::default();
        queue.insert(pos(0, 0, 0));
        assert_eq!(queue.pop(), Some(pos(0, 0, 0)));
        queue.insert(pos(0, 0, 0));
        assert_eq!(queue.pop(), Some(pos(0, 0, 0)));
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn a_whole_column_replaces_what_waited_of_it() {
        let mut queue = DirtyQueue::default();
        queue.insert(pos(2, 3, 2));
        queue.insert_column(2, 2, -4..4);
        queue.insert_column(5, 5, 0..0);
        assert_eq!(queue.len(), 8);
        assert!(queue.has_column(2, 2));
        assert!(!queue.has_column(5, 5));
        // The highest section comes first.
        assert_eq!(queue.pop(), Some(pos(2, 3, 2)));
        assert_eq!(drain(&mut queue).len(), 7);
        assert!(!queue.has_column(2, 2));
    }

    #[test]
    fn a_column_pops_with_all_its_sections() {
        let mut queue = DirtyQueue::default();
        queue.insert(pos(3, 1, 0));
        queue.insert(pos(1, 7, 1));
        queue.insert(pos(1, 2, 1));
        assert!(queue.contains(pos(1, 7, 1)) && !queue.contains(pos(1, 7, 0)));
        assert_eq!(queue.pop_column(), Some(((1, 1), vec![7, 2])));
        assert!(!queue.contains(pos(1, 7, 1)));
        assert_eq!(queue.pop_column(), Some(((3, 0), vec![1])));
        assert_eq!(queue.pop_column(), None);
    }

    #[test]
    fn a_taken_section_does_not_pop() {
        let mut queue = DirtyQueue::default();
        queue.insert(pos(0, 0, 0));
        queue.insert(pos(0, 1, 0));
        queue.insert(pos(4, 1, 0));
        assert!(queue.take(pos(0, 0, 0)));
        assert!(!queue.take(pos(0, 0, 0)));
        assert!(!queue.take(pos(9, 0, 0)));
        assert!(queue.take(pos(0, 1, 0)));
        assert!(!queue.has_column(0, 0));
        // Queued again after its ring entry went stale.
        queue.insert(pos(0, 5, 0));
        assert_eq!(drain(&mut queue), vec![pos(0, 5, 0), pos(4, 1, 0)]);
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn removed_columns_do_not_come_back_when_the_center_moves() {
        let mut queue = DirtyQueue::default();
        for x in 0..4 {
            queue.insert(pos(x, 0, 0));
        }
        queue.remove_column(2, 0);
        queue.set_center((3, 0));
        let xs: Vec<i32> = drain(&mut queue).iter().map(|p| p.x).collect();
        assert_eq!(xs, vec![3, 1, 0]);
    }

    fn sorted(queue: &mut DirtyQueue) -> Vec<SectionPos> {
        let mut all = drain(queue);
        all.sort_by_key(|p| (p.x, p.y, p.z));
        all
    }

    #[test]
    fn light_marks_the_changed_sections_and_their_26_neighbours() {
        let mut queue = DirtyQueue::default();
        mark_light(&mut queue, (0, 0), [2], (-4, 24), |_, _| true);
        let all = sorted(&mut queue);
        assert_eq!(all.len(), 27);
        for x in -1..=1 {
            for y in 1..=3 {
                for z in -1..=1 {
                    assert!(all.contains(&pos(x, y, z)));
                }
            }
        }
    }

    #[test]
    fn light_skips_unloaded_columns_and_sections_outside_the_world() {
        let mut queue = DirtyQueue::default();
        // The light section below the world (y = -5) and the bottom section.
        mark_light(&mut queue, (3, 3), [-5, -4], (-4, 24), |x, z| {
            (x, z) == (3, 3) || (x, z) == (4, 3)
        });
        let all = sorted(&mut queue);
        assert_eq!(
            all,
            vec![pos(3, -4, 3), pos(3, -3, 3), pos(4, -4, 3), pos(4, -3, 3)]
        );
    }

    #[test]
    fn only_a_column_loaded_again_marks_the_diagonal_ones() {
        let marked = |again, loaded: fn(i32, i32) -> bool| {
            let mut queue = DirtyQueue::default();
            mark_column(&mut queue, (3, -2), again, (-4, 24), loaded);
            let mut columns: Vec<_> = std::iter::from_fn(|| queue.pop_column())
                .map(|(column, ys)| {
                    assert_eq!(ys, (-4..20).collect::<Vec<_>>());
                    column
                })
                .collect();
            columns.sort_unstable();
            columns
        };
        let sides = [(2, -2), (3, -3), (3, -2), (3, -1), (4, -2)];
        assert_eq!(marked(false, |_, _| true), sides);
        let all: Vec<_> = (2..=4)
            .flat_map(|x| (-3..=-1).map(move |z| (x, z)))
            .collect();
        assert_eq!(marked(true, |_, _| true), all);
        assert_eq!(
            marked(true, |x, z| x < 4 && z > -3),
            [(2, -2), (2, -1), (3, -2), (3, -1)]
        );
    }

    #[test]
    fn light_with_no_mask_bits_marks_nothing() {
        let mut queue = DirtyQueue::default();
        mark_light(&mut queue, (0, 0), [], (-4, 24), |_, _| true);
        assert!(queue.is_empty());
    }
}
