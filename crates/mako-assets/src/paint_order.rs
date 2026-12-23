//! The order in which the faces of a block in a menu cover each other, which the client leaves to
//! its depth buffer.

use crate::items::GuiQuad;

const NEAR_ENOUGH: f32 = 1e-3;

/// A face and how near each of its corners is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Face {
    pub quad: GuiQuad,
    pub near: [f32; 4],
}

/// Place in the menu, nearness and place in the texture.
type Corner = [f32; 5];

#[derive(Debug, Clone)]
struct Polygon {
    corners: Vec<Corner>,
    quad: GuiQuad,
}

enum Side {
    Behind,
    Same,
    Before,
    Both,
}

/// How far a corner is in front of the plane of `self`.
struct Plane([f32; 3]);

impl Plane {
    fn of(corners: &[Corner]) -> Option<Self> {
        let [ax, ay, az, ..] = corners[0];
        (1..corners.len() - 1).find_map(|i| {
            let ([bx, by, bz, ..], [cx, cy, cz, ..]) = (corners[i], corners[i + 1]);
            let (bx, by, bz) = (bx - ax, by - ay, bz - az);
            let (cx, cy, cz) = (cx - ax, cy - ay, cz - az);
            let area = bx * cy - by * cx;
            if area.abs() < 1e-6 {
                return None;
            }
            let x = (bz * cy - by * cz) / area;
            let y = (bx * cz - bz * cx) / area;
            Some(Self([x, y, az - x * ax - y * ay]))
        })
    }

    fn before(&self, corner: &Corner) -> f32 {
        let [x, y, start] = self.0;
        corner[2] - (x * corner[0] + y * corner[1] + start)
    }

    fn side(&self, polygon: &Polygon) -> Side {
        let mut far = [false; 2];
        for corner in &polygon.corners {
            let before = self.before(corner);
            far[0] |= before < -NEAR_ENOUGH;
            far[1] |= before > NEAR_ENOUGH;
        }
        match far {
            [false, false] => Side::Same,
            [true, false] => Side::Behind,
            [false, true] => Side::Before,
            [true, true] => Side::Both,
        }
    }

    /// The parts behind and in front.
    fn cut(&self, polygon: &Polygon) -> [Polygon; 2] {
        [-1.0, 1.0].map(|way| {
            let mut corners = Vec::with_capacity(polygon.corners.len() + 1);
            let count = polygon.corners.len();
            for i in 0..count {
                let (a, b) = (polygon.corners[i], polygon.corners[(i + 1) % count]);
                let (at_a, at_b) = (self.before(&a) * way, self.before(&b) * way);
                if at_a >= 0.0 {
                    corners.push(a);
                }
                if at_a * at_b < 0.0 {
                    let part = at_a / (at_a - at_b);
                    corners.push(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * part));
                }
            }
            Polygon {
                corners,
                quad: polygon.quad,
            }
        })
    }
}

fn sorted(mut left: Vec<Polygon>, out: &mut Vec<Polygon>) {
    let cuts = |plane: &Plane| {
        left.iter()
            .filter(|other| matches!(plane.side(other), Side::Both))
            .count()
    };
    let best = left
        .iter()
        .filter_map(|polygon| Plane::of(&polygon.corners))
        .map(|plane| (cuts(&plane), plane))
        .min_by_key(|(cuts, _)| *cuts);
    let Some((_, plane)) = best else {
        return out.append(&mut left);
    };
    let [mut behind, mut same, mut before] = [const { Vec::new() }; 3];
    for polygon in left {
        match plane.side(&polygon) {
            Side::Behind => behind.push(polygon),
            Side::Same => same.push(polygon),
            Side::Before => before.push(polygon),
            Side::Both => {
                let [back, front] = plane.cut(&polygon);
                behind.push(back);
                before.push(front);
            }
        }
    }
    if same.is_empty() {
        // Rounding: the plane does not hold even its own face.
        out.append(&mut behind);
        return out.append(&mut before);
    }
    sorted(behind, out);
    out.append(&mut same);
    sorted(before, out);
}

fn quads(polygon: &Polygon) -> impl Iterator<Item = GuiQuad> + '_ {
    let last = polygon.corners.len() - 1;
    (1..last).step_by(2).map(move |i| {
        let corners = [0, i, i + 1, (i + 2).min(last)].map(|at| polygon.corners[at]);
        GuiQuad {
            pos: corners.map(|[x, y, ..]| [x, y]),
            uv: corners.map(|[.., u, v]| [u, v]),
            ..polygon.quad
        }
    })
}

/// Sorts faces so that each covers those before it, and cuts those that reach through others.
/// Of faces in one plane the later one stays on top.
pub(crate) fn back_to_front(faces: &[Face]) -> Vec<GuiQuad> {
    let polygons = faces
        .iter()
        .map(|&Face { quad, near }| Polygon {
            corners: (0..4)
                .map(|i| {
                    let ([x, y], [u, v]) = (quad.pos[i], quad.uv[i]);
                    [x, y, near[i], u, v]
                })
                .collect(),
            quad,
        })
        .collect();
    let mut out = Vec::new();
    sorted(polygons, &mut out);
    out.iter().flat_map(quads).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(name: f32, pos: [[f32; 2]; 4], near: [f32; 4]) -> Face {
        let quad = GuiQuad {
            pos,
            uv: pos,
            shade: name,
            tinted: false,
            atlas: None,
        };
        Face { quad, near }
    }

    const FLAT: [[f32; 2]; 4] = [[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 8.0]];

    fn names(faces: &[Face]) -> Vec<f32> {
        back_to_front(faces).iter().map(|quad| quad.shade).collect()
    }

    #[test]
    fn near_faces_come_last_and_equal_ones_keep_their_order() {
        let small = FLAT.map(|at| at.map(|v| v / 4.0));
        let faces = [
            face(1.0, small, [3.0; 4]),
            face(2.0, FLAT, [1.0; 4]),
            face(3.0, FLAT, [1.0; 4]),
        ];
        assert_eq!(names(&faces), [2.0, 3.0, 1.0]);
    }

    #[test]
    fn a_large_leaning_face_stays_behind_what_stands_before_it() {
        // The middle of the leaning face is nearer than the small one.
        let small = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let faces = [
            face(1.0, small, [2.0; 4]),
            face(2.0, FLAT, [0.0, 8.0, 8.0, 0.0]),
        ];
        assert_eq!(names(&faces), [2.0, 1.0]);
    }

    #[test]
    fn faces_that_cross_are_cut_where_they_meet() {
        let faces = [
            face(1.0, FLAT, [4.0; 4]),
            face(2.0, FLAT, [0.0, 8.0, 8.0, 0.0]),
        ];
        let order = back_to_front(&faces);
        assert_eq!(order.len(), 3);
        let area = |name: f32| -> f32 {
            let mine = order.iter().filter(|quad| quad.shade == name);
            mine.map(|quad| (quad.pos[2][0] - quad.pos[0][0]).abs() * 8.0)
                .sum()
        };
        assert_eq!((area(1.0), area(2.0)), (64.0, 64.0));
    }
}
