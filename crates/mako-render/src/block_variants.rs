//! The random looks full cubes get from their position, after the 1.8.9 block state files. See
//! docs/block-mesh-oracle.md.

use std::sync::OnceLock;

use mako_world::BlockState;

use crate::vertex::corner_uv;

/// Corners of the cube faces in the order the real client draws them.
pub const FACE_CORNERS: [[[u32; 3]; 4]; 6] = [
    [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]],
    [[0, 0, 1], [0, 0, 0], [1, 0, 0], [1, 0, 1]],
    [[1, 1, 0], [1, 0, 0], [0, 0, 0], [0, 1, 0]],
    [[0, 1, 1], [0, 0, 1], [1, 0, 1], [1, 1, 1]],
    [[1, 1, 1], [1, 0, 1], [1, 0, 0], [1, 1, 0]],
    [[0, 1, 0], [0, 0, 0], [0, 0, 1], [0, 1, 1]],
];

/// The texture corner (`corner` in the vertex format) of every [`FACE_CORNERS`] entry.
pub type TextureCorners = [[u8; 4]; 6];

pub fn position_random(x: i32, y: i32, z: i32) -> i64 {
    let h =
        i64::from(x.wrapping_mul(3129871)) ^ i64::from(z).wrapping_mul(116129781) ^ i64::from(y);
    h.wrapping_mul(h)
        .wrapping_mul(42317861)
        .wrapping_add(h.wrapping_mul(11))
}

/// Which of `count` equally likely looks the block at a position has.
pub fn variant_choice([x, y, z]: [i32; 3], count: u32) -> u32 {
    ((position_random(x, y, z) as i32) >> 16).unsigned_abs() % count
}

/// Quarter turns around x, then y, of a cube whose textures may be mirrored.
#[derive(Clone, Copy, Default)]
struct Turn {
    mirrored: bool,
    x: usize,
    y: usize,
}

const SIN_COS: [(i32, i32); 4] = [(0, 1), (1, 0), (0, -1), (-1, 0)];

impl Turn {
    fn undo(self, [x, y, z]: [i32; 3]) -> [i32; 3] {
        let (s, c) = SIN_COS[(4 - self.y) % 4];
        let [x, z] = [x * c - z * s, x * s + z * c];
        let (s, c) = SIN_COS[(4 - self.x) % 4];
        [x, y * c + z * s, z * c - y * s]
    }

    fn texture_corners(self) -> TextureCorners {
        self.with_face_turns([0; 6])
    }

    /// `turns`: the quarter turns the model gives the texture of each face.
    fn with_face_turns(self, turns: [usize; 6]) -> TextureCorners {
        std::array::from_fn(|face| {
            let normal = self.undo(NORMALS[face]);
            let source = NORMALS.iter().position(|n| *n == normal).unwrap_or(face);
            std::array::from_fn(|i| {
                let centred = FACE_CORNERS[face][i].map(|v| v as i32 * 2 - 1);
                let from = self.undo(centred).map(|v| ((v + 1) / 2) as u32);
                let number = FACE_CORNERS[source].iter().position(|c| *c == from);
                let [mut u, v] = TEXTURE_CORNERS[(number.unwrap_or(0) + turns[source]) % 4];
                if self.mirrored {
                    u = 1.0 - u;
                }
                let wanted = [u, v];
                (0..4)
                    .find(|c| corner_uv(face as u32, *c) == wanted)
                    .unwrap_or(0) as u8
            })
        })
    }
}

const NORMALS: [[i32; 3]; 6] = [
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [1, 0, 0],
    [-1, 0, 0],
];

/// Texture coordinates of the corners of every unturned face.
const TEXTURE_CORNERS: [[f32; 2]; 4] = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];
/// The `rotation` of the faces in the model of lying logs and hay.
const LYING_COLUMN: [usize; 6] = [0, 0, 0, 0, 1, 3];

struct Looks {
    plain: [TextureCorners; 1],
    spun: [TextureCorners; 4],
    mirrored: [TextureCorners; 4],
    tumbled: [TextureCorners; 16],
    /// Lying along z and x.
    column: [[TextureCorners; 1]; 2],
    turned_column: [[TextureCorners; 1]; 2],
    upside_down: [TextureCorners; 1],
}

fn looks() -> &'static Looks {
    static LOOKS: OnceLock<Looks> = OnceLock::new();
    LOOKS.get_or_init(|| {
        let turn = |mirrored, x, y| Turn { mirrored, x, y }.texture_corners();
        Looks {
            plain: [turn(false, 0, 0)],
            spun: std::array::from_fn(|i| turn(false, 0, i)),
            mirrored: std::array::from_fn(|i| turn(i % 2 == 1, 0, i / 2 * 2)),
            tumbled: std::array::from_fn(|i| turn(false, i % 4, i / 4)),
            column: std::array::from_fn(|y| {
                let turn = Turn {
                    y,
                    ..Turn::default()
                };
                [turn.with_face_turns(LYING_COLUMN)]
            }),
            turned_column: std::array::from_fn(|y| [turn(false, 1, y)]),
            upside_down: [turn(false, 2, 0)],
        }
    })
}

/// All equally likely looks of a block, in the order of its block state file.
pub fn cube_looks(state: BlockState) -> &'static [TextureCorners] {
    let looks = looks();
    let spun = |turns: usize| std::slice::from_ref(&looks.spun[turns]);
    match (state.id(), state.meta()) {
        (17 | 162 | 170, 8..=11) => &looks.column[0],
        (17 | 162 | 170, 4..=7) => &looks.column[1],
        (155, 4) => &looks.turned_column[0],
        (155, 3) => &looks.turned_column[1],
        (23 | 158, meta) if meta & 7 == 0 => &looks.upside_down,
        // Furnaces, dispensers and pumpkins turn their top with their front.
        (23 | 61 | 62 | 158, meta) => spun([0, 0, 0, 2, 3, 1, 0, 0][usize::from(meta & 7)]),
        (86 | 91, meta) => spun([2, 3, 0, 1][usize::from(meta & 3)]),
        (2 | 12 | 46, _) | (3, 0) => &looks.spun,
        (7, _) | (1, 0) => &looks.mirrored,
        (87, _) => &looks.tumbled,
        _ => &looks.plain,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vertex::rotate_uv;

    fn uvs(look: &TextureCorners, face: usize) -> [[f32; 2]; 4] {
        look[face].map(|c| corner_uv(face as u32, u32::from(c)))
    }

    #[test]
    fn plain_cubes_start_every_face_at_the_top_left_of_the_texture() {
        let expected = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];
        for face in 0..6 {
            assert_eq!(uvs(&looks().plain[0], face), expected, "face {face}");
        }
    }

    #[test]
    fn spinning_turns_only_the_top_and_bottom() {
        let looks = looks();
        for (turns, look) in looks.spun.iter().enumerate() {
            assert_eq!(look[2..], looks.plain[0][2..]);
            let plain = uvs(&looks.plain[0], 0);
            assert_eq!(uvs(look, 0), plain.map(|uv| rotate_uv(uv, turns as u32)));
        }
    }

    #[test]
    fn mirroring_flips_the_sides_and_looks_are_distinct() {
        let looks = looks();
        let flipped = uvs(&looks.plain[0], 2).map(|[u, v]| [1.0 - u, v]);
        assert_eq!(uvs(&looks.mirrored[1], 2), flipped);
        for (i, look) in looks.tumbled.iter().enumerate() {
            assert!(!looks.tumbled[..i].contains(look), "look {i}");
        }
    }

    #[test]
    fn position_random_is_deterministic_and_wraps() {
        assert_eq!(position_random(1, 2, 3), position_random(1, 2, 3));
        assert_ne!(position_random(1, 2, 3), position_random(3, 2, 1));
        let _ = position_random(i32::MAX, i32::MIN, i32::MAX);
        let _ = position_random(-1, -1, -1);
    }

    #[test]
    fn choices_cover_every_look() {
        let mut seen = [0; 16];
        for x in 0..40 {
            for z in 0..40 {
                seen[variant_choice([x, 5, z], 16) as usize] += 1;
            }
        }
        assert!(seen.iter().all(|n| *n > 40), "{seen:?}");
    }
}
