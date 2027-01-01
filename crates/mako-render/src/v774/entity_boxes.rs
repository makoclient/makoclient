//! Whole entity boxes sent to the GPU as one record of 188 bytes each, in place of 24 vertices of
//! 44; `entity_boxes.wgsl` turns a record into the faces.

use std::ops::Range;
use std::sync::LazyLock;

use bytemuck::{Pod, Zeroable};
use glam::{Vec3, Vec4};

use crate::entities::GLOW_FLOOR;
use crate::player_model::{FACE_POINTS, entity_lights};

use super::entities::{EntityVertex, SHEET_HEIGHT, SHEET_SIZE, behind, gui_shade, lamps};
use super::mob_models::MobQuad;

/// A box the vertex shader `vs_box` turns into the 24 vertices of its faces.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub(super) struct BoxRecord {
    /// Bits 0, 1 and 2 of the index pick the far side in x, y and z.
    corners: [[f32; 3]; 8],
    /// Per face, where its first and third corner are on the sheet, in parts of a texel.
    cuts: [[u16; 4]; 6],
    shades: [f32; 6],
    color: [f32; 4],
    hurt: [u8; 4],
}

pub(super) const FACES: usize = FACE_POINTS.len();
/// Parts a texel is divided into on the sheet.
const TEXEL_PARTS: f32 = 16.0;
/// How far a corner may be from such a part, for the rounding of its coordinates.
const PART_TOLERANCE: f32 = 1.0 / 64.0;
const BOX_ATTRIBUTES: [wgpu::VertexAttribute; 15] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x3,
    4 => Float32x3, 5 => Float32x3, 6 => Float32x3, 7 => Float32x3,
    8 => Uint32x4, 9 => Uint32x4, 10 => Uint32x4,
    11 => Float32x4, 12 => Float32x2, 13 => Float32x4, 14 => Unorm8x4
];

/// One record per instance, read by `vs_box`.
pub(super) const BOX_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: std::mem::size_of::<BoxRecord>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &BOX_ATTRIBUTES,
};

/// The shader of the entity pass, for quads (`vs_quad`) and for boxes (`vs_box`).
pub(super) fn shader_source() -> String {
    let quads = include_str!("entities.wgsl")
        .replace("@vertex", "")
        .replace("fn vs_main(", "fn placed(");
    quads + include_str!("entity_boxes.wgsl")
}

/// Off with `MAKO_V774_BOXES=0`, to compare: every box is then sent as vertices.
static BOXES: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("MAKO_V774_BOXES").is_none_or(|value| value != "0"));

/// Where a texture lies on the sheet, in texels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Cell {
    pub(super) origin: [f32; 2],
    pub(super) size: [f32; 2],
}

impl Cell {
    /// The place on the sheet of a texture coordinate from 0 to 1.
    #[inline]
    pub(super) fn uv(self, uv: [f32; 2]) -> [f32; 2] {
        [
            (self.origin[0] + uv[0] * self.size[0]) / SHEET_SIZE as f32,
            (self.origin[1] + uv[1] * self.size[1]) / SHEET_HEIGHT as f32,
        ]
    }
}

/// How the faces of a box are coloured.
#[derive(Debug, Clone, Copy)]
pub(super) enum Shading {
    /// By the direction they look in, in light this bright, under the lamps of the Nether or those
    /// of the other worlds.
    Lit { brightness: f32, nether: bool },
    /// By the lamps of the screens, in light this bright.
    Gui { brightness: f32 },
    /// Not at all: they glow.
    Glowing,
    /// Like the lamps, but never far below `glow`, the brightness of a hat that shines by itself.
    Radiant { glow: f32, lamps: Lamps },
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Lamps {
    World { nether: bool },
    Gui,
}

impl Shading {
    /// The light on a face that looks this way.
    #[inline]
    pub(super) fn of(self, normal: Vec3) -> f32 {
        match self {
            Self::Lit { brightness, nether } => lamps(normal, nether) * brightness,
            Self::Gui { brightness } => gui_shade(normal) * brightness,
            Self::Glowing => 1.0,
            Self::Radiant { glow, lamps: by } => {
                let shade = match by {
                    Lamps::World { nether } => lamps(normal, nether),
                    Lamps::Gui => gui_shade(normal),
                };
                glow * (GLOW_FLOOR + (1.0 - GLOW_FLOOR) * shade)
            }
        }
    }
}

/// The corners of six quads that are the faces of one box in the order of [`FACE_POINTS`].
fn box_corners(quads: &[MobQuad; FACES]) -> Option<[Vec3; 8]> {
    let [front, back, sides @ ..] = quads;
    let [p0, p1, p3, p2] = front.corners;
    let [p5, p4, p6, p7] = back.corners;
    let points = [p0, p1, p2, p3, p4, p5, p6, p7];
    let whole = sides
        .iter()
        .zip(&FACE_POINTS[2..])
        .all(|(quad, face)| quad.corners == face.map(|point| points[point]));
    (whole && points.iter().all(|point| point.is_finite())).then_some(points)
}

/// The upright rectangle of the sheet a quad shows, if it is one that whole parts can tell.
fn cut(quad: &MobQuad, cell: Cell) -> Option<[u16; 4]> {
    let [
        [left, top],
        [right, top_right],
        [far_right, bottom],
        [far_left, bottom_left],
    ] = quad.uvs;
    if [far_right, top_right, far_left, bottom_left] != [right, top, left, bottom] {
        return None;
    }
    let [x, y] = cell.origin;
    let [width, height] = cell.size;
    let sides = Vec4::new(left, top, right, bottom) * Vec4::new(width, height, width, height);
    let places = (Vec4::new(x, y, x, y) + sides) * TEXEL_PARTS;
    let parts = places.to_array().map(|place| (place + 0.5) as u16);
    (Vec4::from_array(parts.map(f32::from)) - places)
        .abs()
        .cmplt(Vec4::splat(PART_TOLERANCE))
        .all()
        .then_some(parts)
}

fn inside_out(quad: &MobQuad) -> bool {
    let [a, b, c, _] = quad.corners;
    (c - a).cross(b - a).dot(quad.normal) < 0.0
}

fn shades(quads: &[MobQuad; FACES], shading: Shading) -> [f32; FACES] {
    let (brightness, nether) = match shading {
        Shading::Lit { brightness, nether } => (brightness, nether),
        _ => return quads.each_ref().map(|quad| shading.of(quad.normal)),
    };
    let lights = |normal: Vec3| {
        if nether {
            // The two lamps of the Nether shine against each other.
            let light = lamps(normal, true);
            (light, light)
        } else {
            entity_lights(normal)
        }
    };
    let mut shades = [0.0; FACES];
    let pairs = quads.as_chunks::<2>().0;
    for (faces, shades) in pairs.iter().zip(shades.as_chunks_mut::<2>().0) {
        let (light, opposite) = lights(faces[0].normal);
        shades[0] = light.min(1.0) * brightness;
        shades[1] = brightness
            * if faces[1].normal == -faces[0].normal {
                opposite.min(1.0)
            } else {
                lamps(faces[1].normal, nether)
            };
    }
    shades
}

impl BoxRecord {
    /// `None` when the quads are not the six faces of a box, as `push_cube` makes them, or when the box is
    /// turned inside out: `vs_box` lights the back of every face from the side across.
    pub(super) fn new(
        quads: &[MobQuad; FACES],
        cell: Cell,
        shading: Shading,
        color: [f32; 4],
        hurt: [u8; 4],
    ) -> Option<Self> {
        let corners = box_corners(quads)?.map(|corner| corner.to_array());
        if quads.iter().step_by(2).any(inside_out) {
            return None;
        }
        let mut cuts = [[0; 4]; FACES];
        for (quad, place) in quads.iter().zip(&mut cuts) {
            *place = cut(quad, cell)?;
        }
        Some(Self {
            corners,
            cuts,
            shades: shades(quads, shading),
            color,
            hurt,
        })
    }

    fn moved(mut self, by: Vec3) -> Self {
        self.corners = self
            .corners
            .map(|corner| (Vec3::from(corner) + by).to_array());
        self
    }

    /// What `vs_box` in entity_boxes.wgsl makes of this box, step for step.
    fn vertices(&self) -> [EntityVertex; 4 * FACES] {
        const SHEET: [f32; 2] = [
            SHEET_SIZE as f32 * TEXEL_PARTS,
            SHEET_HEIGHT as f32 * TEXEL_PARTS,
        ];
        let [r, g, b, alpha] = self.color;
        std::array::from_fn(|index| {
            let (face, corner) = (index / 4, index % 4);
            let [left, top, right, bottom] = self.cuts[face];
            let u = if corner == 1 || corner == 2 {
                right
            } else {
                left
            };
            let v = if corner >= 2 { bottom } else { top };
            let shade = self.shades[face];
            EntityVertex {
                pos: self.corners[FACE_POINTS[face][corner]],
                uv: [f32::from(u) / SHEET[0], f32::from(v) / SHEET[1]],
                color: [shade * r, shade * g, shade * b, alpha],
                hurt: self.hurt,
                behind: behind(shade, self.shades[face ^ 1]),
            }
        })
    }
}

/// The vertex this far of the way from `a` to `b`.
fn between(a: &EntityVertex, b: &EntityVertex, part: f32) -> EntityVertex {
    let mix = |a: f32, b: f32| a + (b - a) * part;
    EntityVertex {
        pos: std::array::from_fn(|i| mix(a.pos[i], b.pos[i])),
        uv: std::array::from_fn(|i| mix(a.uv[i], b.uv[i])),
        color: std::array::from_fn(|i| mix(a.color[i], b.color[i])),
        hurt: a.hurt,
        behind: a.behind,
    }
}

/// Adds what of `quad` lies inside `rect` (left, top, right, bottom), as quads: each side of `rect`
/// cuts at most one corner off, so there are at most eight.
fn crop_quad(
    quad: [EntityVertex; 4],
    [left, top, right, bottom]: [f32; 4],
    out: &mut Vec<EntityVertex>,
) {
    let mut shape = [quad[0]; 8];
    shape[..4].copy_from_slice(&quad);
    let mut len = 4;
    for (axis, limit, side) in [
        (0, left, 1.0),
        (1, top, 1.0),
        (0, right, -1.0),
        (1, bottom, -1.0),
    ] {
        let within = |vertex: &EntityVertex| (vertex.pos[axis] - limit) * side;
        let before = shape;
        let corners = &before[..len];
        len = 0;
        let mut add = |vertex| {
            if let Some(corner) = shape.get_mut(len) {
                *corner = vertex;
                len += 1;
            }
        };
        for (a, b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            let (from, to) = (within(a), within(b));
            if from >= 0.0 {
                add(*a);
            }
            if (from >= 0.0) != (to >= 0.0) {
                let mut cut = between(a, b, from / (from - to));
                cut.pos[axis] = limit;
                add(cut);
            }
        }
    }
    for i in (1..len.saturating_sub(1)).step_by(2) {
        out.extend([
            shape[0],
            shape[i],
            shape[i + 1],
            shape[(i + 2).min(len - 1)],
        ]);
    }
}

/// Boxes drawn between the vertices of a [`BoxedQuads`].
#[derive(Debug, Clone, Copy)]
struct Cut {
    /// The number of vertices drawn before them.
    at: usize,
    first: usize,
    len: usize,
}

/// A part of a [`BoxedQuads`] that is one draw.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Run {
    Quads(Range<u32>),
    Boxes(Range<u32>),
}

/// Fewer boxes than this between other quads are sent as vertices, so a crowd that holds things
/// does not cost two draws for each of its mobs. An armoured player has about 20.
const SHORTEST_BOX_RUN: usize = 16;

/// Quads in drawing order, the boxes among them as records.
#[derive(Debug, Default)]
pub(super) struct BoxedQuads {
    vertices: Vec<EntityVertex>,
    boxes: Vec<BoxRecord>,
    cuts: Vec<Cut>,
}

impl BoxedQuads {
    pub(super) fn clear(&mut self) {
        self.vertices.clear();
        self.boxes.clear();
        self.cuts.clear();
    }

    pub(super) fn is_empty(&self) -> bool {
        self.vertices.is_empty() && self.boxes.is_empty()
    }

    pub(super) fn quad_count(&self) -> usize {
        self.vertices.len() / 4 + self.boxes.len() * FACES
    }

    pub(super) fn vertices(&self) -> &[EntityVertex] {
        &self.vertices
    }

    pub(super) fn boxes(&self) -> &[BoxRecord] {
        &self.boxes
    }

    /// The list to add quads that are no box to, four vertices each.
    #[inline]
    pub(super) fn loose(&mut self) -> &mut Vec<EntityVertex> {
        if let Some(&cut) = self.cuts.last()
            && cut.at == self.vertices.len()
            && cut.len < SHORTEST_BOX_RUN
        {
            self.vertices
                .extend(self.boxes[cut.first..].iter().flat_map(BoxRecord::vertices));
            self.boxes.truncate(cut.first);
            self.cuts.pop();
        }
        &mut self.vertices
    }

    /// Adds the first six of `quads` as one record if they are a box. `take` tells which quads are
    /// drawn at all.
    #[inline]
    pub(super) fn push_box<'a>(
        &mut self,
        quads: &'a [MobQuad],
        take: impl Fn(&MobQuad) -> bool,
        record: impl FnOnce(&[MobQuad; FACES]) -> Option<BoxRecord>,
    ) -> Option<&'a [MobQuad]> {
        let (faces, rest) = quads.split_first_chunk::<FACES>()?;
        if !*BOXES || !faces.iter().all(take) {
            return None;
        }
        self.push_record(record(faces)?);
        Some(rest)
    }

    #[inline]
    fn push_record(&mut self, record: BoxRecord) {
        let at = self.vertices.len();
        match self.cuts.last_mut() {
            Some(cut) if cut.at == at => cut.len += 1,
            _ => self.cuts.push(Cut {
                at,
                first: self.boxes.len(),
                len: 1,
            }),
        }
        self.boxes.push(record);
    }

    /// Adds all of `other` in its order, moved.
    pub(super) fn append(&mut self, other: &Self, by: Vec3) {
        for run in other.runs() {
            match run {
                Run::Quads(quads) => {
                    let vertices = quads.start as usize * 4..quads.end as usize * 4;
                    let moved = other.vertices[vertices].iter().map(|v| v.moved(by));
                    self.loose().extend(moved);
                }
                Run::Boxes(boxes) => {
                    for record in &other.boxes[boxes.start as usize..boxes.end as usize] {
                        self.push_record(record.moved(by));
                    }
                }
            }
        }
    }

    /// What to draw, in order: ranges of quads and of boxes.
    pub(super) fn runs(&self) -> impl Iterator<Item = Run> {
        let quads = |from: usize, to: usize| {
            (to > from).then_some(Run::Quads((from / 4) as u32..(to / 4) as u32))
        };
        let starts = std::iter::once(0).chain(self.cuts.iter().map(|cut| cut.at));
        let last = self.cuts.last().map_or(0, |cut| cut.at);
        self.cuts
            .iter()
            .zip(starts)
            .flat_map(move |(cut, from)| {
                let boxes = cut.first as u32..(cut.first + cut.len) as u32;
                [quads(from, cut.at), Some(Run::Boxes(boxes))]
            })
            .chain([quads(last, self.vertices.len())])
            .flatten()
    }

    /// The quads after the first `quads` in drawing order, as vertices.
    pub(super) fn vertices_after(&self, quads: usize) -> impl Iterator<Item = EntityVertex> {
        let mut skip = quads;
        self.runs().flat_map(move |run| {
            let len = match &run {
                Run::Quads(quads) => quads.len(),
                Run::Boxes(boxes) => boxes.len() * FACES,
            };
            let skipped = skip.min(len);
            skip -= skipped;
            let (vertices, boxes) = match run {
                Run::Quads(quads) => {
                    let from = quads.start as usize + skipped;
                    (&self.vertices[from * 4..quads.end as usize * 4], &[][..])
                }
                Run::Boxes(boxes) => {
                    let from = boxes.start as usize + skipped / FACES;
                    (&[][..], &self.boxes[from..boxes.end as usize])
                }
            };
            let boxes = boxes.iter().flat_map(BoxRecord::vertices);
            vertices.iter().copied().chain(boxes)
        })
    }

    /// Keeps only what lies inside `rect` (left, top, right, bottom), in the same order.
    pub(super) fn crop(&mut self, rect: [f32; 4]) {
        let all = self.flattened();
        self.clear();
        for &quad in all.as_chunks::<4>().0 {
            crop_quad(quad, rect, &mut self.vertices);
        }
    }

    /// Every quad as vertices, in drawing order.
    pub(super) fn flattened(&self) -> Vec<EntityVertex> {
        self.vertices_after(0).collect()
    }
}

#[cfg(test)]
mod tests {
    use glam::Mat4;

    use super::*;
    use crate::mob_parts::c;
    use crate::v774::entities::winding;
    use crate::v774::mob_models::push_cube;

    const CELL: Cell = Cell {
        origin: [384.0, 128.0],
        size: [64.0, 32.0],
    };

    fn cube(count: usize) -> Vec<MobQuad> {
        let mut quads = Vec::new();
        for i in 0..count {
            let m = Mat4::from_translation(Vec3::new(i as f32, 64.0, -7.5))
                * Mat4::from_rotation_y(0.4)
                * Mat4::from_rotation_x(1.2);
            let cube = c([4.0, 8.0], [-1.0, 2.0, -3.0], [2.0, 5.0, 4.0]).grow(0.25);
            let uv = [1.0 / 64.0, 1.0 / 32.0];
            push_cube(&mut quads, m, &cube, uv, "part", false, false);
        }
        quads
    }

    /// The area on the screen and the same weighted by a coordinate of the texture.
    fn area(vertices: &[EntityVertex]) -> [f32; 2] {
        let mut sums = [0.0; 2];
        for quad in vertices.as_chunks::<4>().0 {
            for [a, b, c] in [[0, 1, 2], [0, 2, 3]].map(|corners| corners.map(|i| quad[i])) {
                let [p, q] = [b, c].map(|v| [v.pos[0] - a.pos[0], v.pos[1] - a.pos[1]]);
                let half = (p[0] * q[1] - p[1] * q[0]) / 2.0;
                sums[0] += half;
                sums[1] += half * (a.uv[0] + b.uv[0] + c.uv[0]) / 3.0;
            }
        }
        sums
    }

    #[test]
    fn a_window_cuts_its_mob_off_at_the_frame() {
        let corner = |x: f32, y: f32| EntityVertex {
            pos: [x, y, 2.0 * x],
            uv: [x, y],
            color: [1.0; 4],
            hurt: [0; 4],
            behind: 0.5,
        };
        let square = [(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)].map(|(x, y)| corner(x, y));
        let tilted =
            [(4.0, -2.0), (10.0, 4.0), (4.0, 10.0), (-2.0, 4.0)].map(|(x, y)| corner(x, y));
        let cropped = |quad, rect| {
            let mut out = Vec::new();
            crop_quad(quad, rect, &mut out);
            out
        };
        let whole = cropped(square, [-1.0, -1.0, 9.0, 9.0]);
        assert_eq!(whole.len(), 4);
        assert!(whole.iter().zip(&square).all(|(a, b)| a.pos == b.pos));
        assert!(cropped(square, [9.0, 0.0, 12.0, 8.0]).is_empty());
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        let part = cropped(square, [2.0, 1.0, 5.0, 20.0]);
        let [covers, shows] = area(&part);
        assert!(near(covers, 21.0) && near(shows, 21.0 * 3.5));
        // A square on its corner loses all four: a shape with eight.
        let eight = cropped(tilted, [0.0, 0.0, 8.0, 8.0]);
        assert_eq!(eight.len(), 12);
        assert!(near(area(&eight)[0], 72.0 - 4.0 * 4.0));
        for EntityVertex {
            pos, uv, behind, ..
        } in part.iter().chain(&eight)
        {
            assert_eq!(*behind, 0.5);
            assert!(near(uv[0], pos[0]) && near(uv[1], pos[1]) && near(pos[2], 2.0 * pos[0]));
        }
    }

    #[test]
    fn a_box_is_cut_like_its_faces() {
        let mut quads = BoxedQuads::default();
        for faces in cube(20).as_chunks::<FACES>().0 {
            quads.push_record(record(faces).unwrap());
        }
        let before = area(&quads.flattened());
        let all = quads.flattened();
        quads.crop([-100.0, -100.0, 100.0, 100.0]);
        assert_eq!(area(&quads.flattened()), before);
        assert_eq!(quads.flattened().len(), all.len());
        quads.crop([3.0, -100.0, 5.0, 100.0]);
        assert!(!quads.is_empty() && quads.quad_count() < all.len() / 4);
        for vertex in quads.flattened() {
            assert!((3.0..=5.0).contains(&vertex.pos[0]));
        }
    }

    fn record(faces: &[MobQuad; FACES]) -> Option<BoxRecord> {
        BoxRecord::new(
            faces,
            CELL,
            Shading::Lit {
                brightness: 0.8,
                nether: false,
            },
            [0.5, 0.75, 1.0, 1.0],
            [1, 2, 3, 255],
        )
    }

    fn push(list: &mut BoxedQuads, mut quads: &[MobQuad]) {
        while let Some(rest) = list.push_box(quads, |_| true, record) {
            quads = rest;
        }
        assert!(quads.is_empty());
    }

    #[test]
    fn inside_out_agrees_with_the_winding() {
        let mirrored = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        for turn in 0..64 {
            let angle = turn as f32 * 0.37;
            let m = Mat4::from_translation(Vec3::new(31.5, -64.0, angle))
                * Mat4::from_rotation_y(angle)
                * Mat4::from_rotation_z(angle * 3.0);
            for m in [m, m * mirrored] {
                for size in [
                    [4.0, 6.0, 2.0],
                    [0.0, 6.0, 2.0],
                    [4.0, 0.0, 2.0],
                    [4.0, 6.0, 0.0],
                ] {
                    let mut quads = Vec::new();
                    let cube = c([4.0, 8.0], [-1.0, 2.0, -3.0], size);
                    let uv = [1.0 / 64.0, 1.0 / 32.0];
                    push_cube(&mut quads, m, &cube, uv, "part", false, false);
                    for quad in &quads {
                        assert_eq!(inside_out(quad), winding(quad) < 0.0, "{size:?} {turn}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_record_makes_the_vertices_of_its_quads() {
        let quads = cube(1);
        let record = record(quads.first_chunk().unwrap()).unwrap();
        for (i, vertex) in record.vertices().iter().enumerate() {
            let quad = &quads[i / 4];
            assert_eq!(vertex.pos, quad.corners[i % 4].to_array());
            let texel =
                [0, 1].map(|axis| CELL.origin[axis] + quad.uvs[i % 4][axis] * CELL.size[axis]);
            assert!((vertex.uv[0] * SHEET_SIZE as f32 - texel[0]).abs() < 1e-3);
            assert!((vertex.uv[1] * SHEET_HEIGHT as f32 - texel[1]).abs() < 1e-3);
            let shade = lamps(quad.normal, false) * 0.8;
            assert_eq!(vertex.color, [shade * 0.5, shade * 0.75, shade, 1.0]);
            assert_eq!(vertex.hurt, [1, 2, 3, 255]);
        }
    }

    /// From behind a face is lit as if it looked at the viewer: `vs_box` takes the light of the face
    /// across from it, its neighbour in the record.
    #[test]
    fn the_face_across_has_the_light_of_the_turned_normal() {
        let quads = cube(1);
        let quads = quads.first_chunk().unwrap();
        let brightness = 0.7;
        for nether in [false, true] {
            let shades = shades(quads, Shading::Lit { brightness, nether });
            for (face, quad) in quads.iter().enumerate() {
                let turned = lamps(-quad.normal, nether) * brightness;
                assert!((shades[face ^ 1] - turned).abs() < 1e-6, "face {face}");
            }
        }
        // The lamps of the screens turn the normal themselves.
        let shades = shades(quads, Shading::Gui { brightness });
        for faces in shades.as_chunks::<2>().0 {
            assert!((faces[0] - faces[1]).abs() < 1e-6);
        }
    }

    #[test]
    fn only_the_whole_faces_of_one_box_are_a_record() {
        let whole = cube(1);
        let is_box = |quads: &[MobQuad]| record(quads.first_chunk().unwrap()).is_some();
        assert!(is_box(&whole));
        for face in 0..FACES {
            let mut moved = whole.clone();
            moved[face].corners[2].y += 0.5;
            assert!(!is_box(&moved), "face {face}");
            let mut turned = whole.clone();
            turned[face].uvs.rotate_left(1);
            assert!(!is_box(&turned), "face {face}");
            let mut fine = whole.clone();
            fine[face].uvs = fine[face].uvs.map(|[u, v]| [u + 0.03 / 64.0, v]);
            assert!(!is_box(&fine), "face {face}");
        }
        let mut lost = whole.clone();
        for quad in &mut lost {
            quad.corners = quad.corners.map(|_| Vec3::splat(f32::INFINITY));
        }
        assert!(!is_box(&lost));
        let mut swapped = whole;
        swapped.swap(2, 3);
        assert!(!is_box(&swapped));
    }

    #[test]
    fn boxes_stay_in_order_between_quads_and_short_runs_become_vertices() {
        let vertex = EntityVertex::zeroed();
        let mut list = BoxedQuads::default();
        push(&mut list, &cube(SHORTEST_BOX_RUN));
        list.loose().extend([vertex; 4]);
        push(&mut list, &cube(SHORTEST_BOX_RUN - 1));
        list.loose().extend([vertex; 4]);
        push(&mut list, &cube(1));
        let long = SHORTEST_BOX_RUN as u32;
        let quads = 2 + (long - 1) * FACES as u32;
        assert_eq!(
            list.runs().collect::<Vec<_>>(),
            [
                Run::Boxes(0..long),
                Run::Quads(0..quads),
                Run::Boxes(long..long + 1)
            ]
        );
        assert_eq!(list.quad_count(), list.flattened().len() / 4);
        let long = cube(SHORTEST_BOX_RUN);
        for (quad, vertices) in long.iter().zip(list.flattened().as_chunks::<4>().0) {
            assert_eq!(vertices[0].pos, quad.corners[0].to_array());
        }
        // What was drawn first can be left out, also once a short run has become vertices.
        let all = list.flattened();
        for quads in [
            0,
            FACES,
            SHORTEST_BOX_RUN * FACES,
            list.quad_count() - FACES,
        ] {
            let rest: Vec<_> = list.vertices_after(quads).map(|v| v.pos).collect();
            let expected: Vec<_> = all[quads * 4..].iter().map(|v| v.pos).collect();
            assert_eq!(rest, expected);
        }
        list.clear();
        assert!(list.is_empty());
        assert_eq!(list.runs().count(), 0);
    }

    /// The constant words of the shader hold `FACE_POINTS`.
    #[test]
    fn the_shader_knows_the_corners_of_the_faces() {
        let source = include_str!("entity_boxes.wgsl");
        for (name, faces) in [("01", 0), ("23", 2), ("45", 4)] {
            let word = FACE_POINTS[faces..faces + 2]
                .iter()
                .flatten()
                .rev()
                .fold(0u32, |word, &point| (word << 4) | point as u32);
            let line = format!("const POINTS_{name}: u32 = {word:#010x}u;");
            assert!(source.contains(&line), "{line}");
        }
    }
}
