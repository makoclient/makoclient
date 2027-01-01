//! What the interface is drawn from: one 60 byte record per quad, which `ui.wgsl` turns into four corners.

use bytemuck::{Pod, Zeroable};

use super::Color;
use crate::v774::SpritePlace;
use crate::v774::entities::ITEM_GLINT_SCALE;

/// A plain colour over whole pixels.
pub(super) const FLAT: u32 = 0;
/// Coverage from the glyph atlas, texel by texel.
pub(super) const TEXT: u32 = 1;
/// A picture of the GUI sheet, in its texels.
pub(super) const SPRITE: u32 = 2;
/// A rounded rectangle or its outline.
pub(super) const SHAPE: u32 = 3;
pub(super) const ICON: u32 = 4;
/// Coverage from the glyph atlas, sampled smoothly because the quad turns and scales.
pub(super) const SMOOTH_TEXT: u32 = 5;
pub(super) const THEME: u32 = 6;
pub(super) const CAPE: u32 = 7;
/// A rounded piece of the blurred world.
pub(super) const BLUR: u32 = 8;
/// A rounded rectangle whose edge fades out.
pub(super) const SOFT: u32 = 9;
/// The 1.8.9 glint where either of two pictures is solid.
pub(super) const GLINT: u32 = 10;
/// The 1.21.11 glint over an icon.
pub(super) const ICON_GLINT: u32 = 11;
/// A glyph with colours of its own, texel by texel.
pub(super) const COLOR_TEXT: u32 = 12;
/// The cover of a song.
pub(super) const COVER: u32 = 13;
const KIND: u32 = 0xff;

/// A picture with rounded corners, their radius in `extra`.
pub(super) const ROUND: u32 = 0x100;
/// A turned or slanted quad: `rect` is its top left and top right corner, `extra` the bottom left one.
pub(super) const FREE: u32 = 0x200;
/// The picture lies on its side: its left edge runs along the top of the quad.
pub(super) const TURNED: u32 = 0x400;
/// `clip` cuts something off.
const CLIPPED: u32 = 0x800;
/// A second colour at the bottom, in `extra`.
pub(super) const GRADIENT: u32 = 0x1000;

/// How far a shape reaches past its edge, for the smooth last pixel.
pub(super) const SHAPE_PAD: f32 = 1.0;
/// Parts of a texel a glint's masks are stored in.
const MASK_STEPS: f32 = 8.0;
const COLOR_STEPS: f32 = 65535.0;
/// Parts of a tile that an icon's place under the glint is stored in. Every texel of an atlas is a whole number of them.
const GLINT_STEPS: f32 = 8192.0;

pub(super) type PackedColor = [u16; 4];

pub(super) fn pack_color(color: Color) -> PackedColor {
    color.map(|c| (c * COLOR_STEPS + 0.5) as u16)
}

pub(super) fn unpack_color(color: PackedColor) -> Color {
    color.map(|c| f32::from(c) / COLOR_STEPS)
}

/// A texture rectangle of whole eighths of a texel, `[u, v, width, height]`, in two words.
pub(super) fn pack_mask(mask: [f32; 4]) -> [u32; 2] {
    let [u, v, w, h] = mask.map(|t| u32::from((t * MASK_STEPS + 0.5) as u16));
    [u | (v << 16), w | (h << 16)]
}

/// The clip rectangle as the first pixels inside and the first ones past it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Cut {
    pixels: [u16; 4],
    flag: u32,
}

impl Cut {
    pub(super) const NONE: Self = Self {
        pixels: [0, 0, u16::MAX, u16::MAX],
        flag: 0,
    };

    /// A pixel is inside when its centre is.
    pub(super) fn new(clip: [f32; 4]) -> Self {
        let first = |edge: f32| (edge - 0.5).ceil() as u16;
        let past = |edge: f32| ((edge - 0.5).floor() + 1.0) as u16;
        Self {
            pixels: [first(clip[0]), first(clip[1]), past(clip[2]), past(clip[3])],
            flag: CLIPPED,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub(super) struct Quad {
    /// Left, top, right and bottom in screen pixels.
    rect: [f32; 4],
    /// A picture's rectangle `[u0, v0, u1, v1]`; a shape's half width, half height, corner radius and edge; two masks.
    words: [u32; 4],
    extra: [u32; 2],
    color: PackedColor,
    clip: [u16; 4],
    kind: u32,
}

const _: () = assert!(size_of::<Quad>() == 60);

/// The attributes of [`Quad`], in order.
pub(super) const ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x4,
    1 => Uint32x4,
    2 => Uint32x2,
    3 => Unorm16x4,
    4 => Uint16x4,
    5 => Uint32,
];

impl Quad {
    pub(super) fn new(kind: u32, rect: [f32; 4], color: PackedColor, cut: Cut) -> Self {
        Self {
            rect,
            words: [0; 4],
            extra: [0; 2],
            color,
            clip: cut.pixels,
            kind: kind | cut.flag,
        }
    }

    /// Shows the part `[u0, v0, u1, v1]` of its texture.
    pub(super) fn picture(mut self, part: [f32; 4]) -> Self {
        self.words = part.map(f32::to_bits);
        self
    }

    pub(super) fn shape(mut self, half: [f32; 2], radius: f32, edge: f32) -> Self {
        self.words = [half[0], half[1], radius, edge].map(f32::to_bits);
        self
    }

    pub(super) fn rounded(mut self, radius: f32) -> Self {
        if radius > 0.0 {
            self.kind |= ROUND;
            self.extra[0] = radius.to_bits();
        }
        self
    }

    /// Fades to `color` at the bottom.
    pub(super) fn gradient(mut self, color: PackedColor) -> Self {
        let [r, g, b, a] = color.map(u32::from);
        self.kind |= GRADIENT;
        self.extra = [r | (g << 16), b | (a << 16)];
        self
    }

    pub(super) fn masks(mut self, masks: [[f32; 4]; 2], place: [f32; 4]) -> Self {
        let [first, second] = masks.map(pack_mask);
        self.words = [first[0], first[1], second[0], second[1]];
        self.extra = pack_mask(place);
        self
    }

    /// Shows the glint of a texture that lies at `place` in the game's atlas.
    pub(super) fn under_glint(mut self, place: &SpritePlace) -> Self {
        let steps = |texels: [f32; 2]| {
            let [x, y] =
                [0, 1].map(|i| texels[i] * ITEM_GLINT_SCALE / place.atlas[i] * GLINT_STEPS);
            u32::from(x as u16) | (u32::from(y as u16) << 16)
        };
        self.extra = [steps(place.at), steps(place.size)];
        self
    }

    /// Turns the quad so that `bottom_left` is its fourth corner; `rect` holds the two upper ones.
    pub(super) fn free(mut self, bottom_left: [f32; 2]) -> Self {
        self.kind |= FREE;
        self.extra = bottom_left.map(f32::to_bits);
        self
    }

    pub(super) fn turned(mut self, turned: bool) -> Self {
        if turned {
            self.kind |= TURNED;
        }
        self
    }

    pub(super) fn kind(&self) -> u32 {
        self.kind & KIND
    }

    /// Whether it samples the glyph atlas or the coloured glyphs beside it.
    pub(super) fn is_glyph(&self) -> bool {
        matches!(self.kind(), TEXT | SMOOTH_TEXT | COLOR_TEXT)
    }

    pub(super) fn color(&self) -> Color {
        unpack_color(self.color)
    }

    fn has(&self, flag: u32) -> bool {
        self.kind & flag != 0
    }

    /// Where corner `index` (top left, top right, bottom right, bottom left) is, as in `vs_main`.
    pub(super) fn corner(&self, index: usize) -> [f32; 2] {
        let (right, below) = (matches!(index, 1 | 2), matches!(index, 2 | 3));
        let [x0, y0, x1, y1] = self.rect;
        if !self.has(FREE) {
            return [if right { x1 } else { x0 }, if below { y1 } else { y0 }];
        }
        let [x, y] = if right { [x1, y1] } else { [x0, y0] };
        if !below {
            return [x, y];
        }
        let [left_x, left_y] = self.extra.map(f32::from_bits);
        [x + (left_x - x0), y + (left_y - y0)]
    }

    /// What a picture samples at corner `index`.
    pub(super) fn sample(&self, index: usize) -> [f32; 2] {
        if !matches!(
            self.kind(),
            TEXT | SPRITE | ICON | SMOOTH_TEXT | THEME | CAPE | ICON_GLINT | COLOR_TEXT | COVER
        ) {
            return [0.0; 2];
        }
        let (right, below) = (matches!(index, 1 | 2), matches!(index, 2 | 3));
        let (across, down) = if self.has(TURNED) {
            (below, right)
        } else {
            (right, below)
        };
        let [u0, v0, u1, v1] = self.words.map(f32::from_bits);
        [if across { u1 } else { u0 }, if down { v1 } else { v0 }]
    }

    pub(super) fn fade(&mut self, opacity: f32) {
        let faded = |alpha: u16| (f32::from(alpha) * opacity + 0.5) as u16;
        self.color[3] = faded(self.color[3]);
        if self.has(GRADIENT) {
            let [low, high] = [self.extra[1] & 0xffff, self.extra[1] >> 16];
            self.extra[1] = low | (u32::from(faded(high as u16)) << 16);
        }
    }

    /// Scales around `center`; a shape keeps the smooth edge it had before.
    pub(super) fn scale(&mut self, center: [f32; 2], factor: [f32; 2]) {
        if self.kind() == FLAT {
            self.smooth_edges();
        }
        let scaled = |value: f32, axis: usize| center[axis] + (value - center[axis]) * factor[axis];
        for (at, value) in self.rect.iter_mut().enumerate() {
            *value = scaled(*value, at % 2);
        }
        if self.has(FREE) {
            let [x, y] = self.extra.map(f32::from_bits);
            self.extra = [scaled(x, 0).to_bits(), scaled(y, 1).to_bits()];
        } else if self.has(ROUND) {
            let radius = f32::from_bits(self.extra[0]) * factor[0].min(factor[1]);
            self.extra[0] = radius.to_bits();
        }
    }

    /// Turns a plain rectangle into the same shape with a smooth edge, before it leaves the pixel grid.
    fn smooth_edges(&mut self) {
        let [x0, y0, x1, y1] = self.rect;
        *self = Self {
            rect: [
                x0 - SHAPE_PAD,
                y0 - SHAPE_PAD,
                x1 + SHAPE_PAD,
                y1 + SHAPE_PAD,
            ],
            kind: (self.kind & !KIND) | SHAPE,
            ..*self
        }
        .shape([(x1 - x0) / 2.0, (y1 - y0) / 2.0], 0.0, 0.0);
    }
}

#[cfg(test)]
impl Quad {
    pub(super) fn values(&self) -> [f32; 4] {
        self.words.map(f32::from_bits)
    }

    pub(super) fn words(&self) -> [u32; 4] {
        self.words
    }

    /// Where an icon's glint is sampled at the point `at` of the icon, in tiles, as in `vs_main`.
    pub(super) fn glint_tiles(&self, at: [f32; 2]) -> [f32; 2] {
        let halves = |word: u32| [word & 0xffff, word >> 16].map(|half| half as f32 / GLINT_STEPS);
        let [start, size] = self.extra.map(halves);
        [0, 1].map(|i| start[i] + size[i] * at[i])
    }

    pub(super) fn extra(&self) -> [u32; 2] {
        self.extra
    }

    /// The clip pixels, `None` without a clip.
    pub(super) fn cut(&self) -> Option<[u16; 4]> {
        self.has(CLIPPED).then_some(self.clip)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: PackedColor = [u16::MAX; 4];

    #[test]
    fn the_shader_knows_the_same_kinds_and_flags() {
        let shader = include_str!("../ui.wgsl");
        for (name, value) in [
            ("FLAT", FLAT),
            ("TEXT", TEXT),
            ("SPRITE", SPRITE),
            ("SHAPE", SHAPE),
            ("ICON", ICON),
            ("SMOOTH_TEXT", SMOOTH_TEXT),
            ("THEME", THEME),
            ("CAPE", CAPE),
            ("BLUR", BLUR),
            ("SOFT", SOFT),
            ("GLINT", GLINT),
            ("ICON_GLINT", ICON_GLINT),
            ("COLOR_TEXT", COLOR_TEXT),
            ("COVER", COVER),
            ("KIND", KIND),
            ("ROUND", ROUND),
            ("FREE", FREE),
            ("TURNED", TURNED),
            ("CLIPPED", CLIPPED),
            ("GRADIENT", GRADIENT),
        ] {
            let line = format!("const {name}: u32 = {value}u;");
            assert!(shader.contains(&line), "{line}");
        }
        assert!(shader.contains(&format!("const SHAPE_PAD: f32 = {SHAPE_PAD:.1};")));
        assert!(shader.contains(&format!("const MASK_STEPS: f32 = {MASK_STEPS:.1};")));
        assert!(shader.contains(&format!("const GLINT_STEPS: f32 = {GLINT_STEPS:.1};")));
    }

    #[test]
    fn the_attributes_cover_the_whole_record() {
        let mut at = 0;
        for (location, attribute) in ATTRIBUTES.iter().enumerate() {
            assert_eq!(attribute.shader_location, location as u32);
            assert_eq!(attribute.offset, at);
            at += attribute.format.size();
        }
        assert_eq!(at, size_of::<Quad>() as u64);
    }

    #[test]
    fn colours_of_eight_bits_survive_packing_exactly() {
        for level in 0..=255u8 {
            let value = f32::from(level) / 255.0;
            assert_eq!(unpack_color(pack_color([value; 4])), [value; 4]);
        }
        assert_eq!(pack_color([-1.0, 2.0, f32::NAN, 1.0]), [0, 65535, 0, 65535]);
    }

    #[test]
    fn a_clip_keeps_the_pixels_whose_centre_is_inside() {
        let clips = [
            [10.0, 20.0, 50.0, 80.0],
            [10.4, 20.5, 50.6, 80.5],
            [-5.0, 0.2, 3.49, 9.51],
        ];
        for clip in clips {
            let [x0, y0, x1, y1] = Cut::new(clip).pixels;
            for pixel in 0..100u16 {
                let centre = f32::from(pixel) + 0.5;
                let across = centre >= clip[0] && centre <= clip[2];
                assert_eq!((x0..x1).contains(&pixel), across, "{clip:?} {pixel}");
                let down = centre >= clip[1] && centre <= clip[3];
                assert_eq!((y0..y1).contains(&pixel), down, "{clip:?} {pixel}");
            }
        }
    }

    #[test]
    fn corners_run_clockwise_from_the_top_left() {
        let plain = Quad::new(SPRITE, [1.0, 2.0, 5.0, 8.0], WHITE, Cut::NONE)
            .picture([0.0, 10.0, 16.0, 26.0]);
        let corners: Vec<_> = (0..4).map(|i| plain.corner(i)).collect();
        assert_eq!(corners, [[1.0, 2.0], [5.0, 2.0], [5.0, 8.0], [1.0, 8.0]]);
        let samples: Vec<_> = (0..4).map(|i| plain.sample(i)).collect();
        let upright = [[0.0, 10.0], [16.0, 10.0], [16.0, 26.0], [0.0, 26.0]];
        assert_eq!(samples, upright);
        let slanted = Quad::new(SPRITE, [3.0, 0.0, 7.0, 1.0], WHITE, Cut::NONE)
            .picture([0.0, 10.0, 16.0, 26.0])
            .free([1.0, 6.0])
            .turned(true);
        let corners: Vec<_> = (0..4).map(|i| slanted.corner(i)).collect();
        assert_eq!(corners, [[3.0, 0.0], [7.0, 1.0], [5.0, 7.0], [1.0, 6.0]]);
        let samples: Vec<_> = (0..4).map(|i| slanted.sample(i)).collect();
        let on_its_side = [[0.0, 10.0], [0.0, 26.0], [16.0, 26.0], [16.0, 10.0]];
        assert_eq!(samples, on_its_side);
    }

    #[test]
    fn a_scaled_plain_rectangle_gets_the_smooth_edge_back() {
        let mut quad = Quad::new(FLAT, [2.0, 4.0, 6.0, 10.0], WHITE, Cut::NONE);
        quad.scale([0.0, 0.0], [0.5, 0.5]);
        assert_eq!(quad.kind(), SHAPE);
        assert_eq!(quad.values(), [2.0, 3.0, 0.0, 0.0]);
        assert_eq!(quad.corner(0), [0.5, 1.5]);
        assert_eq!(quad.corner(2), [3.5, 5.5]);
    }

    #[test]
    fn fading_reaches_both_ends_of_a_gradient() {
        let mut quad =
            Quad::new(SHAPE, [0.0; 4], [0, 0, 0, 40000], Cut::NONE).gradient([1, 2, 3, 20000]);
        quad.fade(0.5);
        assert_eq!(quad.color[3], 20000);
        assert_eq!(quad.extra(), [1 | (2 << 16), 3 | (10000 << 16)]);
    }
}
