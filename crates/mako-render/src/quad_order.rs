//! The corner order and light direction the 1.8.9 client gives model quads. Its light goes to corners by
//! their number, so the order shows. See docs/block-mesh-oracle.md.

use mako_assets::BakedQuad;

use crate::block_variants::FACE_CORNERS;

pub struct OrderedQuad {
    pub corners: [[f32; 3]; 4],
    pub uvs: [[f32; 2]; 4],
    /// The face whose neighbours light the quad.
    pub normal: usize,
}

/// Down, up, north, south, west, east: the first of two equally near directions wins.
const DIRECTIONS: [(usize, [f32; 3]); 6] = [
    (1, [0.0, -1.0, 0.0]),
    (0, [0.0, 1.0, 0.0]),
    (2, [0.0, 0.0, -1.0]),
    (3, [0.0, 0.0, 1.0]),
    (5, [-1.0, 0.0, 0.0]),
    (4, [1.0, 0.0, 0.0]),
];
/// Coordinates closer than this count as the same corner.
const SAME: f32 = 1e-3;

pub fn vanilla_order(quad: &BakedQuad) -> OrderedQuad {
    let first = usize::from(quad.first_corner);
    let mut corners = quad.positions;
    let mut uvs = quad.uvs;
    uvs.rotate_left(usize::from(quad.locked_turns));
    corners.rotate_right(first);
    uvs.rotate_right(first);
    let normal = facing(&corners);
    if !quad.tilted {
        (corners, uvs) = cube_order(&corners, &uvs, normal);
    }
    OrderedQuad {
        corners,
        uvs,
        normal,
    }
}

fn facing(corners: &[[f32; 3]; 4]) -> usize {
    let edge = |a: usize, b: usize| -> [f32; 3] {
        std::array::from_fn(|i| (corners[a][i] - corners[b][i]) / 16.0)
    };
    let (a, b) = (edge(2, 1), edge(0, 1));
    let cross = [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ];
    let length = cross.iter().map(|v| v * v).sum::<f32>().sqrt();
    let mut best = (0, 0.0);
    for (face, direction) in DIRECTIONS {
        let along: f32 = (0..3).map(|i| cross[i] / length * direction[i]).sum();
        if along > best.1 {
            best = (face, along);
        }
    }
    best.0
}

/// The corners of the quad's bounding box in the order of a cube face.
fn cube_order(
    corners: &[[f32; 3]; 4],
    uvs: &[[f32; 2]; 4],
    face: usize,
) -> ([[f32; 3]; 4], [[f32; 2]; 4]) {
    let end = |axis: usize, high: u32| {
        let values = corners.iter().map(|c| c[axis]);
        if high == 1 {
            values.fold(f32::MIN, f32::max)
        } else {
            values.fold(f32::MAX, f32::min)
        }
    };
    let ordered =
        FACE_CORNERS[face].map(|sides| std::array::from_fn(|axis| end(axis, sides[axis])));
    let uvs = std::array::from_fn(|i| {
        let at: [f32; 3] = ordered[i];
        let same = |c: &[f32; 3]| c.iter().zip(at).all(|(a, b)| (a - b).abs() < SAME);
        corners.iter().rposition(same).map_or(uvs[i], |n| uvs[n])
    });
    (ordered, uvs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_assets::Dir;

    fn quad(positions: [[f32; 3]; 4], tilted: bool) -> BakedQuad {
        BakedQuad {
            positions,
            uvs: [[0.0, 0.0], [0.0, 16.0], [16.0, 16.0], [16.0, 0.0]],
            texture: String::new(),
            tint_index: -1,
            cull: None,
            shade: true,
            normal: Dir::Up,
            side: Dir::Up,
            first_corner: 0,
            tilted,
            locked_turns: 0,
            order: 0,
        }
    }

    #[test]
    fn a_turned_quad_starts_at_the_first_corner_of_the_cube_face_again() {
        let mut top = [
            [0.0, 8.0, 0.0],
            [0.0, 8.0, 16.0],
            [16.0, 8.0, 16.0],
            [16.0, 8.0, 0.0],
        ];
        let plain = vanilla_order(&quad(top, false));
        assert_eq!((plain.corners, plain.normal), (top, 0));
        assert_eq!(plain.uvs[0], [0.0, 0.0]);
        top.rotate_left(1);
        let turned = vanilla_order(&quad(top, false));
        assert_eq!(turned.corners, plain.corners);
        assert_eq!(turned.uvs[1], [0.0, 0.0]);
    }

    #[test]
    fn tilted_quads_keep_their_order_and_take_the_nearest_face() {
        let slope = [
            [0.0, 10.0, 0.0],
            [0.0, 8.0, 16.0],
            [16.0, 8.0, 16.0],
            [16.0, 10.0, 0.0],
        ];
        let kept = vanilla_order(&quad(slope, true));
        assert_eq!((kept.corners, kept.normal), (slope, 0));
    }
}
