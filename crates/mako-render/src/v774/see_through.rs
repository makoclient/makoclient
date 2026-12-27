//! The order of the see-through faces inside a chunk section.
//!
//! See-through faces have to be drawn from far to near. Sections are drawn in that order anyway;
//! a section whose faces can lie over each other is sorted inside as well, on another thread, and
//! again when the camera has moved far enough to change the order. The real client shows the right
//! order after every step of 0.2 blocks (`1.21.11-shots-order/o_small`, oracle run 52122829433).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use glam::Vec3;

use crate::vertex::PackedVertex;

/// The camera moves this far, in blocks, before a near section is sorted again.
const STEP: f32 = 0.2;
/// Farther away the same move turns the view less: the step grows with this share of the distance.
const FAR_STEP: f32 = 0.03;
/// Sections handed to other threads per frame, the nearest first.
const JOBS_PER_FRAME: usize = 16;

struct Section {
    /// The faces in the order they were meshed.
    faces: Arc<[PackedVertex]>,
    min: Vec3,
    /// Where the camera was for the last order asked for.
    eye: Vec3,
    /// The number of the order in the vertex buffer. Older ones that arrive later are dropped.
    shown: u64,
}

struct Sorted {
    slot: u32,
    number: u64,
    faces: Vec<PackedVertex>,
}

pub(crate) struct SeeThrough {
    sections: HashMap<u32, Section>,
    done: (Sender<Sorted>, Receiver<Sorted>),
    /// Orders asked for so far, those of new meshes included.
    orders: u64,
    eye: Vec3,
    /// Sections that still need an order for this camera, the nearest first.
    waiting: VecDeque<u32>,
}

impl Default for SeeThrough {
    fn default() -> Self {
        Self {
            sections: HashMap::default(),
            done: channel(),
            orders: 0,
            eye: Vec3::ZERO,
            waiting: VecDeque::new(),
        }
    }
}

impl SeeThrough {
    /// Remembers the faces of a new mesh and returns them in order for the last known camera.
    pub fn insert(&mut self, slot: u32, min: Vec3, faces: &[PackedVertex]) -> Vec<PackedVertex> {
        self.orders += 1;
        let sorted = far_to_near(faces, self.eye - min);
        self.sections.insert(
            slot,
            Section {
                faces: faces.into(),
                min,
                eye: self.eye,
                shown: self.orders,
            },
        );
        sorted
    }

    pub fn remove(&mut self, slot: u32) {
        if !self.sections.is_empty() {
            self.sections.remove(&slot);
        }
    }

    /// Hands out the orders that are ready. One for a mesh that is gone is dropped, and so is one
    /// that a newer one has overtaken.
    pub fn take(&mut self, mut each: impl FnMut(u32, &[PackedVertex])) {
        if self.sections.is_empty() {
            return;
        }
        while let Ok(sorted) = self.done.1.try_recv() {
            if let Some(section) = self.sections.get_mut(&sorted.slot)
                && section.shown < sorted.number
            {
                section.shown = sorted.number;
                each(sorted.slot, &sorted.faces);
            }
        }
    }

    /// Sorts the visible sections again that the camera has moved enough for. `visible` goes from
    /// near to far.
    pub fn follow(&mut self, eye: Vec3, visible: impl Iterator<Item = u32>) {
        self.eye = eye;
        self.waiting.clear();
        if self.sections.is_empty() {
            return;
        }
        let sections = &self.sections;
        self.waiting
            .extend(visible.filter(|slot| sections.get(slot).is_some_and(|s| s.outdated(eye))));
        self.go_on();
    }

    /// Hands the next sections that wait for an order to other threads. `follow` does it once;
    /// a frame with the same camera and the same sections only has to call this.
    pub fn go_on(&mut self) {
        let mut jobs = 0;
        while jobs < JOBS_PER_FRAME
            && let Some(slot) = self.waiting.pop_front()
        {
            let Some(section) = self.sections.get_mut(&slot) else {
                continue;
            };
            section.eye = self.eye;
            self.orders += 1;
            let (faces, done) = (Arc::clone(&section.faces), self.done.0.clone());
            let (number, from) = (self.orders, self.eye - section.min);
            rayon::spawn(move || {
                let faces = far_to_near(&faces, from);
                let _ = done.send(Sorted {
                    slot,
                    number,
                    faces,
                });
            });
            jobs += 1;
        }
    }
}

#[cfg(test)]
impl SeeThrough {
    pub fn waits(&self) -> bool {
        !self.waiting.is_empty()
    }
}

impl Section {
    fn outdated(&self, eye: Vec3) -> bool {
        let near = eye.clamp(self.min, self.min + Vec3::splat(16.0));
        let step = STEP + FAR_STEP * near.distance(eye);
        self.eye.distance_squared(eye) >= step * step
    }
}

/// The quads ordered by the distance of their middle from `eye`, the farthest first. Quads at the
/// same distance keep their order.
fn far_to_near(faces: &[PackedVertex], eye: Vec3) -> Vec<PackedVertex> {
    let (quads, _) = faces.as_chunks::<4>();
    let mut order: Vec<(f32, u32)> = quads
        .iter()
        .zip(0..)
        .map(|(quad, index)| {
            let sum: Vec3 = quad.iter().map(|v| Vec3::from(v.model_position())).sum();
            ((sum * 0.25).distance_squared(eye), index)
        })
        .collect();
    order.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    order
        .iter()
        .flat_map(|&(_, index)| quads[index as usize])
        .collect()
}

/// Whether faces can lie over each other: not if they all lie in one plane, like the surface of a
/// lake.
pub(crate) fn overlap(lists: &[Vec<PackedVertex>]) -> bool {
    let mut corners = lists.iter().flatten().map(|v| {
        let v = v.unpack_model();
        [v.x, v.y, v.z]
    });
    let Some(first) = corners.next() else {
        return false;
    };
    let mut flat = [true; 3];
    for corner in corners {
        for axis in 0..3 {
            flat[axis] &= corner[axis] == first[axis];
        }
        if flat == [false; 3] {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vertex::{MODEL_BIAS, ModelVertexFields};

    /// An upright pane across z, `x` blocks from the section's west side.
    fn pane(x: u32, tile: u32) -> [PackedVertex; 4] {
        [[0, 0], [1, 0], [1, 1], [0, 1]].map(|[y, z]| {
            PackedVertex::pack_model(ModelVertexFields {
                x: x * 128 + MODEL_BIAS,
                y: y * 128 + MODEL_BIAS,
                z: z * 128 + MODEL_BIAS,
                u: 0,
                v: 0,
                tile,
                tint: 0,
                shade: 0,
                sky: 0,
                block: 0,
                ao: 0,
            })
        })
    }

    fn tiles(faces: &[PackedVertex]) -> Vec<u32> {
        faces
            .iter()
            .step_by(4)
            .map(|v| v.unpack_model().tile)
            .collect()
    }

    #[test]
    fn the_farthest_face_comes_first() {
        let faces = [pane(2, 2), pane(9, 9), pane(5, 5)].concat();
        let from = |x| tiles(&far_to_near(&faces, Vec3::new(x, 0.5, 0.5)));
        assert_eq!(from(-4.0), [9, 5, 2]);
        assert_eq!(from(20.0), [2, 5, 9]);
        assert_eq!(from(6.0), [2, 9, 5]);
        let same = [pane(4, 1), pane(4, 2), pane(4, 3)].concat();
        assert_eq!(tiles(&far_to_near(&same, Vec3::ZERO)), [1, 2, 3]);
    }

    #[test]
    fn only_faces_in_different_planes_need_an_order() {
        assert!(!overlap(&[]));
        assert!(!overlap(&[pane(4, 1).to_vec(), pane(4, 2).to_vec()]));
        assert!(overlap(&[pane(4, 1).to_vec(), pane(5, 2).to_vec()]));
    }

    fn wait(order: &mut SeeThrough) -> Vec<(u32, Vec<u32>)> {
        let mut out = Vec::new();
        for _ in 0..500 {
            order.take(|slot, faces| out.push((slot, tiles(faces))));
            if !out.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        out
    }

    #[test]
    fn a_section_is_sorted_again_once_the_camera_has_moved_enough() {
        let mut order = SeeThrough::default();
        order.follow(Vec3::new(-1.0, 0.5, 0.5), [].into_iter());
        let faces = [pane(0, 0), pane(3, 3)].concat();
        assert_eq!(tiles(&order.insert(7, Vec3::ZERO, &faces)), [3, 0]);
        order.follow(Vec3::new(-0.9, 0.5, 0.5), [7].into_iter());
        assert_eq!(order.sections[&7].eye.x, -1.0);
        order.follow(Vec3::new(9.0, 0.5, 0.5), [7, 8].into_iter());
        assert_eq!(wait(&mut order), [(7, vec![0, 3])]);
    }

    #[test]
    fn every_section_gets_its_order_while_the_camera_stands_still() {
        let mut order = SeeThrough::default();
        let faces = [pane(0, 0), pane(3, 3)].concat();
        order.follow(Vec3::new(-1.0, 0.5, 0.5), [].into_iter());
        for slot in 0..40 {
            order.insert(slot, Vec3::ZERO, &faces);
        }
        let mut sorted = [false; 40];
        let mut frame = |order: &mut SeeThrough| {
            std::thread::sleep(std::time::Duration::from_millis(2));
            order.take(|slot, faces| {
                assert_eq!(tiles(faces), [0, 3]);
                assert!(!std::mem::replace(&mut sorted[slot as usize], true));
            });
            sorted.iter().filter(|&&done| done).count()
        };
        order.follow(Vec3::new(9.0, 0.5, 0.5), 0..40);
        assert_eq!(order.waiting.len(), 40 - JOBS_PER_FRAME);
        order.go_on();
        order.go_on();
        assert!(order.waiting.is_empty());
        let asked = order.orders;
        order.go_on();
        assert_eq!(order.orders, asked);
        assert!((0..500).any(|_| frame(&mut order) == 40));
    }

    #[test]
    fn an_order_that_a_newer_one_has_overtaken_is_dropped() {
        let mut order = SeeThrough::default();
        let (old, new) = (
            [pane(0, 0), pane(3, 3)].concat(),
            [pane(3, 3), pane(0, 0)].concat(),
        );
        order.insert(7, Vec3::ZERO, &old);
        let mesh = order.sections[&7].shown;
        let arrive = |order: &mut SeeThrough, number: u64, faces: &[PackedVertex]| {
            let faces = faces.to_vec();
            let sorted = Sorted {
                slot: 7,
                number,
                faces,
            };
            order.done.0.send(sorted).unwrap();
            let mut used = None;
            order.take(|_, faces| used = Some(tiles(faces)));
            used
        };
        assert_eq!(arrive(&mut order, mesh + 2, &new), Some(vec![3, 0]));
        assert_eq!(arrive(&mut order, mesh + 1, &old), None);
        assert_eq!(arrive(&mut order, mesh + 3, &old), Some(vec![0, 3]));
    }

    #[test]
    fn the_order_of_a_replaced_mesh_is_dropped() {
        let mut order = SeeThrough::default();
        let faces = [pane(0, 0), pane(3, 3)].concat();
        order.insert(7, Vec3::ZERO, &faces);
        let old = order.sections[&7].shown;
        order.insert(7, Vec3::ZERO, &faces);
        let sorted = Sorted {
            slot: 7,
            number: old,
            faces,
        };
        order.done.0.send(sorted).unwrap();
        order.take(|_, _| panic!("an old order was used"));
        order.remove(7);
        assert!(order.sections.is_empty());
    }
}
