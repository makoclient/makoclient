use glam::Vec3;

use crate::mesher::FACE_SLOTS;

pub const ALL_FACES: u8 = 0x7F;
const MARGIN: f32 = 1e-3;

pub const PASS_SLOT_ORDER: [[usize; FACE_SLOTS]; 3] = [
    [1, 4, 2, 0, 6, 5, 3],
    [0, 1, 2, 3, 4, 5, 6],
    [0, 1, 2, 3, 4, 5, 6],
];

pub const fn layout_position(pass: usize, slot: usize) -> usize {
    let mut at = 0;
    while at < FACE_SLOTS {
        if PASS_SLOT_ORDER[pass][at] == slot {
            return at;
        }
        at += 1;
    }
    FACE_SLOTS
}

pub fn layout_mask(pass: usize, mask: u8) -> u8 {
    PASS_SLOT_ORDER[pass]
        .iter()
        .enumerate()
        .filter(|&(_, &slot)| mask >> slot & 1 != 0)
        .fold(0, |out, (position, _)| out | (1 << position))
}

pub fn facing_mask(eye: Vec3, min: Vec3, max: Vec3) -> u8 {
    let mut mask = 1 << 6;
    if eye.y > min.y - MARGIN {
        mask |= 1;
    }
    if eye.y < max.y + MARGIN {
        mask |= 1 << 1;
    }
    if eye.z < max.z + MARGIN {
        mask |= 1 << 2;
    }
    if eye.z > min.z - MARGIN {
        mask |= 1 << 3;
    }
    if eye.x > min.x - MARGIN {
        mask |= 1 << 4;
    }
    if eye.x < max.x + MARGIN {
        mask |= 1 << 5;
    }
    mask
}

pub fn for_each_run(counts: &[u32; FACE_SLOTS], mask: u8, mut f: impl FnMut(u32, u32)) {
    let mut position = 0;
    let mut run_start = 0;
    let mut run_len = 0;
    for (face, &count) in counts.iter().enumerate() {
        if count == 0 {
            continue;
        }
        if mask >> face & 1 != 0 {
            if run_len == 0 {
                run_start = position;
            }
            run_len += count;
        } else if run_len > 0 {
            f(run_start, run_len);
            run_len = 0;
        }
        position += count;
    }
    if run_len > 0 {
        f(run_start, run_len);
    }
}

#[cfg(test)]
mod tests {
    use mako_world::{BlockState, Column, ColumnPos, SectionPos, World};

    use super::*;
    use crate::mesher::{Mesher, PASS_CUTOUT, PASS_OPAQUE, PASS_TRANSLUCENT};
    use crate::vertex::{FACE_CROSS, PackedVertex};

    fn runs(counts: [u32; FACE_SLOTS], mask: u8) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        for_each_run(&counts, mask, |s, l| out.push((s, l)));
        out
    }

    #[test]
    fn runs_merge_across_empty_faces_and_split_on_hidden_ones() {
        assert_eq!(runs([4, 0, 8, 0, 0, 0, 0], 0b101), vec![(0, 12)]);
        assert_eq!(runs([4, 4, 8, 0, 0, 0, 0], 0b101), vec![(0, 4), (8, 8)]);
        assert_eq!(runs([4, 4, 8, 0, 0, 0, 0], 0), vec![]);
        assert_eq!(runs([0, 0, 0, 0, 0, 0, 0], ALL_FACES), vec![]);
        assert_eq!(runs([4, 4, 8, 0, 0, 0, 4], ALL_FACES), vec![(0, 20)]);
    }

    #[test]
    fn pass_orders_are_permutations_and_match_the_gpu_cull_shader() {
        for order in PASS_SLOT_ORDER {
            let mut seen = [false; FACE_SLOTS];
            for slot in order {
                seen[slot] = true;
            }
            assert!(seen.iter().all(|s| *s));
        }
        let packed = |pass: usize| {
            PASS_SLOT_ORDER[pass]
                .iter()
                .enumerate()
                .fold(0u32, |p, (at, &slot)| p | ((slot as u32) << (4 * at)))
        };
        let shader = include_str!("cull.wgsl");
        assert!(shader.contains(&format!("0x{:x}u", packed(0))));
        assert!(shader.contains(&format!("0x{:x}u", packed(1))));
    }

    #[test]
    fn only_the_back_face_culled_opaque_pass_is_reordered() {
        let identity = [0, 1, 2, 3, 4, 5, 6];
        assert_ne!(PASS_SLOT_ORDER[PASS_OPAQUE], identity);
        assert_eq!(PASS_SLOT_ORDER[PASS_CUTOUT], identity);
        assert_eq!(PASS_SLOT_ORDER[PASS_TRANSLUCENT], identity);
    }

    #[test]
    fn views_from_above_need_fewer_runs() {
        let min = Vec3::ZERO;
        let max = Vec3::splat(16.0);
        let counts = [4; FACE_SLOTS];
        let eyes = [(-50.0, -50.0), (-50.0, 70.0), (70.0, -50.0), (70.0, 70.0)];
        let total = |pass: usize| -> usize {
            eyes.iter()
                .map(|&(x, z)| {
                    let mask = facing_mask(Vec3::new(x, 90.0, z), min, max);
                    runs(counts, layout_mask(pass, mask)).len()
                })
                .sum()
        };
        assert_eq!(total(PASS_OPAQUE), 6);
        assert_eq!(total(PASS_CUTOUT), 13);
        assert_eq!(total(PASS_TRANSLUCENT), 13);
    }

    #[test]
    fn layout_mask_moves_each_slot_bit_to_its_position() {
        for pass in 0..3 {
            for slot in 0..FACE_SLOTS {
                assert_eq!(
                    layout_mask(pass, 1 << slot),
                    1 << layout_position(pass, slot)
                );
            }
            assert_eq!(layout_mask(pass, ALL_FACES), ALL_FACES);
        }
    }

    #[test]
    fn mask_follows_the_given_eye_not_any_player() {
        let min = Vec3::new(16.0, 32.0, 48.0);
        let max = min + Vec3::splat(16.0);
        let inside = facing_mask(min + Vec3::splat(8.0), min, max);
        assert_eq!(inside, ALL_FACES);
        let above = facing_mask(Vec3::new(24.0, 500.0, 56.0), min, max);
        assert_eq!(above & 0b11, 0b01);
        let far_west = facing_mask(Vec3::new(-900.0, 40.0, 56.0), min, max);
        assert_eq!(far_west >> 4 & 3, 0b10);
    }

    fn terrain_world() -> World {
        let mut w = World::new();
        for x in -1..=1 {
            for z in -1..=1 {
                w.insert_column(ColumnPos { x, z }, Column::empty());
            }
        }
        let stone = BlockState::new(1, 0);
        let water = BlockState::new(9, 0);
        for x in 0..16 {
            for z in 0..16 {
                let h = 3 + ((x * 7 + z * 3) % 5);
                for y in 0..h {
                    w.set_block(x, y, z, stone);
                }
                if h < 5 {
                    w.set_block(x, h, z, water);
                }
            }
        }
        w.set_block(5, 9, 5, stone);
        w.set_block(6, 9, 5, stone);
        w.set_block(9, 10, 9, BlockState::new(18, 0));
        w.set_block(10, 10, 9, BlockState::new(18, 0));
        w
    }

    fn front_facing(quad: &[PackedVertex], eye: Vec3) -> bool {
        let p = |i: usize| Vec3::from(quad[i].local_position());
        let normal = (p(1) - p(0)).cross(p(2) - p(0));
        normal.dot(eye - p(0)) > 0.0
    }

    #[test]
    fn drawn_ranges_contain_every_front_facing_quad() {
        check_front_facing_quads(false);
    }

    #[test]
    fn back_face_culled_passes_may_use_the_box_of_their_faces() {
        check_front_facing_quads(true);
    }

    fn check_front_facing_quads(tight: bool) {
        let world = terrain_world();
        let pos = SectionPos { x: 0, y: 0, z: 0 };
        let mesh = Mesher::new().mesh_section(&world, pos);
        assert!(mesh.quad_count() > 50);
        assert_eq!(mesh.bounds, [[0, 0, 0], [16, 11, 16]]);
        let [lo, hi] = mesh.bounds.map(|b| Vec3::from(b.map(f32::from)));
        let mut eyes = vec![
            Vec3::new(8.0, 200.0, 8.0),
            Vec3::new(-300.0, 6.0, 8.0),
            Vec3::new(8.0, -50.0, 400.0),
            Vec3::new(8.0, 8.0, 8.0),
            Vec3::new(16.0, 4.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
        ];
        for i in 0..200 {
            let f = |k: i32| ((i * 7919 + k * 104729) % 1000) as f32 / 1000.0 * 120.0 - 52.0;
            eyes.push(Vec3::new(f(1), f(2), f(3)));
        }
        for eye in eyes {
            let section = facing_mask(eye, Vec3::ZERO, Vec3::splat(16.0));
            let faces = facing_mask(eye, lo, hi);
            for pass in [PASS_OPAQUE, PASS_CUTOUT, PASS_TRANSLUCENT] {
                let counts = mesh.face_counts[pass];
                let mask = if tight && pass != PASS_CUTOUT {
                    faces
                } else {
                    section
                };
                let mask = layout_mask(pass, mask);
                let pass_start: usize = mesh.counts[..pass].iter().sum::<u32>() as usize;
                let mut drawn = vec![false; mesh.vertices.len()];
                for_each_run(&counts, mask, |s, l| {
                    for v in 0..l as usize {
                        drawn[pass_start + s as usize + v] = true;
                    }
                });
                let end = pass_start + mesh.counts[pass] as usize;
                for q in (pass_start..end).step_by(4) {
                    if front_facing(&mesh.vertices[q..q + 4], eye) {
                        assert!(drawn[q], "eye {eye:?} pass {pass} quad {q}");
                    }
                }
            }
        }
    }

    #[test]
    fn faces_are_sorted_by_direction_within_each_pass() {
        let world = terrain_world();
        let mesh = Mesher::new().mesh_section(&world, SectionPos { x: 0, y: 0, z: 0 });
        for (pass, order) in PASS_SLOT_ORDER.iter().enumerate() {
            let start: usize = mesh.counts[..pass].iter().sum::<u32>() as usize;
            let mut at = start;
            for (position, &slot) in order.iter().enumerate() {
                let n = mesh.face_counts[pass][position] as usize;
                // The cross slot is always drawn and also holds the backs of liquid faces and uneven
                // liquid tops, so any direction may be there.
                if slot != FACE_CROSS as usize {
                    for v in &mesh.vertices[at..at + n] {
                        assert_eq!(v.unpack().face as usize, slot);
                    }
                }
                at += n;
            }
            assert_eq!(at, start + mesh.counts[pass] as usize);
        }
    }
}
