//! Model vertex positions: steps of 1/128 block, and codes past the end of that range for coordinates a hair off a
//! block boundary. Fire and iron bars use those gaps to stay in front of the block behind them.

use crate::vertex::{MODEL_BIAS, MODEL_FRACTION_BITS, POS_SCALE};

pub const STEPS_PER_BLOCK: u32 = POS_SCALE << MODEL_FRACTION_BITS;
const STEPS_PER_SIXTEENTH: f32 = (1 << MODEL_FRACTION_BITS) as f32;
/// No model reaches 18 blocks past the section's lower side. Also in shader.wgsl.
pub const FIRST_GAP_CODE: u32 = 19 * STEPS_PER_BLOCK;
/// In sixteenths of a block, in the order of their codes.
const GAPS: [f32; 4] = [0.01, 0.005, -0.005, -0.01];
const SAME: f32 = 1e-4;

/// A coordinate in sixteenths of a block, relative to the block's lower side.
pub fn encode(sixteenths: f32) -> u16 {
    let boundary = (sixteenths / 16.0).round();
    let off = sixteenths - boundary * 16.0;
    let gap = GAPS.iter().position(|gap| (gap - off).abs() < SAME);
    match gap {
        Some(gap) if (0.0..=1.0).contains(&boundary) => {
            (FIRST_GAP_CODE + boundary as u32 * GAPS.len() as u32 + gap as u32) as u16
        }
        _ => {
            let steps = (sixteenths * STEPS_PER_SIXTEENTH).round() + MODEL_BIAS as f32;
            steps.clamp(0.0, (FIRST_GAP_CODE - 1) as f32) as u16
        }
    }
}

/// Moves an encoded coordinate from its block to that block's place in the section.
pub fn place(block: u32, code: u16) -> u32 {
    let code = u32::from(code);
    let step = if code < FIRST_GAP_CODE {
        STEPS_PER_BLOCK
    } else {
        GAPS.len() as u32
    };
    block * step + code
}

/// The coordinate in blocks.
pub fn decode(code: u32) -> f32 {
    let Some(gap) = code.checked_sub(FIRST_GAP_CODE) else {
        return (code as f32 - MODEL_BIAS as f32) / STEPS_PER_BLOCK as f32;
    };
    let count = GAPS.len() as u32;
    (gap / count) as f32 + GAPS[(gap % count) as usize] / 16.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_and_gaps_survive_the_way_through_a_vertex() {
        for (sixteenths, block) in [
            (0.0, 0),
            (0.01, 3),
            (0.005, 15),
            (15.995, 0),
            (15.99, 15),
            (16.0, 15),
            (23.375, 15),
            (-1.0, 0),
        ] {
            let at = decode(place(block, encode(sixteenths)));
            let want = block as f32 + sixteenths / 16.0;
            assert!(
                (at - want).abs() < 1e-5,
                "{sixteenths} in block {block}: {at}"
            );
        }
    }

    #[test]
    fn the_shader_knows_the_first_gap_code() {
        let shader = include_str!("shader.wgsl");
        assert!(shader.contains(&format!("FIRST_GAP_CODE: u32 = {FIRST_GAP_CODE}u;")));
    }
}
