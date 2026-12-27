//! The sections waiting for a new mesh, kept nearest-first around the
//! camera's chunk without sorting or allocating every frame.

use mako_world::SectionPos;
use rustc_hash::FxHashSet;

/// Rings past this distance share the last bucket; their order is not worth
/// keeping when the camera is that far from them.
const MAX_RING: usize = 64;

#[derive(Default)]
pub struct DirtyQueue {
    members: FxHashSet<SectionPos>,
    /// `rings[d]` holds the members whose column is `d` columns from
    /// `center` (Chebyshev distance, capped at `MAX_RING`).
    rings: Vec<Vec<SectionPos>>,
    center: (i32, i32),
    /// No ring below this index holds a member.
    first: usize,
    scratch: Vec<SectionPos>,
}

fn ring(center: (i32, i32), pos: SectionPos) -> usize {
    let d = (pos.x - center.0)
        .unsigned_abs()
        .max((pos.z - center.1).unsigned_abs());
    (d as usize).min(MAX_RING)
}

impl DirtyQueue {
    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.members.len()
    }

    /// Whether a section of the column is still waiting for its mesh.
    pub fn has_column(&self, x: i32, z: i32) -> bool {
        self.members.iter().any(|pos| pos.x == x && pos.z == z)
    }

    pub fn insert(&mut self, pos: SectionPos) {
        if !self.members.insert(pos) {
            return;
        }
        self.push(pos);
    }

    fn push(&mut self, pos: SectionPos) {
        let d = ring(self.center, pos);
        if self.rings.len() <= d {
            self.rings.resize_with(d + 1, Vec::new);
        }
        self.rings[d].push(pos);
        self.first = self.first.min(d);
    }

    pub fn clear(&mut self) {
        self.members.clear();
        for ring in &mut self.rings {
            ring.clear();
        }
        self.first = 0;
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&SectionPos) -> bool) {
        self.members.retain(|pos| keep(pos));
        for ring in &mut self.rings {
            ring.retain(|pos| keep(pos));
        }
    }

    /// Moves the queue's center; members are rebucketed only when the
    /// camera enters another chunk column.
    pub fn set_center(&mut self, center: (i32, i32)) {
        if center == self.center {
            return;
        }
        self.center = center;
        let mut moved = std::mem::take(&mut self.scratch);
        for ring in &mut self.rings {
            moved.append(ring);
        }
        self.first = self.rings.len();
        for pos in moved.drain(..) {
            self.push(pos);
        }
        self.scratch = moved;
    }

    /// The member nearest to the center, removed from the queue.
    pub fn pop(&mut self) -> Option<SectionPos> {
        while let Some(ring) = self.rings.get_mut(self.first) {
            if let Some(pos) = ring.pop() {
                self.members.remove(&pos);
                return Some(pos);
            }
            self.first += 1;
        }
        self.first = 0;
        None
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
    fn retain_and_clear_drop_members_everywhere() {
        let mut queue = DirtyQueue::default();
        for x in 0..4 {
            for y in 0..3 {
                queue.insert(pos(x, y, 0));
            }
        }
        queue.retain(|p| p.x != 1);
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
    fn light_with_no_mask_bits_marks_nothing() {
        let mut queue = DirtyQueue::default();
        mark_light(&mut queue, (0, 0), [], (-4, 24), |_, _| true);
        assert!(queue.is_empty());
    }
}
