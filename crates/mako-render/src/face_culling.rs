//! Which faces of 1.8.9 blocks are hidden by their neighbour, after the real client's blocks. See
//! docs/block-mesh-oracle.md.

use mako_world::BlockState;

use crate::block_flags::FLAG_OWN_CULLING;
use crate::face_light::{Cells, FACE_OFFSETS};

const UP: usize = 0;
const DOWN: usize = 1;
const NORTH: usize = 2;
const SOUTH: usize = 3;
const EAST: usize = 4;
const WEST: usize = 5;

const SLABS: [u16; 3] = [44, 126, 182];

/// Blocks that do not simply hide every face that touches an opaque cube.
pub fn has_own_rule(id: u16) -> bool {
    matches!(
        id,
        20 | 29 | 33 | 34 | 60 | 78 | 79 | 85 | 92 | 95 | 96 | 101 | 102 | 107 | 113 | 120 | 122
    ) || matches!(
        id,
        93 | 94 | 131 | 139 | 145 | 149 | 150 | 151 | 154 | 160 | 165 | 167 | 171 | 178 | 183..=192
    ) || SLABS.contains(&id)
}

/// Whether the block in cell `i` draws its face towards the neighbour on that side.
pub fn draws_face(cells: &Cells, i: usize, face: usize) -> bool {
    if cells.uncovered {
        return true;
    }
    let near = i.wrapping_add_signed(FACE_OFFSETS[face]);
    let open = !cells.occludes(near);
    if cells.flags(i) & FLAG_OWN_CULLING == 0 {
        return open;
    }
    let (state, near) = (cells.padded[i], cells.padded[near]);
    own_rule(state, near, face).unwrap_or(open)
}

/// `None` leaves the face to the common rule.
fn own_rule(state: BlockState, near: BlockState, face: usize) -> Option<bool> {
    let (id, meta) = (state.id(), state.meta());
    let same = id == near.id();
    match id {
        // The real client also draws glass and leaves pressed against solid blocks, where nobody sees them.
        20 | 95 => (state == near).then_some(false),
        79 | 101 | 102 | 160 | 165 => same.then_some(false),
        // Repeaters and comparators never draw their underside.
        93 | 94 | 149 | 150 => (face == DOWN).then_some(false),
        34 | 85 | 107 | 113 | 122 | 131 | 154 | 183..=192 => Some(true),
        139 | 92 => (face != DOWN).then_some(true),
        78 | 120 | 151 | 171 | 178 => (face == UP).then_some(true),
        60 if face == UP => Some(true),
        60 => (face != DOWN && same).then_some(false),
        29 | 33 => (meta & 8 != 0 && face == piston_front(meta)).then_some(true),
        96 | 167 => trapdoor_shows(meta, face).then_some(true),
        145 => {
            let along_z = meta & 1 == 0;
            let sides = if along_z {
                [EAST, WEST]
            } else {
                [NORTH, SOUTH]
            };
            sides.contains(&face).then_some(true)
        }
        _ if SLABS.contains(&id) => {
            if face == UP || face == DOWN {
                return Some(true);
            }
            let hidden = SLABS.contains(&near.id()) && (near.meta() ^ meta) & 8 == 0;
            hidden.then_some(false)
        }
        _ => None,
    }
}

fn piston_front(meta: u8) -> usize {
    [DOWN, UP, NORTH, SOUTH, WEST, EAST][usize::from(meta & 7) % 6]
}

/// Whether a trapdoor stops short of the block boundary on a side.
fn trapdoor_shows(meta: u8, face: usize) -> bool {
    if meta & 4 == 0 {
        return face == if meta & 8 == 0 { UP } else { DOWN };
    }
    face == [NORTH, SOUTH, WEST, EAST][usize::from(meta & 3)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const STONE: BlockState = BlockState::new(1, 0);

    #[test]
    fn glass_hides_only_against_the_same_glass() {
        let glass = |meta| BlockState::new(95, meta);
        assert_eq!(own_rule(glass(1), glass(1), EAST), Some(false));
        assert_eq!(own_rule(glass(1), glass(2), EAST), None);
    }

    #[test]
    fn slabs_hide_the_side_towards_a_slab_at_the_same_height() {
        let [bottom, top] = [0, 8].map(|meta| BlockState::new(44, meta));
        assert_eq!(own_rule(bottom, bottom, NORTH), Some(false));
        assert_eq!(own_rule(top, bottom, NORTH), None);
        assert_eq!(own_rule(bottom, STONE, NORTH), None);
        assert_eq!(own_rule(bottom, STONE, DOWN), Some(true));
    }

    #[test]
    fn a_closed_trapdoor_shows_its_inner_side() {
        assert!(trapdoor_shows(0, UP) && !trapdoor_shows(0, DOWN));
        assert!(trapdoor_shows(8, DOWN) && !trapdoor_shows(8, NORTH));
        assert!(trapdoor_shows(4, NORTH) && !trapdoor_shows(4, SOUTH));
    }
}
