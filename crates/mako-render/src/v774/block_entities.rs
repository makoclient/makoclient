//! Chests and beds are drawn by the game as block entity models, so their
//! block models hold nothing but a particle texture. This module builds the
//! same shapes from their public layouts (the Minecraft Wiki's descriptions
//! of the models and of the 64x64 textures) as ordinary block quads, with the
//! textures read from the player's own jar at runtime.
//!
//! Everything is built for a block that faces south, then turned about the
//! block's vertical axis. Positions are in sixteenths of a block, texture
//! coordinates in texture pixels.

/// The side length of the entity textures the layouts below assume.
pub const TEXTURE_SIZE: f32 = 64.0;

/// Face directions, in the order of `mako_assets::Dir::ALL`.
pub const UP: u8 = 0;
pub const DOWN: u8 = 1;
pub const NORTH: u8 = 2;
pub const SOUTH: u8 = 3;
pub const EAST: u8 = 4;
pub const WEST: u8 = 5;

/// One textured face: four corners seen from outside as top-left,
/// bottom-left, bottom-right, top-right, each with a texture position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeQuad {
    pub corners: [[f32; 3]; 4],
    pub uvs: [[f32; 2]; 4],
    pub direction: u8,
}

/// A block's shape: its faces, the texture they use and the outline boxes.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub texture: String,
    pub quads: Vec<ShapeQuad>,
    pub boxes: Vec<[[f32; 3]; 2]>,
}

/// The block names with a shape, as `(texture tile, kind)`.
pub fn texture_of(short_name: &str) -> Option<String> {
    match short_name {
        "chest" => Some("entity/chest/normal".to_string()),
        "trapped_chest" => Some("entity/chest/trapped".to_string()),
        "ender_chest" => Some("entity/chest/ender".to_string()),
        name => {
            let color = name.strip_suffix("_bed")?;
            BED_COLORS
                .contains(&color)
                .then(|| format!("entity/bed/{color}"))
        }
    }
}

pub const BED_COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// The shape of a block, `None` when it is drawn by its normal model.
pub fn shape_of(short_name: &str, properties: &[(Box<str>, Box<str>)]) -> Option<Shape> {
    let texture = texture_of(short_name)?;
    let property = |key: &str| {
        properties
            .iter()
            .find(|(name, _)| name.as_ref() == key)
            .map(|(_, value)| value.as_ref())
    };
    let turns = turns_of(property("facing").unwrap_or("south"));
    let (mut quads, boxes) = if short_name.ends_with("_bed") {
        bed(property("part") == Some("head"))
    } else {
        chest()
    };
    for quad in &mut quads {
        *quad = turn(*quad, turns);
    }
    let boxes = boxes.into_iter().map(|b| turn_box(b, turns)).collect();
    Some(Shape {
        texture,
        quads,
        boxes,
    })
}

/// Quarter turns from south: south, west, north, east.
fn turns_of(facing: &str) -> u8 {
    match facing {
        "west" => 1,
        "north" => 2,
        "east" => 3,
        _ => 0,
    }
}

fn turn_point(point: [f32; 3], turns: u8) -> [f32; 3] {
    let (mut x, mut z) = (point[0] - 8.0, point[2] - 8.0);
    for _ in 0..turns {
        (x, z) = (-z, x);
    }
    [x + 8.0, point[1], z + 8.0]
}

fn turn_direction(direction: u8, turns: u8) -> u8 {
    // South, west, north, east: each quarter turn moves to the next.
    const RING: [u8; 4] = [SOUTH, WEST, NORTH, EAST];
    match RING.iter().position(|&d| d == direction) {
        Some(index) => RING[(index + usize::from(turns)) % 4],
        None => direction,
    }
}

fn turn(quad: ShapeQuad, turns: u8) -> ShapeQuad {
    ShapeQuad {
        corners: quad.corners.map(|p| turn_point(p, turns)),
        uvs: quad.uvs,
        direction: turn_direction(quad.direction, turns),
    }
}

fn turn_box(b: [[f32; 3]; 2], turns: u8) -> [[f32; 3]; 2] {
    let a = turn_point(b[0], turns);
    let c = turn_point(b[1], turns);
    [
        [a[0].min(c[0]), a[1].min(c[1]), a[2].min(c[2])],
        [a[0].max(c[0]), a[1].max(c[1]), a[2].max(c[2])],
    ]
}

/// The corners of a unit cube's face in the order top-left, bottom-left,
/// bottom-right, top-right seen from outside (the order the liquid and
/// element faces use).
const FACE_CORNERS: [[[f32; 3]; 4]; 6] = [
    [
        [0.0, 1.0, 1.0],
        [1.0, 1.0, 1.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ],
    [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
    ],
    [
        [1.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    ],
    [
        [0.0, 1.0, 1.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
    ],
    [
        [1.0, 1.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
    ],
    [
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 1.0, 1.0],
    ],
];

/// How a face maps onto its texture rectangle: which block axis the texture's
/// u and v run along and whether they run against it.
#[derive(Debug, Clone, Copy)]
struct Mapping {
    /// The rectangle `[u0, v0, u1, v1]` in texture pixels.
    rect: [f32; 4],
    u_axis: usize,
    u_reversed: bool,
    v_axis: usize,
    v_reversed: bool,
}

const fn map(
    rect: [f32; 4],
    u_axis: usize,
    u_reversed: bool,
    v_axis: usize,
    v_reversed: bool,
) -> Mapping {
    Mapping {
        rect,
        u_axis,
        u_reversed,
        v_axis,
        v_reversed,
    }
}

fn face(min: [f32; 3], max: [f32; 3], direction: u8, mapping: Mapping) -> ShapeQuad {
    let unit = FACE_CORNERS[usize::from(direction)];
    let corners = unit.map(|c| {
        [
            min[0] + c[0] * (max[0] - min[0]),
            min[1] + c[1] * (max[1] - min[1]),
            min[2] + c[2] * (max[2] - min[2]),
        ]
    });
    let along = |point: [f32; 3], axis: usize, reversed: bool| {
        let span = max[axis] - min[axis];
        let t = if span == 0.0 {
            0.0
        } else {
            (point[axis] - min[axis]) / span
        };
        if reversed { 1.0 - t } else { t }
    };
    let [u0, v0, u1, v1] = mapping.rect;
    let uvs = corners.map(|p| {
        [
            u0 + along(p, mapping.u_axis, mapping.u_reversed) * (u1 - u0),
            v0 + along(p, mapping.v_axis, mapping.v_reversed) * (v1 - v0),
        ]
    });
    ShapeQuad {
        corners,
        uvs,
        direction,
    }
}

const X: usize = 0;
const Y: usize = 1;
const Z: usize = 2;

/// The six faces of a box laid out like a Minecraft model box: `u`, `v` is
/// the texture offset and the box measures `w` (x) by `h` (y) by `d` (z).
/// The front is the south side.
fn model_box(min: [f32; 3], u: f32, v: f32, w: f32, h: f32, d: f32) -> Vec<ShapeQuad> {
    let max = [min[0] + w, min[1] + h, min[2] + d];
    vec![
        // Top: the strip's upper edge is the front.
        face(
            min,
            max,
            UP,
            map([u + d, v, u + d + w, v + d], X, false, Z, true),
        ),
        face(
            min,
            max,
            DOWN,
            map([u + d + w, v, u + d + 2.0 * w, v + d], X, false, Z, true),
        ),
        face(
            min,
            max,
            SOUTH,
            map([u + d, v + d, u + d + w, v + d + h], X, false, Y, true),
        ),
        face(
            min,
            max,
            NORTH,
            map(
                [u + 2.0 * d + w, v + d, u + 2.0 * d + 2.0 * w, v + d + h],
                X,
                true,
                Y,
                true,
            ),
        ),
        face(
            min,
            max,
            WEST,
            map([u, v + d, u + d, v + d + h], Z, true, Y, true),
        ),
        face(
            min,
            max,
            EAST,
            map(
                [u + d + w, v + d, u + 2.0 * d + w, v + d + h],
                Z,
                false,
                Y,
                true,
            ),
        ),
    ]
}

/// The single chest: a 14 by 10 by 14 body, a 14 by 5 by 14 lid resting on
/// it and a latch on the front.
fn chest() -> (Vec<ShapeQuad>, Vec<[[f32; 3]; 2]>) {
    let mut quads = model_box([1.0, 0.0, 1.0], 0.0, 19.0, 14.0, 10.0, 14.0);
    quads.extend(model_box([1.0, 9.0, 1.0], 0.0, 0.0, 14.0, 5.0, 14.0));
    quads.extend(model_box([7.0, 7.0, 15.0], 0.0, 0.0, 2.0, 4.0, 1.0));
    (quads, vec![[[1.0, 0.0, 1.0], [15.0, 14.0, 15.0]]])
}

const BED_LEG: f32 = 3.0;
const BED_TOP: f32 = 9.0;
const BED_SLAB: f32 = 6.0;

/// One half of a bed: a 16 by 16 mattress 6 thick with two legs at the
/// outer end. The head half lies toward south, the foot half toward north,
/// so the pair reads as one bed facing south.
fn bed(head: bool) -> (Vec<ShapeQuad>, Vec<[[f32; 3]; 2]>) {
    // The slab, as a model box lying down: its 16 by 16 faces are the top and
    // bottom, its 6 thick faces the sides and ends.
    let min = [0.0, BED_TOP - BED_SLAB, 0.0];
    let max = [16.0, BED_TOP, 16.0];
    let (u, v) = if head { (0.0, 0.0) } else { (0.0, 22.0) };
    let (w, d) = (16.0, BED_SLAB);
    // The outer end is the far end from the other half.
    let (outer, inner) = if head { (SOUTH, NORTH) } else { (NORTH, SOUTH) };
    let mut quads = vec![
        face(
            min,
            max,
            UP,
            map([u + d, v + d, u + d + w, v + d + 16.0], X, false, Z, true),
        ),
        face(
            min,
            max,
            DOWN,
            map(
                [u + 2.0 * d + w, v + d, u + 2.0 * d + 2.0 * w, v + d + 16.0],
                X,
                false,
                Z,
                true,
            ),
        ),
        face(
            min,
            max,
            outer,
            map([u + d, v, u + d + w, v + d], X, false, Y, true),
        ),
        face(
            min,
            max,
            inner,
            map([u + d + w, v, u + d + 2.0 * w, v + d], X, false, Y, true),
        ),
        face(
            min,
            max,
            WEST,
            map([u, v + d, u + d, v + d + 16.0], Y, false, Z, true),
        ),
        face(
            min,
            max,
            EAST,
            map(
                [u + d + w, v + d, u + 2.0 * d + w, v + d + 16.0],
                Y,
                true,
                Z,
                true,
            ),
        ),
    ];
    // The two legs at the outer corners.
    let (leg_u, leg_v) = if head { (50.0, 6.0) } else { (50.0, 0.0) };
    let leg_z = if head { 13.0 } else { 0.0 };
    for (index, x) in [0.0, 13.0].into_iter().enumerate() {
        let leg_v = if index == 0 { leg_v } else { leg_v + 12.0 };
        quads.extend(model_box(
            [x, 0.0, leg_z],
            leg_u,
            leg_v,
            BED_LEG,
            BED_LEG,
            BED_LEG,
        ));
    }
    (quads, vec![[[0.0, 0.0, 0.0], [16.0, BED_TOP, 16.0]]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, &str)]) -> Vec<(Box<str>, Box<str>)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    fn bounds(quads: &[ShapeQuad]) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for corner in quads.iter().flat_map(|q| q.corners) {
            for axis in 0..3 {
                lo[axis] = lo[axis].min(corner[axis]);
                hi[axis] = hi[axis].max(corner[axis]);
            }
        }
        (lo, hi)
    }

    #[test]
    fn only_chests_and_beds_have_a_shape() {
        assert_eq!(texture_of("chest").as_deref(), Some("entity/chest/normal"));
        assert_eq!(
            texture_of("ender_chest").as_deref(),
            Some("entity/chest/ender")
        );
        assert_eq!(texture_of("red_bed").as_deref(), Some("entity/bed/red"));
        assert_eq!(
            texture_of("light_blue_bed").as_deref(),
            Some("entity/bed/light_blue")
        );
        assert_eq!(texture_of("stone"), None);
        assert_eq!(texture_of("crimson_bed"), None);
        assert!(shape_of("dirt", &[]).is_none());
    }

    #[test]
    fn the_chest_is_fourteen_wide_and_fourteen_high() {
        let shape = shape_of("chest", &props(&[("facing", "south")])).unwrap();
        let (lo, hi) = bounds(&shape.quads);
        assert_eq!(lo, [1.0, 0.0, 1.0]);
        assert_eq!(hi, [15.0, 14.0, 16.0], "the latch sticks out in front");
        assert_eq!(shape.boxes, vec![[[1.0, 0.0, 1.0], [15.0, 14.0, 15.0]]]);
        assert_eq!(shape.quads.len(), 18, "body, lid and latch");
    }

    #[test]
    fn every_texture_coordinate_stays_inside_the_texture() {
        for name in ["chest", "red_bed"] {
            for part in ["head", "foot"] {
                for facing in ["north", "south", "east", "west"] {
                    let shape =
                        shape_of(name, &props(&[("facing", facing), ("part", part)])).unwrap();
                    for uv in shape.quads.iter().flat_map(|q| q.uvs) {
                        assert!(
                            (0.0..=TEXTURE_SIZE).contains(&uv[0])
                                && (0.0..=TEXTURE_SIZE).contains(&uv[1]),
                            "{name} {part} {facing}: {uv:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_latch_faces_the_way_the_chest_does() {
        for (facing, direction) in [
            ("south", SOUTH),
            ("west", WEST),
            ("north", NORTH),
            ("east", EAST),
        ] {
            let shape = shape_of("chest", &props(&[("facing", facing)])).unwrap();
            let reach = shape
                .quads
                .iter()
                .filter(|q| q.direction == direction)
                .flat_map(|q| q.corners)
                .map(|c| match direction {
                    SOUTH => c[2] - 8.0,
                    NORTH => 8.0 - c[2],
                    EAST => c[0] - 8.0,
                    _ => 8.0 - c[0],
                })
                .fold(f32::MIN, f32::max);
            assert_eq!(reach, 8.0, "{facing}: the latch touches the block's edge");
        }
    }

    #[test]
    fn the_chest_front_uses_the_front_strip_of_the_texture() {
        let shape = shape_of("chest", &props(&[("facing", "south")])).unwrap();
        // The body's front is the 14 by 10 rectangle right of the first 14
        // pixels, under the 14 pixel top.
        let front = shape
            .quads
            .iter()
            .find(|q| q.direction == SOUTH && q.corners[0][1] == 10.0 && q.corners[0][0] == 1.0)
            .unwrap();
        assert_eq!(front.uvs[0], [14.0, 33.0], "top-left");
        assert_eq!(front.uvs[2], [28.0, 43.0], "bottom-right");
        assert_eq!(front.uvs[1], [14.0, 43.0]);
        assert_eq!(front.uvs[3], [28.0, 33.0]);
    }

    #[test]
    fn a_turned_chest_keeps_its_texture_mapping() {
        let south = shape_of("chest", &props(&[("facing", "south")])).unwrap();
        let east = shape_of("chest", &props(&[("facing", "east")])).unwrap();
        for (a, b) in south.quads.iter().zip(&east.quads) {
            assert_eq!(a.uvs, b.uvs);
            assert_ne!(a.corners, b.corners);
        }
        assert_eq!(east.quads[2].direction, EAST);
    }

    #[test]
    fn a_bed_half_is_a_slab_with_two_legs_at_its_outer_end() {
        for (part, leg_z) in [("head", 13.0), ("foot", 0.0)] {
            let shape =
                shape_of("red_bed", &props(&[("facing", "south"), ("part", part)])).unwrap();
            let (lo, hi) = bounds(&shape.quads);
            assert_eq!(lo, [0.0, 0.0, 0.0], "{part}");
            assert_eq!(hi, [16.0, 9.0, 16.0], "{part}");
            assert_eq!(shape.quads.len(), 18, "slab and two legs");
            let legs: Vec<f32> = shape
                .quads
                .iter()
                .filter(|q| q.corners.iter().all(|c| c[1] <= 3.0))
                .filter(|q| q.corners.iter().any(|c| c[1] < 3.0) || q.direction == UP)
                .map(|q| q.corners[0][2])
                .collect();
            assert_eq!(legs.len(), 12);
            assert!(
                legs.iter().all(|z| (*z - leg_z).abs() <= 3.0),
                "{part}: {legs:?}"
            );
            assert_eq!(shape.boxes, vec![[[0.0, 0.0, 0.0], [16.0, 9.0, 16.0]]]);
        }
    }

    #[test]
    fn the_mattress_top_is_the_big_square_of_each_half() {
        let head = shape_of("red_bed", &props(&[("facing", "south"), ("part", "head")])).unwrap();
        let top = head
            .quads
            .iter()
            .find(|q| q.direction == UP && q.corners[0][1] == 9.0)
            .unwrap();
        let (u0, u1) = (
            top.uvs.iter().map(|uv| uv[0]).fold(f32::MAX, f32::min),
            top.uvs.iter().map(|uv| uv[0]).fold(f32::MIN, f32::max),
        );
        let (v0, v1) = (
            top.uvs.iter().map(|uv| uv[1]).fold(f32::MAX, f32::min),
            top.uvs.iter().map(|uv| uv[1]).fold(f32::MIN, f32::max),
        );
        assert_eq!([u0, v0, u1, v1], [6.0, 6.0, 22.0, 22.0]);
        let foot = shape_of("red_bed", &props(&[("facing", "south"), ("part", "foot")])).unwrap();
        let top = foot
            .quads
            .iter()
            .find(|q| q.direction == UP && q.corners[0][1] == 9.0)
            .unwrap();
        assert_eq!(
            top.uvs.iter().map(|uv| uv[1]).fold(f32::MAX, f32::min),
            28.0
        );
    }
}
