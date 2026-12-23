use crate::java_random::JavaRandom;
use crate::math::sin;

const DEGREES_PER_RADIAN: f32 = 180.0 / std::f32::consts::PI;
const ORB_PHASE: f32 = 4.188_790_3;
const COPY_SEED: i64 = 187;
const MAX_COPIES: usize = 5;
const SCATTER: f32 = 0.15;
const FLAT_STEP: f32 = 0.046875;

pub fn hover_start(id: i32) -> f32 {
    let hash = (id as u32).wrapping_mul(2_654_435_761) >> 8;
    hash as f32 / (1 << 24) as f32 * std::f32::consts::TAU
}

pub fn item_bob(age: f32, hover: f32) -> f32 {
    sin(age / 10.0 + hover) * 0.1 + 0.1
}

pub fn item_spin_degrees(age: f32, hover: f32) -> f32 {
    (age / 20.0 + hover) * DEGREES_PER_RADIAN
}

pub fn stack_copies(count: u8) -> usize {
    match count {
        49.. => 5,
        33..=48 => 4,
        17..=32 => 3,
        2..=16 => 2,
        _ => 1,
    }
}

pub fn orb_color(age: f32) -> [u8; 3] {
    let phase = age / 2.0;
    [
        ((sin(phase + 0.0) + 1.0) * 0.5 * 255.0) as u8,
        255,
        ((sin(phase + ORB_PHASE) + 1.0) * 0.1 * 255.0) as u8,
    ]
}

pub fn copy_offsets(copies: usize, flat: bool) -> [[f32; 3]; MAX_COPIES] {
    let copies = copies.clamp(1, MAX_COPIES);
    let mut offsets = [[0.0; 3]; MAX_COPIES];
    if flat {
        let start = -FLAT_STEP * (copies - 1) as f32 / 2.0;
        for (index, offset) in offsets.iter_mut().enumerate().take(copies) {
            offset[2] = start + FLAT_STEP * index as f32;
        }
    } else {
        let mut random = JavaRandom::new(COPY_SEED);
        for offset in offsets.iter_mut().take(copies).skip(1) {
            for axis in offset.iter_mut() {
                *axis = (random.next_float() * 2.0 - 1.0) * SCATTER;
            }
        }
    }
    offsets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacks_draw_more_copies_at_two_sixteen_thirty_two_forty_eight() {
        let counts = [0, 1, 2, 16, 17, 32, 33, 48, 49, 64];
        let copies: Vec<_> = counts.into_iter().map(stack_copies).collect();
        assert_eq!(copies, [1, 1, 2, 2, 3, 3, 4, 4, 5, 5]);
    }

    #[test]
    fn the_hover_start_is_one_turn_at_most_and_differs_per_entity() {
        let starts: Vec<_> = (0..64).map(hover_start).collect();
        assert!(
            starts
                .iter()
                .all(|start| (0.0..std::f32::consts::TAU).contains(start))
        );
        assert!(starts.windows(2).all(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn the_bob_stays_between_zero_and_two_tenths() {
        for tick in 0..400 {
            let bob = item_bob(tick as f32 * 0.37, 1.3);
            assert!((-0.001..=0.201).contains(&bob), "{bob}");
        }
        assert_eq!(item_bob(0.0, 0.0), 0.1);
    }

    #[test]
    fn the_spin_turns_one_radian_every_twenty_ticks() {
        assert_eq!(item_spin_degrees(0.0, 0.0), 0.0);
        let turn = item_spin_degrees(20.0, 0.0);
        assert!((turn - 57.295_78).abs() < 1e-3);
    }

    #[test]
    fn the_first_copy_never_moves_and_flat_stacks_are_layered() {
        assert_eq!(copy_offsets(1, false)[0], [0.0; 3]);
        let layers = copy_offsets(3, true);
        assert_eq!(layers[0][2], -FLAT_STEP);
        assert_eq!(layers[2][2], FLAT_STEP);
        assert_eq!(layers[1][0], 0.0);
    }

    #[test]
    fn block_copies_scatter_within_fifteen_hundredths() {
        let offsets = copy_offsets(5, false);
        for offset in &offsets[1..] {
            assert!(offset.iter().all(|axis| axis.abs() <= SCATTER));
            assert!(offset.iter().any(|axis| *axis != 0.0));
        }
    }

    #[test]
    fn the_orb_green_is_always_full_and_the_pulse_moves() {
        let colors: Vec<_> = (0..40).map(|tick| orb_color(tick as f32)).collect();
        assert!(colors.iter().all(|color| color[1] == 255));
        assert!(colors.iter().any(|color| color[0] > 200));
        assert!(colors.iter().any(|color| color[0] < 50));
    }
}
