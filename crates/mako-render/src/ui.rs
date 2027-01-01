use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::deferred::Deferred;
use crate::frame_arena::FrameArena;
use crate::frame_uniforms::{FrameUniforms, Slot, slot_binding};
use crate::queue_gate::GatedQueue;

const ATLAS_SIZE: u32 = 1024;
const GUI_WIDTH: u32 = mako_assets::GUI_ATLAS_SIZE;
const GUI_HEIGHT: u32 = mako_assets::GUI_ATLAS_HEIGHT;
/// Rows `set_gui` copies, as (first row, count). The glyph and skull rows between them are
/// filled while the game runs.
const GUI_UPLOADS: [(u32, u32); 2] = [
    (0, mako_assets::GUI_GLYPH_TOP),
    (
        mako_assets::GUI_ICONS_EXTRA_TOP,
        mako_assets::GUI_ICONS_EXTRA_HEIGHT,
    ),
];

/// The GUI sheet is spread over textures, so that the parts few players need take memory only when they are used.
struct GuiPart {
    /// Which of [`GUI_SHEETS`].
    sheet: usize,
    /// The first row in the GUI sheet and the number of rows.
    top: u32,
    rows: u32,
    /// The first row in the texture.
    to: u32,
}

/// Label and height of each texture; all are as wide as the GUI sheet.
const GUI_SHEETS: [(&str, u32); 3] = [
    ("ui gui sheets", mako_assets::GUI_GLYPH_TOP + SKULL_ROWS),
    ("ui glyph cells", CELL_ROWS),
    (
        "ui high resolution icons",
        mako_assets::GUI_ICONS_EXTRA_HEIGHT,
    ),
];
const CELL_ROWS: u32 = mako_assets::GUI_SKULL_TOP - mako_assets::GUI_GLYPH_TOP;
const SKULL_ROWS: u32 = mako_assets::GUI_ICONS_EXTRA_TOP - mako_assets::GUI_SKULL_TOP;
const GUI_PARTS: [GuiPart; 4] = [
    GuiPart {
        sheet: 0,
        top: 0,
        rows: mako_assets::GUI_GLYPH_TOP,
        to: 0,
    },
    GuiPart {
        sheet: 1,
        top: mako_assets::GUI_GLYPH_TOP,
        rows: CELL_ROWS,
        to: 0,
    },
    GuiPart {
        sheet: 0,
        top: mako_assets::GUI_SKULL_TOP,
        rows: SKULL_ROWS,
        to: mako_assets::GUI_GLYPH_TOP,
    },
    GuiPart {
        sheet: 2,
        top: mako_assets::GUI_ICONS_EXTRA_TOP,
        rows: mako_assets::GUI_ICONS_EXTRA_HEIGHT,
        to: 0,
    },
];

/// The size of the pictures callers hand in (server favicons); they are stored at twice that, see `ICON_CELL`.
pub const ICON_SIZE: u32 = 64;
/// One slot of the icon texture. 128 keeps a 128x128 picture (the unknown server and pack icons) sharp, as the real
/// client draws its texture at full resolution; a 64x64 picture is doubled, which samples the same texels.
const ICON_CELL: u32 = 128;
const ICON_COLS: u32 = 8;
const ICON_ROWS: u32 = 14;
pub const ICON_SLOTS: u16 = (ICON_COLS * ICON_ROWS) as u16;
const CAPE_FACE: (u32, u32) = crate::entities::HD_CAPE_FRONT;
pub const CAPE_FACES: u16 = 48;
const CAPE_COLUMNS: u32 = 8;
const CAPE_SHEET: (u32, u32) = (
    CAPE_FACE.0 * CAPE_COLUMNS,
    CAPE_FACE.1 * (CAPE_FACES as u32).div_ceil(CAPE_COLUMNS),
);

fn cape_origin(slot: u16) -> (u32, u32) {
    let slot = u32::from(slot);
    (
        slot % CAPE_COLUMNS * CAPE_FACE.0,
        slot / CAPE_COLUMNS * CAPE_FACE.1,
    )
}
/// How wide and high the cover of a song is. Below it lies a copy of half the size for small places.
pub const SONG_COVER: u32 = 128;
const SONG_COVER_SHEET: (u32, u32) = (SONG_COVER, SONG_COVER / 2 * 3);
const GLINT_SIZE: u32 = mako_assets::GLINT_SIZE;
const ICON_SHEET: (u32, u32) = (ICON_COLS * ICON_CELL, ICON_ROWS * ICON_CELL);
const GLYPH_PADDING: u32 = 1;
const GLYPH_COLUMNS: u32 = GUI_WIDTH / mako_assets::GLYPH_CELL;
const GLYPH_SLOTS: u32 = GLYPH_COLUMNS * mako_assets::GUI_GLYPH_ROWS;
const MAX_TEXT_PX: f32 = 256.0;
const REGULAR_TTF: &[u8] = include_bytes!("../assets/fonts/Poppins-Regular.ttf");
pub(crate) const SEMIBOLD_TTF: &[u8] = include_bytes!("../assets/fonts/Poppins-SemiBold.ttf");
const BRAND_TTF: &[u8] = include_bytes!("../assets/fonts/Tektur-SemiBold.ttf");

mod color_glyphs;
mod glyph_table;
mod glyph_uploads;
mod kept;
mod lazy_texture;
mod mc_text;
mod pictures;
mod quad;
mod retained;
use color_glyphs::{COLOR_SIZE, ColorGlyphs};
use glyph_table::GlyphTable;
use glyph_uploads::GlyphUploads;
pub use kept::Kept;
use lazy_texture::LazyTexture;
pub use mc_text::{TextStyle, mc_factor};
pub use pictures::{Motion, Picture, Pictures, Scaling, resized};
pub(crate) use pictures::{is_whole, shown_at};
use quad::{Cut, Quad, SHAPE_PAD, pack_color};
use retained::Retained;

pub type Color = [f32; 4];

const VANILLA_GLINT_TINT: Color = [0.5, 0.25, 0.8, 1.0];
/// The whole theme image as a `[u0, v0, u1, v1]` region.
pub const FULL_REGION: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const NO_CLIP: [f32; 4] = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];

pub const fn rgb(hex: u32) -> Color {
    rgba(hex, 1.0)
}

pub const fn rgba(hex: u32, alpha: f32) -> Color {
    [
        ((hex >> 16) & 0xff) as f32 / 255.0,
        ((hex >> 8) & 0xff) as f32 / 255.0,
        (hex & 0xff) as f32 / 255.0,
        alpha,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    SemiBold,
    Brand,
}

#[derive(Debug, Clone, Copy)]
struct Glyph {
    uv: [f32; 4],
    width: f32,
    height: f32,
    xmin: f32,
    ymin: f32,
    advance: f32,
}

/// The glyphs of one weight at one pixel size.
struct Face {
    weight: Weight,
    px: u16,
    glyphs: GlyphTable<Option<Glyph>>,
}

/// A new glyph cell: its slot and its pixels.
type GlyphCell = (u32, Box<[u8; mako_assets::GLYPH_CELL_BYTES]>);

pub const LINE_HEIGHT: f32 = 1.5;
const CAP_HEIGHT: f32 = 0.7;

pub struct Ui {
    regular: fontdue::Font,
    semibold: fontdue::Font,
    brand: fontdue::Font,
    faces: Vec<Face>,
    /// The face the last glyph came from; a line of text stays in one.
    face: usize,
    uploads: GlyphUploads,
    /// Glyphs with colours of their own.
    colored: ColorGlyphs,
    /// Goes up when glyphs may have moved in their textures, so kept quads are drawn again.
    generation: u32,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    quads: Vec<Quad>,
    model_split: Option<u32>,
    blur_split: Option<u32>,
    invert: std::ops::Range<u32>,
    scale: f32,
    width: f32,
    height: f32,
    clip: [f32; 4],
    /// `clip` as the quads carry it.
    cut: Cut,
    icon_nudge: f32,
    glint_time: f32,
    glint_tint: Color,
    /// The 1.21.11 item glint's clock and Glint Strength.
    item_glint: (crate::v774::GlintClock, f32),
    /// Where the texture of each layer of the icon in an atlas slot lies in the game's atlas.
    icon_glints: HashMap<u16, Vec<crate::v774::SpritePlace>>,
    cells: HashMap<u64, u32>,
    cells_full: bool,
    cell_uploads: Vec<GlyphCell>,
    blurs: bool,
    /// A glyph was left out: its page is missing or there was no free cell.
    unfinished: bool,
    mc: Option<mc_text::McState>,
    /// The game font while it is set aside, see `swap_mc_font`.
    parked_mc: Option<mc_text::McState>,
    named_fonts: std::sync::Arc<crate::mc_font::NamedFonts>,
    /// The fonts of `named_fonts` that texts have used, by their number. While one draws, the game
    /// font waits in its place.
    named: Vec<Option<mc_text::McState>>,
    /// The font of the last `wide_glyph`.
    wide: Option<mc_text::McState>,
    /// The text field of this frame that has the keyboard.
    typing: Option<[f32; 4]>,
    /// Where each baked particle shape sits in the glyph atlas, small and large; baked on first use.
    particles: [[Option<[f32; 4]>; 2]; PARTICLE_SHAPES],
    /// Glyph atlas rectangles of `mask_icon` pictures, by picture address and pixel size.
    masks: HashMap<(usize, u32), [f32; 4]>,
    pictures: Pictures,
}

impl Ui {
    pub fn new() -> Self {
        let settings = fontdue::FontSettings {
            load_substitutions: false,
            ..fontdue::FontSettings::default()
        };
        let load = |bytes| match fontdue::Font::from_bytes(bytes, settings) {
            Ok(font) => font,
            Err(error) => panic!("bundled UI font is invalid: {error}"),
        };
        Self {
            regular: load(REGULAR_TTF),
            semibold: load(SEMIBOLD_TTF),
            brand: load(BRAND_TTF),
            faces: Vec::new(),
            face: 0,
            uploads: GlyphUploads::default(),
            colored: ColorGlyphs::default(),
            generation: 0,
            shelf_x: GLYPH_PADDING,
            shelf_y: GLYPH_PADDING,
            shelf_h: 0,
            quads: Vec::new(),
            model_split: None,
            blur_split: None,
            invert: 0..0,
            scale: 1.0,
            width: 1.0,
            height: 1.0,
            clip: NO_CLIP,
            cut: Cut::NONE,
            icon_nudge: 0.0,
            glint_time: 0.0,
            glint_tint: VANILLA_GLINT_TINT,
            item_glint: (crate::v774::GlintClock::new(0.0, 0.5), 0.75),
            icon_glints: HashMap::new(),
            cells: HashMap::new(),
            cells_full: false,
            cell_uploads: Vec::new(),
            blurs: false,
            unfinished: false,
            mc: None,
            parked_mc: None,
            named_fonts: Default::default(),
            named: Vec::new(),
            wide: None,
            typing: None,
            particles: [[None; 2]; PARTICLE_SHAPES],
            masks: HashMap::new(),
            pictures: Default::default(),
        }
    }

    pub fn set_glint_tint(&mut self, tint: [f32; 3]) {
        self.glint_tint = if tint.iter().all(|c| c.is_finite()) {
            [tint[0], tint[1], tint[2], 1.0]
        } else {
            VANILLA_GLINT_TINT
        };
    }

    /// The moment and the Glint Strength of the 1.21.11 item glint ([`Self::glint_icon`]).
    pub fn set_item_glint(&mut self, clock: crate::v774::GlintClock, strength: f32) {
        self.item_glint = (clock, strength);
    }

    /// Where the layers of the icon in `slot` lie in the game's atlas, for its glint.
    pub fn set_icon_glint(&mut self, slot: u16, layers: Vec<crate::v774::SpritePlace>) {
        self.icon_glints.insert(slot, layers);
    }

    pub fn set_glint_time(&mut self, seconds: f32) {
        self.glint_time = if seconds.is_finite() { seconds } else { 0.0 };
    }

    pub fn begin(&mut self, width_px: u32, height_px: u32, scale: f32) {
        self.quads.clear();
        self.blurs = false;
        self.model_split = None;
        self.blur_split = None;
        self.invert = 0..0;
        self.restore_clip(NO_CLIP);
        self.icon_nudge = 0.0;
        self.typing = None;
        if self.cells_full {
            self.cells_full = false;
            self.cells.clear();
            self.generation = self.generation.wrapping_add(1);
        }
        self.scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        self.width = width_px.max(1) as f32;
        self.height = height_px.max(1) as f32;
    }

    /// Says that keys pressed now go into the text at this place.
    pub fn typing_at(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.typing = Some([x, y, width, height]);
    }

    /// The place of the text field that has the keyboard, in pixels of the window.
    pub fn typing(&self) -> Option<[f32; 4]> {
        self.typing.map(|place| place.map(|at| at * self.scale))
    }

    pub fn has_blur(&self) -> bool {
        self.blurs
    }

    pub fn size(&self) -> (f32, f32) {
        (self.width / self.scale, self.height / self.scale)
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn set_scale(&mut self, scale: f32) {
        if scale.is_finite() && scale > 0.0 {
            self.scale = scale;
        }
    }

    /// Moves where `icon` samples by this many texels until the next `begin`. A 64 texel icon
    /// drawn 32 pixels wide puts every pixel centre between two texels, and each column of slots
    /// would round its own way.
    pub fn set_icon_nudge(&mut self, texels: f32) {
        self.icon_nudge = texels;
    }

    pub fn set_clip(&mut self, rect: Option<(f32, f32, f32, f32)>) {
        let s = self.scale;
        self.restore_clip(match rect {
            Some((x, y, w, h)) => [x * s, y * s, (x + w) * s, (y + h) * s],
            None => NO_CLIP,
        });
    }

    /// Clips to `rect` inside the clip already set, and gives that one back for `restore_clip`.
    pub fn narrow_clip(&mut self, (x, y, w, h): (f32, f32, f32, f32)) -> [f32; 4] {
        let old = self.clip;
        let s = self.scale;
        self.restore_clip([
            old[0].max(x * s),
            old[1].max(y * s),
            old[2].min((x + w) * s),
            old[3].min((y + h) * s),
        ]);
        old
    }

    pub fn restore_clip(&mut self, clip: [f32; 4]) {
        self.clip = clip;
        self.cut = if clip == NO_CLIP {
            Cut::NONE
        } else {
            Cut::new(clip)
        };
    }

    fn quad_of(&self, kind: u32, rect: [f32; 4], color: Color) -> Quad {
        Quad::new(kind, rect, pack_color(color), self.cut)
    }

    /// Left, top, right and bottom of a rectangle in pixels.
    fn pixels(&self, x: f32, y: f32, w: f32, h: f32) -> [f32; 4] {
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        [x, y, x + w, y + h]
    }

    /// Half the width and height in pixels, and the corner radius: at most half the shorter side.
    fn half_and_radius(&self, w: f32, h: f32, radius: f32) -> ([f32; 2], f32) {
        let s = self.scale;
        let half = [w * s / 2.0, h * s / 2.0];
        (half, (radius * s).clamp(0.0, half[0].min(half[1])))
    }

    /// A rounded shape that reaches `pad` pixels past its edge.
    fn shape(
        &self,
        kind: u32,
        (x, y, w, h): (f32, f32, f32, f32),
        color: Color,
        radius: f32,
        (edge, pad): (f32, f32),
    ) -> Quad {
        let [x0, y0, x1, y1] = self.pixels(x, y, w, h);
        let (half, radius) = self.half_and_radius(w, h, radius);
        self.quad_of(kind, [x0 - pad, y0 - pad, x1 + pad, y1 + pad], color)
            .shape(half, radius, edge)
    }

    pub fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: Color) {
        self.straight_line(from, to, width, color, true);
    }

    /// A straight line with flat ends, from `from` to `to` exactly (no round caps), `width` wide.
    pub fn flat_line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: Color) {
        self.straight_line(from, to, width, color, false);
    }

    fn straight_line(
        &mut self,
        from: (f32, f32),
        to: (f32, f32),
        width: f32,
        color: Color,
        caps: bool,
    ) {
        let s = self.scale;
        let (ax, ay, bx, by) = (from.0 * s, from.1 * s, to.0 * s, to.1 * s);
        let (dx, dy) = (bx - ax, by - ay);
        let length = (dx * dx + dy * dy).sqrt();
        if width <= 0.0 || color[3] <= 0.0 || !length.is_finite() || (length <= 0.0 && !caps) {
            return;
        }
        let (ux, uy) = if length > 0.0 {
            (dx / length, dy / length)
        } else {
            (1.0, 0.0)
        };
        let across = width * s / 2.0;
        let radius = if caps { across } else { 0.0 };
        let half = [length / 2.0 + radius, across];
        let center = ((ax + bx) / 2.0, (ay + by) / 2.0);
        let corner = |right: f32, down: f32| {
            let along = right * (half[0] + SHAPE_PAD);
            let aside = down * (half[1] + SHAPE_PAD);
            [
                center.0 + along * ux - aside * uy,
                center.1 + along * uy + aside * ux,
            ]
        };
        let ([x0, y0], [x1, y1]) = (corner(-1.0, -1.0), corner(1.0, -1.0));
        let line = self
            .quad_of(quad::SHAPE, [x0, y0, x1, y1], color)
            .shape(half, radius, 0.0)
            .free(corner(-1.0, 1.0));
        self.quads.push(line);
    }

    pub fn parallelogram(&mut self, corners: [(f32, f32); 3], color: Color) {
        if color[3] <= 0.0 {
            return;
        }
        let s = self.scale;
        let [[x0, y0], [x1, y1], bottom_left] = corners.map(|(x, y)| [x * s, y * s]);
        let quad = self
            .quad_of(quad::FLAT, [x0, y0, x1, y1], color)
            .free(bottom_left);
        self.quads.push(quad);
    }

    pub fn quad_count(&self) -> usize {
        self.quads.len()
    }

    pub fn index_count(&self) -> u32 {
        (self.quad_count() * 6) as u32
    }

    fn drawn(&self) -> u32 {
        self.quads.len() as u32
    }

    /// Drops everything drawn so far this frame, for a screen that replaces what is under it.
    pub fn discard(&mut self) {
        self.quads.clear();
        self.blurs = false;
        self.model_split = None;
        self.blur_split = None;
        self.invert = 0..0;
    }

    pub fn begin_invert(&mut self) {
        let at = self.drawn();
        self.invert = at..at;
    }

    pub fn end_invert(&mut self) {
        self.invert.end = self.drawn();
    }

    /// The part blended with what is behind it, six indices a quad.
    pub fn inverted(&self) -> std::ops::Range<u32> {
        self.invert.start * 6..self.invert.end * 6
    }

    pub fn split_for_models(&mut self) {
        self.model_split = Some(self.drawn());
    }

    /// Everything drawn before this call is part of the scene the full screen background blur
    /// blurs (the HUD under a menu); everything after it is drawn sharp on top of the blur.
    pub fn split_for_blur(&mut self) {
        self.blur_split = Some(self.drawn());
    }

    /// Whether something already marked where the part under the blur ends.
    pub fn has_blur_split(&self) -> bool {
        self.blur_split.is_some()
    }

    /// The corners drawn so far, four a quad.
    pub fn vertex_count(&self) -> usize {
        self.quads.len() * 4
    }

    /// The box (x, y, width, height in GUI units) around the vertices from `start` on, for tests
    /// and layout checks.
    pub fn extent_since(&self, start: usize) -> Option<[f32; 4]> {
        let mut it = self
            .quads
            .iter()
            .skip(start / 4)
            .flat_map(|quad| (0..4).map(move |index| quad.corner(index)));
        let [mut x0, mut y0] = it.next()?;
        let (mut x1, mut y1) = (x0, y0);
        for [x, y] in it {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        let s = self.scale;
        Some([x0 / s, y0 / s, (x1 - x0) / s, (y1 - y0) / s])
    }

    /// The texture coordinates of one vertex, for tests.
    pub fn vertex_uv(&self, index: usize) -> Option<[f32; 2]> {
        self.quads.get(index / 4).map(|quad| {
            let [u, v] = quad.sample(index % 4);
            if quad.kind() == quad::SPRITE {
                [u / GUI_WIDTH as f32, v / GUI_HEIGHT as f32]
            } else {
                [u, v]
            }
        })
    }

    /// The colour of one vertex.
    pub fn vertex_color(&self, index: usize) -> Option<Color> {
        self.quads.get(index / 4).map(Quad::color)
    }

    pub fn scale_since(&mut self, start: usize, center: (f32, f32), factor: (f32, f32)) {
        let s = self.scale;
        for quad in self.quads.iter_mut().skip(start / 4) {
            quad.scale([center.0 * s, center.1 * s], [factor.0, factor.1]);
        }
    }

    pub fn fade_since(&mut self, start: usize, opacity: f32) {
        let opacity = opacity.clamp(0.0, 1.0);
        for quad in self.quads.iter_mut().skip(start / 4) {
            quad.fade(opacity);
        }
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color, radius: f32) {
        self.rounded(x, y, w, h, color, radius, 0.0);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
        radius: f32,
        width: f32,
    ) {
        if width > 0.0 {
            self.rounded(x, y, w, h, color, radius, width);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rounded(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color, radius: f32, stroke: f32) {
        if w <= 0.0 || h <= 0.0 || color[3] <= 0.0 {
            return;
        }
        let rect = self.pixels(x, y, w, h);
        let shape = if radius <= 0.0 && stroke <= 0.0 && rect.iter().all(|edge| edge.fract() == 0.0)
        {
            self.quad_of(quad::FLAT, rect, color)
        } else {
            let edge = (stroke * self.scale, SHAPE_PAD);
            self.shape(quad::SHAPE, (x, y, w, h), color, radius, edge)
        };
        self.quads.push(shape);
    }

    pub fn gradient_rect(
        &mut self,
        rect: (f32, f32, f32, f32),
        (from, to): (Color, Color),
        radius: f32,
    ) {
        if rect.2 <= 0.0 || rect.3 <= 0.0 || (from[3] <= 0.0 && to[3] <= 0.0) {
            return;
        }
        let shape = self
            .shape(quad::SHAPE, rect, from, radius, (0.0, SHAPE_PAD))
            .gradient(pack_color(to));
        self.quads.push(shape);
    }

    /// A rounded rectangle whose edge fades out over `feather` past its bounds: a soft shadow or glow.
    #[allow(clippy::too_many_arguments)]
    pub fn soft_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
        radius: f32,
        feather: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || color[3] <= 0.0 || !feather.is_finite() || feather < 0.0 {
            return;
        }
        let feather = (feather * self.scale).max(1.0);
        let shape = self.shape(quad::SOFT, (x, y, w, h), color, radius, (feather, feather));
        self.quads.push(shape);
    }

    pub fn blur_rect(&mut self, x: f32, y: f32, w: f32, h: f32, tint: Color, radius: f32) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        self.blurs = true;
        let shape = self.shape(quad::BLUR, (x, y, w, h), tint, radius, (0.0, SHAPE_PAD));
        self.quads.push(shape);
    }

    pub fn image(&mut self, x: f32, y: f32, w: f32, h: f32, aspect: f32, tint: Color) {
        self.rounded_image(x, y, w, h, aspect, tint, 0.0);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn rounded_image(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        aspect: f32,
        tint: Color,
        radius: f32,
    ) {
        self.rounded_image_region(x, y, w, h, aspect, FULL_REGION, tint, radius);
    }

    /// Part of the theme image: `region` is `[u0, v0, u1, v1]` of the texture, `aspect` that part's width over
    /// height. The part covers the rectangle (cropped in the middle, never stretched).
    #[allow(clippy::too_many_arguments)]
    pub fn rounded_image_region(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        aspect: f32,
        region: [f32; 4],
        tint: Color,
        radius: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 {
            return;
        }
        let (u_half, v_half) = cover(w / h, aspect);
        let [ru0, rv0, ru1, rv1] = region;
        let along = |from: f32, to: f32, t: f32| from + (to - from) * t;
        let (u0, u1, v0, v1) = (
            along(ru0, ru1, 0.5 - u_half),
            along(ru0, ru1, 0.5 + u_half),
            along(rv0, rv1, 0.5 - v_half),
            along(rv0, rv1, 0.5 + v_half),
        );
        self.picture(quad::THEME, (x, y, w, h), [u0, v0, u1, v1], tint, radius);
    }

    /// A picture over a rectangle, `part` of its texture as `[u0, v0, u1, v1]`.
    fn picture(
        &mut self,
        kind: u32,
        (x, y, w, h): (f32, f32, f32, f32),
        part: [f32; 4],
        tint: Color,
        radius: f32,
    ) {
        let radius = if radius > 0.0 {
            self.half_and_radius(w, h, radius).1
        } else {
            0.0
        };
        let picture = self
            .quad_of(kind, self.pixels(x, y, w, h), tint)
            .picture(part)
            .rounded(radius);
        self.quads.push(picture);
    }

    /// The part `src` (left, top, width, height) of the GUI sheet. A whole sprite whose file says
    /// how it fills a place does so.
    pub fn sprite(&mut self, x: f32, y: f32, w: f32, h: f32, src: [f32; 4], tint: Color) {
        match self.pictures.scaling(src) {
            Some(scaling) => self.fitted_sprite((x, y, w, h), src, scaling, tint),
            None => self.sprite_part(x, y, w, h, src, tint),
        }
    }

    fn sprite_part(&mut self, x: f32, y: f32, w: f32, h: f32, src: [f32; 4], tint: Color) {
        self.rounded_sprite(x, y, w, h, src, tint, 0.0);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn rounded_sprite(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        src: [f32; 4],
        tint: Color,
        radius: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 {
            return;
        }
        let part = [src[0], src[1], src[0] + src[2], src[1] + src[3]];
        let part = self.pictures.part(part);
        self.picture(quad::SPRITE, (x, y, w, h), part, tint, radius);
    }

    pub fn glyph_cell(
        &mut self,
        key: u64,
        pixels: impl FnOnce() -> Option<[u8; mako_assets::GLYPH_CELL_BYTES]>,
    ) -> Option<[f32; 2]> {
        let slot = match self.cells.get(&key) {
            Some(&slot) => slot,
            None => {
                let slot = self.cells.len() as u32;
                if slot >= GLYPH_SLOTS {
                    self.cells_full = true;
                    self.unfinished = true;
                    return None;
                }
                let Some(pixels) = pixels() else {
                    self.unfinished = true;
                    return None;
                };
                self.cells.insert(key, slot);
                self.cell_uploads.push((slot, Box::new(pixels)));
                slot
            }
        };
        let cell = mako_assets::GLYPH_CELL;
        Some([
            ((slot % GLYPH_COLUMNS) * cell) as f32,
            (mako_assets::GUI_GLYPH_TOP + (slot / GLYPH_COLUMNS) * cell) as f32,
        ])
    }

    /// Where icon `slot` lies in the icon texture, moved by `nudge` texels.
    fn icon_part(slot: u16, nudge: f32) -> [f32; 4] {
        let slot = u32::from(slot);
        let (sw, sh) = (ICON_SHEET.0 as f32, ICON_SHEET.1 as f32);
        let (u0, v0) = (
            ((slot % ICON_COLS * ICON_CELL) as f32 + nudge) / sw,
            ((slot / ICON_COLS * ICON_CELL) as f32 + nudge) / sh,
        );
        [
            u0,
            v0,
            u0 + ICON_CELL as f32 / sw,
            v0 + ICON_CELL as f32 / sh,
        ]
    }

    pub fn icon(&mut self, x: f32, y: f32, w: f32, h: f32, slot: u16, tint: Color) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 || slot >= ICON_SLOTS {
            return;
        }
        let part = Self::icon_part(slot, self.icon_nudge);
        self.picture(quad::ICON, (x, y, w, h), part, tint, 0.0);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn rounded_icon(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        slot: u16,
        tint: Color,
        radius: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 || slot >= ICON_SLOTS {
            return;
        }
        let part = Self::icon_part(slot, 0.0);
        self.picture(quad::ICON, (x, y, w, h), part, tint, radius);
    }

    /// The cover of the song that plays, a square.
    pub fn song_cover(&mut self, x: f32, y: f32, side: f32, tint: Color, radius: f32) {
        if side <= 0.0 || tint[3] <= 0.0 {
            return;
        }
        let (top, size) = if side * self.scale > (SONG_COVER / 2) as f32 {
            (0, SONG_COVER)
        } else {
            (SONG_COVER, SONG_COVER / 2)
        };
        let (sheet_w, sheet_h) = (SONG_COVER_SHEET.0 as f32, SONG_COVER_SHEET.1 as f32);
        let part = [
            0.5 / sheet_w,
            (top as f32 + 0.5) / sheet_h,
            (size as f32 - 0.5) / sheet_w,
            ((top + size) as f32 - 0.5) / sheet_h,
        ];
        self.picture(quad::COVER, (x, y, side, side), part, tint, radius);
    }

    pub fn cape_face(&mut self, x: f32, y: f32, w: f32, h: f32, slot: u16, tint: Color) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 || slot >= CAPE_FACES {
            return;
        }
        let (face_w, face_h) = (CAPE_FACE.0 as f32, CAPE_FACE.1 as f32);
        let (sheet_w, sheet_h) = (CAPE_SHEET.0 as f32, CAPE_SHEET.1 as f32);
        let (left, top) = cape_origin(slot);
        let (left, top) = (left as f32, top as f32);
        let part = [
            (left + 0.5) / sheet_w,
            (top + 0.5) / sheet_h,
            (left + face_w - 0.5) / sheet_w,
            (top + face_h - 0.5) / sheet_h,
        ];
        self.picture(quad::CAPE, (x, y, w, h), part, tint, 0.0);
    }

    /// A flat picture seen from any side: `pos` are the corners of a parallelogram and `uv` those of an upright
    /// rectangle of the GUI sheet in any turn, both starting top left and going clockwise.
    pub fn quad(&mut self, x: f32, y: f32, pos: &[[f32; 2]; 4], uv: &[[f32; 2]; 4], tint: Color) {
        if tint[3] > 0.0 {
            let uv = self.pictures.corners(uv);
            self.free_picture(quad::SPRITE, (x, y), pos, &uv, tint);
        }
    }

    fn free_picture(
        &mut self,
        kind: u32,
        (x, y): (f32, f32),
        pos: &[[f32; 2]; 4],
        uv: &[[f32; 2]; 4],
        tint: Color,
    ) {
        let s = self.scale;
        let corner = |[px, py]: [f32; 2]| [(x + px) * s, (y + py) * s];
        let ([x0, y0], [x1, y1]) = (corner(pos[0]), corner(pos[1]));
        // Along the top either the texture's column or its row stays the same.
        let turned = uv[0][0] == uv[1][0] && uv[0][1] != uv[1][1];
        let picture = self
            .quad_of(kind, [x0, y0, x1, y1], tint)
            .picture([uv[0][0], uv[0][1], uv[2][0], uv[2][1]])
            .turned(turned)
            .free(corner(pos[3]));
        self.quads.push(picture);
    }

    /// The 1.8.9 glint over a flat item: it shows where either of `masks` does and follows
    /// `place`, all three in atlas texels.
    pub fn glint_sprite(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        masks: [[f32; 4]; 2],
        place: [f32; 4],
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let s = self.scale;
        let rect = [x * s, y * s, (x + w) * s, (y + h) * s];
        let glint = self
            .quad_of(quad::GLINT, rect, self.glint_tint)
            .masks(masks, place);
        self.quads.push(glint);
    }

    /// The glint over a 1.21.11 icon-sheet item: the icon's alpha masks it, and the Glint Strength
    /// option scales the glint picture ([`Self::set_item_glint`]). An icon of several layers shows
    /// the glint of each of them on all its pixels (`1.21.11-shots-glint-atlas`, `layers`).
    pub fn glint_icon(&mut self, x: f32, y: f32, w: f32, h: f32, slot: u16) {
        let (_, strength) = self.item_glint;
        if w <= 0.0 || h <= 0.0 || slot >= ICON_SLOTS || strength.is_nan() || strength <= 0.0 {
            return;
        }
        let s = self.scale;
        let rect = [x * s, y * s, (x + w) * s, (y + h) * s];
        let part = Self::icon_part(slot, 0.0);
        let tint = [strength, strength, strength, 1.0];
        let glint = self.quad_of(quad::ICON_GLINT, rect, tint).picture(part);
        let unknown = [crate::v774::SpritePlace::default()];
        let known = self.icon_glints.get(&slot);
        let layers = known.filter(|layers| !layers.is_empty());
        for place in layers.map_or(&unknown[..], Vec::as_slice) {
            self.quads.push(glint.under_glint(place));
        }
    }

    pub fn glint_quad(&mut self, x: f32, y: f32, pos: &[[f32; 2]; 4], uv: &[[f32; 2]; 4]) {
        self.free_picture(quad::GLINT, (x, y), pos, uv, self.glint_tint);
    }

    /// One soft particle (`Particle`) centred on `center`, `size` wide and tall before it turns by `angle`
    /// radians. The shapes are baked once into the glyph atlas, so a whole pool is one batch.
    pub fn particle(
        &mut self,
        shape: Particle,
        center: (f32, f32),
        size: (f32, f32),
        angle: f32,
        color: Color,
    ) {
        let s = self.scale;
        let (w, h) = (size.0 * s, size.1 * s);
        if color[3] <= 0.0 || !(w > 0.0 && h > 0.0) || !angle.is_finite() {
            return;
        }
        let large = usize::from(w.max(h) > PARTICLE_SMALL as f32 * 1.25);
        let Some(uv) = self.particle_uv(shape, large) else {
            return;
        };
        let (sin, cos) = angle.sin_cos();
        let (cx, cy) = (center.0 * s, center.1 * s);
        let (hw, hh) = (w / 2.0, h / 2.0);
        let corner = |lx: f32, ly: f32| [cx + lx * cos - ly * sin, cy + lx * sin + ly * cos];
        let ([x0, y0], [x1, y1]) = (corner(-hw, -hh), corner(hw, -hh));
        let particle = self
            .quad_of(quad::SMOOTH_TEXT, [x0, y0, x1, y1], color)
            .picture(uv)
            .free(corner(-hw, hh));
        self.quads.push(particle);
    }

    fn particle_uv(&mut self, shape: Particle, large: usize) -> Option<[f32; 4]> {
        if let Some(uv) = self.particles[shape as usize][large] {
            return Some(uv);
        }
        let side = if large == 1 {
            PARTICLE_LARGE
        } else {
            PARTICLE_SMALL
        };
        let mut bitmap = [0u8; (PARTICLE_LARGE * PARTICLE_LARGE) as usize];
        let bitmap = &mut bitmap[..(side * side) as usize];
        bake_particle(shape, side, bitmap);
        let uv = match self.pack_alpha(side, side, bitmap) {
            Some(uv) => uv,
            None => {
                self.reset_atlas();
                self.pack_alpha(side, side, bitmap)?
            }
        };
        // Half a texel in, so the smooth sampler never reads the neighbours.
        let inset = 0.5 / ATLAS_SIZE as f32;
        let uv = [uv[0] + inset, uv[1] + inset, uv[2] - inset, uv[3] - inset];
        self.particles[shape as usize][large] = Some(uv);
        Some(uv)
    }

    /// Draws the alpha of a square pixel-art PNG in `color`, centred on `center`. The picture is
    /// resampled once to a whole multiple of its 16 art units and drawn one texel per pixel.
    pub fn mask_icon(
        &mut self,
        png: &'static [u8],
        center: (f32, f32),
        size: f32,
        color: Color,
    ) -> bool {
        let s = self.scale;
        let wanted = size * s;
        if color[3] <= 0.0 || !(wanted > 0.0 && wanted.is_finite()) {
            return false;
        }
        let side = mask_side(wanted);
        let Some(uv) = self.mask_uv(png, side) else {
            return false;
        };
        let side = side as f32;
        let x = (center.0 * s - side / 2.0).round();
        let y = (center.1 * s - side / 2.0).round();
        let icon = self
            .quad_of(quad::TEXT, [x, y, x + side, y + side], color)
            .picture(uv);
        self.quads.push(icon);
        true
    }

    fn mask_uv(&mut self, png: &'static [u8], side: u32) -> Option<[f32; 4]> {
        let key = (png.as_ptr() as usize, side);
        if let Some(uv) = self.masks.get(&key) {
            return Some(*uv);
        }
        let image = mako_assets::decode_png(png).ok()?;
        if image.width != image.height || image.width == 0 {
            return None;
        }
        let bitmap = resample_alpha(&image.rgba, image.width, side);
        let uv = match self.pack_alpha(side, side, &bitmap) {
            Some(uv) => uv,
            None => {
                self.reset_atlas();
                self.pack_alpha(side, side, &bitmap)?
            }
        };
        self.masks.insert(key, uv);
        Some(uv)
    }

    pub fn line_height(&self, size: f32) -> f32 {
        if self.mc.is_some() {
            return 8.0 * mc_factor(size);
        }
        size * LINE_HEIGHT
    }

    pub fn text_width(&mut self, text: &str, size: f32, weight: Weight) -> f32 {
        if self.mc.is_some() && weight != Weight::Brand {
            let style = TextStyle {
                bold: weight == Weight::SemiBold,
                ..TextStyle::default()
            };
            return self.mc_text_width(text, size, style);
        }
        let px = self.pixel_size(size);
        let mut width = 0.0;
        for ch in text.chars() {
            if let Some(glyph) = self.glyph(weight, px, ch) {
                width += glyph.advance;
            }
        }
        width / self.scale
    }

    fn baseline(&self, y: f32, size: f32) -> f32 {
        let cap = f32::from(self.pixel_size(size)) * CAP_HEIGHT;
        let line = self.line_height(size) * self.scale;
        (y * self.scale + (line + cap) / 2.0).round()
    }

    pub fn cap_middle(&mut self, y: f32, size: f32, weight: Weight) -> f32 {
        if self.mc.is_some() && weight != Weight::Brand {
            return y + 3.5 * mc_factor(size);
        }
        let px = self.pixel_size(size);
        let baseline = self.baseline(y, size);
        match self.glyph(weight, px, 'H') {
            Some(cap) => (baseline - cap.ymin - cap.height / 2.0) / self.scale,
            None => y + self.line_height(size) / 2.0,
        }
    }

    pub fn text(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        size: f32,
        weight: Weight,
        color: Color,
    ) -> f32 {
        self.text_slanted(x, y, text, size, weight, color, false)
    }

    /// Like `text`; `italic` leans each glyph by one GUI pixel at the top.
    #[allow(clippy::too_many_arguments)]
    pub fn text_slanted(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        size: f32,
        weight: Weight,
        color: Color,
        italic: bool,
    ) -> f32 {
        if self.mc.is_some() && weight != Weight::Brand {
            let style = TextStyle {
                bold: weight == Weight::SemiBold,
                italic,
                ..TextStyle::default()
            };
            return self.mc_text(x, y, text, size, color, style);
        }
        let lean = if italic { self.scale } else { 0.0 };
        let px = self.pixel_size(size);
        let baseline = self.baseline(y, size);
        let mut pen = (x * self.scale).round();
        let color = pack_color(color);
        for ch in text.chars() {
            let Some(glyph) = self.glyph(weight, px, ch) else {
                continue;
            };
            if glyph.width > 0.0 {
                let left = pen + glyph.xmin;
                let top = baseline - glyph.height - glyph.ymin;
                let (right, bottom) = (left + glyph.width, top + glyph.height);
                let quad = if italic {
                    Quad::new(
                        quad::TEXT,
                        [left + lean, top, right + lean, top],
                        color,
                        self.cut,
                    )
                    .free([left, bottom])
                } else {
                    Quad::new(quad::TEXT, [left, top, right, bottom], color, self.cut)
                };
                self.quads.push(quad.picture(glyph.uv));
            }
            pen += glyph.advance;
        }
        pen / self.scale - x
    }

    fn pixel_size(&self, size: f32) -> u16 {
        (size * self.scale).round().clamp(1.0, MAX_TEXT_PX) as u16
    }

    fn face(&mut self, weight: Weight, px: u16) -> &mut Face {
        let wanted = |face: &Face| face.weight == weight && face.px == px;
        let same = self.faces.get(self.face).is_some_and(wanted);
        if !same {
            self.face = match self.faces.iter().position(wanted) {
                Some(face) => face,
                None => {
                    self.faces.push(Face {
                        weight,
                        px,
                        glyphs: GlyphTable::new(),
                    });
                    self.faces.len() - 1
                }
            };
        }
        &mut self.faces[self.face]
    }

    fn glyph(&mut self, weight: Weight, px: u16, ch: char) -> Option<Glyph> {
        let ch = if ch.is_control() { ' ' } else { ch };
        if let Some(glyph) = self.face(weight, px).glyphs.get(ch) {
            return glyph;
        }
        let font = match weight {
            Weight::Regular => &self.regular,
            Weight::SemiBold => &self.semibold,
            Weight::Brand => &self.brand,
        };
        if font.lookup_glyph_index(ch) == 0 && ch != ' ' {
            let fallback = self.glyph(weight, px, '?');
            self.face(weight, px).glyphs.insert(ch, fallback);
            return fallback;
        }
        let (metrics, bitmap) = font.rasterize(ch, f32::from(px));
        let glyph = self.pack(&metrics, &bitmap);
        if glyph.is_none() && metrics.width > 0 {
            self.reset_atlas();
            return self.glyph(weight, px, ch);
        }
        self.face(weight, px).glyphs.insert(ch, glyph);
        glyph
    }

    fn pack(&mut self, metrics: &fontdue::Metrics, bitmap: &[u8]) -> Option<Glyph> {
        let (w, h) = (metrics.width as u32, metrics.height as u32);
        let uv = if w > 0 && h > 0 {
            self.pack_alpha(w, h, bitmap)?
        } else {
            [0.0; 4]
        };
        Some(Glyph {
            uv,
            width: w as f32,
            height: h as f32,
            xmin: metrics.xmin as f32,
            ymin: metrics.ymin as f32,
            advance: metrics.advance_width,
        })
    }

    /// Copies a `w` by `h` coverage bitmap into the glyph atlas and returns its
    /// texture rectangle, or `None` when it does not fit.
    fn pack_alpha(&mut self, w: u32, h: u32, bitmap: &[u8]) -> Option<[f32; 4]> {
        if w + 2 * GLYPH_PADDING > ATLAS_SIZE || h + 2 * GLYPH_PADDING > ATLAS_SIZE {
            return None;
        }
        if self.shelf_x + w + GLYPH_PADDING > ATLAS_SIZE {
            self.shelf_x = GLYPH_PADDING;
            self.shelf_y += self.shelf_h + GLYPH_PADDING;
            self.shelf_h = 0;
        }
        if self.shelf_y + h + GLYPH_PADDING > ATLAS_SIZE {
            return None;
        }
        let (x0, y0) = (self.shelf_x, self.shelf_y);
        self.uploads.add([x0, y0, w, h], bitmap);
        self.shelf_x += w + GLYPH_PADDING;
        self.shelf_h = self.shelf_h.max(h);
        let size = ATLAS_SIZE as f32;
        Some([
            x0 as f32 / size,
            y0 as f32 / size,
            (x0 + w) as f32 / size,
            (y0 + h) as f32 / size,
        ])
    }

    fn reset_atlas(&mut self) {
        self.faces.clear();
        self.particles = [[None; 2]; PARTICLE_SHAPES];
        self.masks.clear();
        let fonts = [&mut self.mc, &mut self.parked_mc, &mut self.wide];
        for mc in fonts.into_iter().chain(&mut self.named).flatten() {
            mc.forget_glyphs();
        }
        self.uploads.restart();
        self.colored.restart();
        self.generation = self.generation.wrapping_add(1);
        self.shelf_x = GLYPH_PADDING;
        self.shelf_y = GLYPH_PADDING;
        self.shelf_h = 0;
        self.quads.retain(|quad| !quad.is_glyph());
    }
}

const MASK_UNITS: u32 = 16;
const MASK_MAX_STEPS: f32 = 16.0;

fn mask_side(wanted: f32) -> u32 {
    let steps = (wanted / MASK_UNITS as f32)
        .round()
        .clamp(1.0, MASK_MAX_STEPS);
    steps as u32 * MASK_UNITS
}

/// Area average of the alpha of a `from` x `from` RGBA picture into `to` x `to` coverage.
fn resample_alpha(rgba: &[u8], from: u32, to: u32) -> Vec<u8> {
    let (from, to) = (u64::from(from), u64::from(to));
    let span = |at: u64| {
        let (start, end) = (at * from, (at + 1) * from);
        (start / to..end.div_ceil(to))
            .map(move |source| (source, end.min((source + 1) * to) - start.max(source * to)))
    };
    let area = from * from;
    let mut out = Vec::with_capacity((to * to) as usize);
    for y in 0..to {
        for x in 0..to {
            let mut sum = 0;
            for (row, high) in span(y) {
                for (column, wide) in span(x) {
                    let alpha = rgba[((row * from + column) * 4 + 3) as usize];
                    sum += u64::from(alpha) * high * wide;
                }
            }
            out.push(((sum + area / 2) / area) as u8);
        }
    }
    out
}

/// The soft shapes `Ui::particle` draws: our own simple generated shapes, no art from anywhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Particle {
    /// A cherry blossom petal: an egg with a small notch in its wide end (at the top).
    Petal,
    /// A soft round dot (snow).
    Dot,
    /// A four-pointed twinkle with a little glow.
    Sparkle,
    /// Three petals of a lily, joined at the bottom.
    Lily,
    /// A thin ring with a faint fill and a highlight.
    Bubble,
}

const PARTICLE_SHAPES: usize = 5;
const PARTICLE_SMALL: u32 = 16;
const PARTICLE_LARGE: u32 = 48;
const PARTICLE_SUBSAMPLES: u32 = 4;

/// Bakes `shape` as a `side` x `side` coverage bitmap, 4 x 4 samples per pixel. Runs once per shape and size.
fn bake_particle(shape: Particle, side: u32, out: &mut [u8]) {
    let n = PARTICLE_SUBSAMPLES;
    for py in 0..side {
        for px in 0..side {
            let mut sum = 0.0;
            for sy in 0..n {
                for sx in 0..n {
                    // -1 to 1 across the cell, a small margin left for the smooth sampler.
                    let x = ((px * n + sx) as f32 + 0.5) / (side * n) as f32 * 2.0 - 1.0;
                    let y = ((py * n + sy) as f32 + 0.5) / (side * n) as f32 * 2.0 - 1.0;
                    sum += particle_coverage(shape, x * 1.06, y * 1.06);
                }
            }
            out[(py * side + px) as usize] = (sum / (n * n) as f32 * 255.0).round() as u8;
        }
    }
}

/// How much of `shape` covers the point (`x`, `y`), both -1 to 1, y down.
fn particle_coverage(shape: Particle, x: f32, y: f32) -> f32 {
    let r = (x * x + y * y).sqrt();
    let inside = |hit: bool| if hit { 1.0 } else { 0.0 };
    match shape {
        Particle::Petal => {
            // Wide and round at the top, narrowing to the base; a small V cut into the top.
            let half = 0.62 * (1.0 - 0.38 * y);
            let egg = (x / half).powi(2) + y * y <= 1.0;
            let notch = y < -0.74 - 1.6 * x.abs();
            // A little lighter towards the base, like a real petal.
            inside(egg && !notch) * (0.78 + 0.22 * (1.0 - y) / 2.0)
        }
        Particle::Dot => smooth(1.0, 0.35, r),
        Particle::Sparkle => {
            let star = x.abs().sqrt() + y.abs().sqrt() <= 1.0;
            inside(star).max(0.35 * smooth(0.55, 0.0, r))
        }
        Particle::Lily => {
            let ellipse = |cx: f32, cy: f32, angle: f32, rx: f32, ry: f32| {
                let (sin, cos) = angle.sin_cos();
                let (dx, dy) = (x - cx, y - cy);
                let (u, v) = (dx * cos + dy * sin, -dx * sin + dy * cos);
                (u / rx).powi(2) + (v / ry).powi(2) <= 1.0
            };
            let middle = ellipse(0.0, 0.05, 0.0, 0.3, 0.9);
            let left = ellipse(-0.42, 0.25, -0.6, 0.24, 0.66);
            let right = ellipse(0.42, 0.25, 0.6, 0.24, 0.66);
            if middle {
                1.0
            } else {
                0.8 * inside(left || right)
            }
        }
        Particle::Bubble => {
            let ring = smooth(1.0, 0.92, r) * smooth(0.7, 0.86, r);
            let fill = 0.16 * inside(r < 0.9);
            let shine = 0.85 * smooth(0.22, 0.08, ((x + 0.38).powi(2) + (y + 0.38).powi(2)).sqrt());
            ring.max(fill).max(shine)
        }
    }
}

/// 0 at `edge0`, 1 at `edge1`, smooth between (either order).
fn smooth(edge0: f32, edge1: f32, v: f32) -> f32 {
    let t = ((v - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ScreenUniform {
    size: [f32; 2],
    glint_time: f32,
    pad: f32,
    item_glint: [f32; 2],
    pad_too: [f32; 2],
    item_glint_sides: [[f32; 2]; 2],
}

impl ScreenUniform {
    fn new(ui: &Ui) -> Self {
        let (clock, _) = ui.item_glint;
        let start = clock.uv([0.0, 0.0]);
        let side = |[u, v]: [f32; 2]| [u - start[0], v - start[1]];
        Self {
            size: [ui.width, ui.height],
            glint_time: ui.glint_time,
            pad: 0.0,
            item_glint: start,
            pad_too: [0.0; 2],
            item_glint_sides: [side(clock.uv([1.0, 0.0])), side(clock.uv([0.0, 1.0]))],
        }
    }
}

struct Pipelines {
    normal: wgpu::RenderPipeline,
    normal_in_depth_pass: wgpu::RenderPipeline,
    invert: wgpu::RenderPipeline,
    invert_in_depth_pass: wgpu::RenderPipeline,
}

pub struct UiRenderer {
    pipelines: Deferred<Pipelines>,
    layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    screen: wgpu::Buffer,
    atlas: wgpu::Texture,
    atlas_view: wgpu::TextureView,
    gui: [LazyTexture; GUI_SHEETS.len()],
    /// The buffer with the quads of this frame, and where they start in it.
    quads: Option<(wgpu::Buffer, u64)>,
    retained: Retained,
    sampler: wgpu::Sampler,
    linear: wgpu::Sampler,
    backdrop: wgpu::TextureView,
    theme: wgpu::TextureView,
    icons: LazyTexture,
    capes: LazyTexture,
    colored: LazyTexture,
    song_cover: LazyTexture,
    /// A clear texel, for the textures that hold nothing yet.
    empty: wgpu::TextureView,
    /// The finer pictures of a resource pack.
    fine: wgpu::TextureView,
    glint: wgpu::Texture,
    glint_view: wgpu::TextureView,
    repeat: wgpu::Sampler,
    quad_count: u32,
    split: u32,
    blur_split: Option<u32>,
    invert: std::ops::Range<u32>,
}

fn cover(target: f32, image: f32) -> (f32, f32) {
    if !(target.is_finite() && image.is_finite()) || target <= 0.0 || image <= 0.0 {
        return (0.5, 0.5);
    }
    if target > image {
        (0.5, 0.5 * image / target)
    } else {
        (0.5 * target / image, 0.5)
    }
}

/// The same square picture at half the size.
fn halved(rgba: &[u8], side: usize) -> Vec<u8> {
    let byte = |x: usize, y: usize, channel: usize| u32::from(rgba[(y * side + x) * 4 + channel]);
    let mut half = Vec::with_capacity(rgba.len() / 4);
    for (y, x) in (0..side / 2).flat_map(|y| (0..side / 2).map(move |x| (2 * y, 2 * x))) {
        for channel in 0..4 {
            let upper = byte(x, y, channel) + byte(x + 1, y, channel);
            let lower = byte(x, y + 1, channel) + byte(x + 1, y + 1, channel);
            half.push(((upper + lower + 2) / 4) as u8);
        }
    }
    half
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// The bindings of the samplers and textures, in the order [`UiRenderer::make_bind_group`] takes them.
const SAMPLER_BINDINGS: [u32; 3] = [2, 5, 9];
const TEXTURE_BINDINGS: [u32; 13] = [1, 3, 4, 6, 7, 8, 10, 11, 12, 13, 14, 15, 16];

impl UiRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui glyphs"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = atlas.create_view(&Default::default());
        let gui =
            GUI_SHEETS.map(|(label, rows)| LazyTexture::new(device, label, (GUI_WIDTH, rows)));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ui glyphs"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ui linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let backdrop = Self::pixel_texture(device, queue, [0, 0, 0, 255]);
        let empty = Self::pixel_texture(device, queue, [0, 0, 0, 0]);
        let theme = empty.clone();
        let icons = LazyTexture::new(device, "ui server icons", ICON_SHEET);
        let capes = LazyTexture::new(device, "ui cape faces", CAPE_SHEET);
        let colored = LazyTexture::new(device, "ui coloured glyphs", (COLOR_SIZE, COLOR_SIZE));
        let song_cover = LazyTexture::new(device, "ui song cover", SONG_COVER_SHEET);
        let glint = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("ui glint"),
                size: wgpu::Extent3d {
                    width: GLINT_SIZE,
                    height: GLINT_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &vec![0; (GLINT_SIZE * GLINT_SIZE * 4) as usize],
        );
        let glint_view = glint.create_view(&Default::default());
        let repeat = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ui repeat"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let screen = uniforms.buffer().clone();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ui"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(3),
                texture_entry(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(6),
                texture_entry(7),
                texture_entry(8),
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(10),
                texture_entry(11),
                texture_entry(12),
                texture_entry(13),
                texture_entry(14),
                texture_entry(15),
                texture_entry(16),
            ],
        });
        let bind_group = Self::make_bind_group(
            device,
            &layout,
            &screen,
            [&sampler, &linear, &repeat],
            [
                &view,
                &empty,
                &backdrop,
                &theme,
                &empty,
                &glint_view,
                &empty,
                &empty,
                &empty,
                &empty,
                &view,
                &empty,
                &empty,
            ],
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::now(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("ui.wgsl"));
                let make_pipeline = |depth_stencil: Option<wgpu::DepthStencilState>,
                                     blend: wgpu::BlendState| {
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some("ui"),
                        layout: Some(&pipeline_layout),
                        vertex: wgpu::VertexState {
                            module: &shader,
                            entry_point: Some("vs_main"),
                            compilation_options: Default::default(),
                            buffers: &[Some(wgpu::VertexBufferLayout {
                                array_stride: std::mem::size_of::<Quad>() as u64,
                                step_mode: wgpu::VertexStepMode::Instance,
                                attributes: &quad::ATTRIBUTES,
                            })],
                        },
                        primitive: wgpu::PrimitiveState {
                            topology: wgpu::PrimitiveTopology::TriangleStrip,
                            ..Default::default()
                        },
                        depth_stencil,
                        multisample: Default::default(),
                        fragment: Some(wgpu::FragmentState {
                            module: &shader,
                            entry_point: Some("fs_main"),
                            compilation_options: Default::default(),
                            targets: &[Some(wgpu::ColorTargetState {
                                format: color_format,
                                blend: Some(blend),
                                write_mask: wgpu::ColorWrites::ALL,
                            })],
                        }),
                        multiview_mask: None,
                        cache: None,
                    })
                };
                let premultiplied = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
                let invert = wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::OneMinusDst,
                        dst_factor: wgpu::BlendFactor::OneMinusSrc,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                };
                let depth_state = || wgpu::DepthStencilState {
                    format: depth_format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                };
                Pipelines {
                    normal: make_pipeline(None, premultiplied),
                    normal_in_depth_pass: make_pipeline(Some(depth_state()), premultiplied),
                    invert: make_pipeline(None, invert),
                    invert_in_depth_pass: make_pipeline(Some(depth_state()), invert),
                }
            })
        };
        Self {
            pipelines,
            layout,
            bind_group,
            screen,
            atlas,
            atlas_view: view,
            gui,
            quads: None,
            retained: Retained::from_env(),
            sampler,
            linear,
            backdrop,
            theme,
            icons,
            capes,
            colored,
            song_cover,
            fine: empty.clone(),
            empty,
            glint,
            glint_view,
            repeat,
            quad_count: 0,
            split: 0,
            blur_split: None,
            invert: 0..0,
        }
    }

    pub fn set_gui_region(
        &self,
        queue: &GatedQueue,
        x: u32,
        y: u32,
        image: &mako_assets::Image,
    ) -> bool {
        self.write_gui_region(queue, [x, y, image.width, image.height], &image.rgba)
    }

    /// Uploads the pictures that are finer than their place on the sheet.
    pub(crate) fn set_finer_pictures(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        pictures: &[&[Picture]],
    ) -> Pictures {
        if pictures.is_empty() {
            self.fine = self.empty.clone();
            self.rebuild_bind_group(device);
            return Pictures::default();
        }
        let limit = device.limits().max_texture_dimension_2d;
        let (sorted, sheet) = Pictures::new(pictures.iter().copied().flatten(), limit);
        self.fine = if sheet.parts.is_empty() {
            self.empty.clone()
        } else {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("ui finer pictures"),
                size: wgpu::Extent3d {
                    width: sheet.width,
                    height: sheet.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            for ([x, y], image) in &sheet.parts {
                let mut destination = texture.as_image_copy();
                destination.origin = wgpu::Origin3d { x: *x, y: *y, z: 0 };
                queue.write_texture(
                    destination,
                    &image.rgba,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(image.width * 4),
                        rows_per_image: Some(image.height),
                    },
                    wgpu::Extent3d {
                        width: image.width,
                        height: image.height,
                        depth_or_array_layers: 1,
                    },
                );
            }
            texture.create_view(&Default::default())
        };
        self.rebuild_bind_group(device);
        sorted
    }

    pub(crate) fn write_gui_region(
        &self,
        queue: &GatedQueue,
        [x, y, width, height]: [u32; 4],
        rgba: &[u8],
    ) -> bool {
        if width == 0
            || height == 0
            || width > GUI_WIDTH.saturating_sub(x)
            || height > GUI_HEIGHT.saturating_sub(y)
            || rgba.len() != (width * height * 4) as usize
        {
            return false;
        }
        for part in &GUI_PARTS {
            let top = y.max(part.top);
            let bottom = (y + height).min(part.top + part.rows);
            if top < bottom {
                let bytes = (top - y) * width * 4..(bottom - y) * width * 4;
                self.gui[part.sheet].write(
                    queue,
                    [x, top - part.top + part.to, width, bottom - top],
                    &rgba[bytes.start as usize..bytes.end as usize],
                );
            }
        }
        true
    }

    fn make_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        screen: &wgpu::Buffer,
        samplers: [&wgpu::Sampler; SAMPLER_BINDINGS.len()],
        textures: [&wgpu::TextureView; TEXTURE_BINDINGS.len()],
    ) -> wgpu::BindGroup {
        let screen = wgpu::BindGroupEntry {
            binding: 0,
            resource: slot_binding(
                screen,
                Slot::Screen,
                std::mem::size_of::<ScreenUniform>() as u64,
            ),
        };
        let samplers = SAMPLER_BINDINGS.into_iter().zip(samplers);
        let samplers = samplers.map(|(binding, sampler)| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::Sampler(sampler),
        });
        let textures = TEXTURE_BINDINGS.into_iter().zip(textures);
        let textures = textures.map(|(binding, view)| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        });
        let entries: Vec<_> = std::iter::once(screen)
            .chain(samplers)
            .chain(textures)
            .collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui"),
            layout,
            entries: &entries,
        })
    }

    fn rebuild_bind_group(&mut self, device: &wgpu::Device) {
        let view = |texture: &LazyTexture| texture.view().unwrap_or_else(|| self.empty.clone());
        let [gui, cells, large_icons] = self.gui.each_ref().map(view);
        let (icons, capes) = (view(&self.icons), view(&self.capes));
        let (colored, song_cover) = (view(&self.colored), view(&self.song_cover));
        self.bind_group = Self::make_bind_group(
            device,
            &self.layout,
            &self.screen,
            [&self.sampler, &self.linear, &self.repeat],
            [
                &self.atlas_view,
                &gui,
                &self.backdrop,
                &self.theme,
                &icons,
                &self.glint_view,
                &capes,
                &cells,
                &large_icons,
                &self.fine,
                &self.atlas_view,
                &colored,
                &song_cover,
            ],
        );
    }

    fn rgba_texture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        (width, height): (u32, u32),
        format: wgpu::TextureFormat,
        rgba: &[u8],
    ) -> wgpu::TextureView {
        device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                rgba,
            )
            .create_view(&Default::default())
    }

    fn pixel_texture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: [u8; 4],
    ) -> wgpu::TextureView {
        Self::rgba_texture(
            device,
            queue,
            "ui pixel",
            (1, 1),
            wgpu::TextureFormat::Rgba8Unorm,
            &rgba,
        )
    }

    pub fn set_backdrop(&mut self, device: &wgpu::Device, view: &wgpu::TextureView) {
        self.backdrop = view.clone();
        self.rebuild_bind_group(device);
    }

    pub fn set_theme_image(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        rgba: &[u8],
    ) -> bool {
        if size.0 == 0 || size.1 == 0 || rgba.len() != (size.0 * size.1 * 4) as usize {
            return false;
        }
        self.theme = Self::rgba_texture(
            device,
            queue,
            "ui theme image",
            size,
            wgpu::TextureFormat::Rgba8Unorm,
            rgba,
        );
        self.rebuild_bind_group(device);
        true
    }

    pub fn set_gui(&self, queue: &GatedQueue, rgba: &[u8]) -> bool {
        if rgba.len() != (GUI_WIDTH * GUI_HEIGHT * 4) as usize {
            return false;
        }
        for (top, rows) in GUI_UPLOADS {
            let bytes = GUI_WIDTH * top * 4..GUI_WIDTH * (top + rows) * 4;
            let rgba = &rgba[bytes.start as usize..bytes.end as usize];
            if let Some(part) = GUI_PARTS
                .iter()
                .find(|part| part.top == top && GUI_SHEETS[part.sheet].1 == rows)
            {
                self.gui[part.sheet].replace(queue, rgba);
            } else {
                self.write_gui_region(queue, [0, top, GUI_WIDTH, rows], rgba);
            }
        }
        true
    }

    pub fn set_glint(&self, queue: &GatedQueue, rgba: &[u8]) -> bool {
        if rgba.len() != (GLINT_SIZE * GLINT_SIZE * 4) as usize {
            return false;
        }
        let mut destination = self.glint.as_image_copy();
        destination.origin = wgpu::Origin3d::ZERO;
        queue.write_texture(
            destination,
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(GLINT_SIZE * 4),
                rows_per_image: Some(GLINT_SIZE),
            },
            wgpu::Extent3d {
                width: GLINT_SIZE,
                height: GLINT_SIZE,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub fn set_cape_face(&self, queue: &GatedQueue, slot: u16, rgba: &[u8]) -> bool {
        if slot >= CAPE_FACES || rgba.len() != (CAPE_FACE.0 * CAPE_FACE.1 * 4) as usize {
            return false;
        }
        self.capes.write(
            queue,
            {
                let (left, top) = cape_origin(slot);
                [left, top, CAPE_FACE.0, CAPE_FACE.1]
            },
            rgba,
        );
        true
    }

    /// Without a cover it takes no memory.
    pub fn set_song_cover(&self, queue: &GatedQueue, rgba: Option<&[u8]>) -> bool {
        let Some(rgba) = rgba else {
            self.song_cover.free();
            return true;
        };
        if rgba.len() != (SONG_COVER * SONG_COVER * 4) as usize {
            return false;
        }
        let (side, half) = (SONG_COVER, SONG_COVER / 2);
        self.song_cover.write(queue, [0, 0, side, side], rgba);
        let small = halved(rgba, side as usize);
        self.song_cover.write(queue, [0, side, half, half], &small);
        true
    }

    pub fn set_icon(&self, queue: &GatedQueue, slot: u16, rgba: &[u8]) -> bool {
        let doubled;
        let rgba = if rgba.len() == (ICON_SIZE * ICON_SIZE * 4) as usize {
            doubled = double_icon(rgba);
            &doubled[..]
        } else {
            rgba
        };
        if slot >= ICON_SLOTS || rgba.len() != (ICON_CELL * ICON_CELL * 4) as usize {
            return false;
        }
        let slot = u32::from(slot);
        self.icons.write(
            queue,
            [
                slot % ICON_COLS * ICON_CELL,
                slot / ICON_COLS * ICON_CELL,
                ICON_CELL,
                ICON_CELL,
            ],
            rgba,
        );
        true
    }

    /// Glyph cells take their slots in order, so the new ones of a frame go up in runs along a row.
    fn send_cells(&self, queue: &GatedQueue, cells: &mut Vec<GlyphCell>) {
        const CELL: u32 = mako_assets::GLYPH_CELL;
        const STRIDE: usize = CELL as usize * 4;
        for run in cells.chunk_by(|(a, _), (b, _)| *b == a + 1 && b % GLYPH_COLUMNS != 0) {
            let Some((slot, _)) = run.first() else {
                continue;
            };
            let mut rgba = Vec::with_capacity(run.len() * mako_assets::GLYPH_CELL_BYTES);
            for row in 0..CELL as usize {
                for (_, pixels) in run {
                    rgba.extend_from_slice(&pixels[row * STRIDE..(row + 1) * STRIDE]);
                }
            }
            let x = slot % GLYPH_COLUMNS * CELL;
            let y = mako_assets::GUI_GLYPH_TOP + slot / GLYPH_COLUMNS * CELL;
            self.write_gui_region(queue, [x, y, run.len() as u32 * CELL, CELL], &rgba);
        }
        cells.clear();
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        ui: &mut Ui,
    ) {
        uniforms.set(Slot::Screen, bytemuck::bytes_of(&ScreenUniform::new(ui)));
        ui.uploads.send(queue, &self.atlas);
        ui.colored.send(queue, &self.colored);
        self.send_cells(queue, &mut ui.cell_uploads);
        let mut changed = false;
        for texture in self.gui.iter_mut().chain([
            &mut self.icons,
            &mut self.capes,
            &mut self.colored,
            &mut self.song_cover,
        ]) {
            changed |= texture.take_changed();
        }
        if changed {
            self.rebuild_bind_group(device);
        }
        self.quads = if ui.quads.is_empty() {
            None
        } else if let Some(buffer) = self.retained.buffer_for(device, queue, &ui.quads) {
            Some((buffer.clone(), 0))
        } else {
            arena
                .upload(bytemuck::cast_slice(&ui.quads))
                .map(|slice| (slice.buffer().clone(), slice.offset()))
        };
        self.quad_count = if self.quads.is_some() { ui.drawn() } else { 0 };
        self.split = ui
            .model_split
            .map_or(self.quad_count, |s| s.min(self.quad_count));
        self.blur_split = ui.blur_split.map(|s| s.min(self.quad_count));
        let end = ui.invert.end.min(self.quad_count);
        self.invert = ui.invert.start.min(end)..end;
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, 0..self.quad_count);
    }

    pub fn draw_in_depth_pass(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(true, pass, 0..self.quad_count);
    }

    /// Whether the interface has a part that belongs under the background blur.
    pub fn has_blur_split(&self) -> bool {
        self.blur_split.is_some()
    }

    /// The part drawn into the scene before the background blur.
    pub fn draw_under_blur(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, 0..self.blur_split.unwrap_or(0));
    }

    /// The part drawn sharp over the blurred scene.
    pub fn draw_over_blur(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, self.blur_split.unwrap_or(0)..self.quad_count);
    }

    pub fn draw_before_models(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, 0..self.split);
    }

    pub fn draw_after_models(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, self.split..self.quad_count);
    }

    pub fn draw_before_models_in_depth_pass(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(true, pass, 0..self.split);
    }

    pub fn draw_after_models_in_depth_pass(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(true, pass, self.split..self.quad_count);
    }

    fn draw_range(
        &self,
        in_depth_pass: bool,
        pass: &mut wgpu::RenderPass<'_>,
        range: std::ops::Range<u32>,
    ) {
        let Some((quads, start)) = self.quads.as_ref().filter(|_| !range.is_empty()) else {
            return;
        };
        let (normal, invert) = if in_depth_pass {
            (
                &self.pipelines.normal_in_depth_pass,
                &self.pipelines.invert_in_depth_pass,
            )
        } else {
            (&self.pipelines.normal, &self.pipelines.invert)
        };
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, quads.slice(*start..));
        let start = self.invert.start.clamp(range.start, range.end);
        let end = self.invert.end.clamp(start, range.end);
        for (pipeline, part) in [
            (normal, range.start..start),
            (invert, start..end),
            (normal, end..range.end),
        ] {
            if !part.is_empty() {
                pass.set_pipeline(pipeline);
                pass.draw(0..4, part);
            }
        }
    }
}

/// A 64x64 picture as 128x128, every texel four times.
fn double_icon(rgba: &[u8]) -> Vec<u8> {
    let side = ICON_SIZE as usize;
    let mut out = Vec::with_capacity(rgba.len() * 4);
    for y in 0..side * 2 {
        for x in 0..side * 2 {
            let from = ((y / 2) * side + x / 2) * 4;
            out.extend_from_slice(&rgba[from..from + 4]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_cover_is_drawn_from_the_copy_that_fits_its_place() {
        let part = |scale: f32| {
            let mut ui = Ui::new();
            ui.begin(1920, 1080, scale);
            ui.song_cover(10.0, 10.0, 24.0, [1.0; 4], 3.0);
            ui.quads[0].values().map(|value| value * 384.0)
        };
        assert_eq!(part(4.0), [1.5, 1.0, 382.5, 255.0]);
        assert_eq!(part(2.0), [1.5, 257.0, 190.5, 383.0]);
    }

    #[test]
    fn the_small_cover_is_the_average_of_the_large_one() {
        let mut rgba = vec![0; 4 * 4 * 4];
        for texel in [0, 1, 4, 5] {
            rgba[texel * 4..][..4].copy_from_slice(&[255, 0, 9, 255]);
        }
        rgba[2 * 4] = 100;
        let half = halved(&rgba, 4);
        assert_eq!(half.len(), 2 * 2 * 4);
        assert_eq!(half[..8], [255, 0, 9, 255, 25, 0, 0, 0]);
    }

    #[test]
    fn a_nudged_icon_samples_clear_of_texel_edges_in_every_column() {
        for scale in [1.0, 2.0, 3.0, 4.0] {
            let texels: Vec<Vec<u32>> = (0..9u16)
                .map(|column| {
                    let mut ui = Ui::new();
                    ui.begin(1708, 960, scale);
                    ui.set_icon_nudge(0.125);
                    let x = 48.0 + 18.0 * f32::from(column);
                    ui.icon(x, 100.0, 16.0, 16.0, column, [1.0; 4]);
                    let (left, right) = (ui.quads[0].corner(0), ui.quads[0].corner(1));
                    let [from, to] = [0, 1].map(|corner| ui.quads[0].sample(corner)[0]);
                    let cell = (u32::from(column) % ICON_COLS * ICON_CELL) as f32;
                    let width = right[0] - left[0];
                    (0..width as u32)
                        .map(|pixel| {
                            let along = (pixel as f32 + 0.5) / width;
                            let u = from + along * (to - from);
                            let at = u * ICON_SHEET.0 as f32 - cell;
                            assert!(
                                (0.1..=0.9).contains(&at.fract()),
                                "scale {scale} column {column} pixel {pixel}: {at}"
                            );
                            at as u32
                        })
                        .collect()
                })
                .collect();
            assert!(texels.iter().all(|column| *column == texels[0]), "{scale}");
        }
    }

    #[test]
    fn a_text_field_has_the_keyboard_for_the_frame_that_draws_it() {
        let mut ui = Ui::new();
        ui.begin(1280, 720, 2.0);
        assert_eq!(ui.typing(), None);
        ui.typing_at(4.0, 300.0, 100.0, 12.0);
        assert_eq!(ui.typing(), Some([8.0, 600.0, 200.0, 24.0]));
        ui.begin(1280, 720, 2.0);
        assert_eq!(ui.typing(), None);
    }

    #[test]
    fn mask_icons_take_whole_art_steps() {
        for (wanted, side) in [
            (3.0, 16),
            (37.3, 32),
            (74.7, 80),
            (149.3, 144),
            (900.0, 256),
        ] {
            assert_eq!(mask_side(wanted), side, "{wanted}");
        }
    }

    #[test]
    fn resampled_masks_keep_hard_edges_on_whole_steps() {
        let mut rgba = vec![0; 4 * 4 * 4];
        for row in 0..4 {
            for column in 0..2 {
                rgba[(row * 4 + column) * 4 + 3] = 255;
            }
        }
        assert_eq!(resample_alpha(&rgba, 4, 2), [255, 0, 255, 0]);
        let grown = resample_alpha(&rgba, 4, 8);
        assert_eq!(&grown[..8], [255, 255, 255, 255, 0, 0, 0, 0]);
        assert_eq!(resample_alpha(&rgba, 4, 1), [128]);
    }

    #[test]
    fn high_resolution_item_icons_are_uploaded() {
        let first = mako_assets::GUI_ICONS_EXTRA_TOP;
        let last = first + mako_assets::GUI_ICONS_EXTRA_HEIGHT - 1;
        for row in [first, last] {
            assert!(
                GUI_UPLOADS
                    .iter()
                    .any(|(top, rows)| (*top..top + rows).contains(&row))
            );
        }
    }

    #[test]
    fn theme_pictures_fill_the_screen_without_stretching() {
        assert_eq!(cover(16.0 / 9.0, 16.0 / 9.0), (0.5, 0.5));
        let (u, v) = cover(2.0, 1.0);
        assert_eq!(u, 0.5);
        assert!((v - 0.25).abs() < 1e-6);
        let (u, v) = cover(1.0, 2.0);
        assert!((u - 0.25).abs() < 1e-6);
        assert_eq!(v, 0.5);
        assert_eq!(cover(0.0, 1.0), (0.5, 0.5));
    }

    #[test]
    fn glint_quads_carry_their_place_in_the_atlas_and_the_glint_shape() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 2.0);
        let mask = [0.0, 0.0, 16.0, 16.0];
        ui.glint_sprite(3.0, 4.0, 16.0, 16.0, [mask; 2], [32.0, 64.0, 16.0, 16.0]);
        assert_eq!(ui.index_count(), 6);
        let glint = &ui.quads[0];
        assert_eq!(glint.kind(), quad::GLINT);
        assert_eq!(glint.extra(), quad::pack_mask([32.0, 64.0, 16.0, 16.0]));
        let [u, size] = quad::pack_mask(mask);
        assert_eq!(glint.words(), [u, size, u, size]);
        assert_eq!(glint.corner(2), [38.0, 40.0]);
        let shader = include_str!("ui.wgsl");
        assert!(shader.contains("rotate(local, -50.0) + vec2<f32>(t / 3.0, 0.0)"));
        assert!(shader.contains("rotate(local, 10.0) + vec2<f32>(-t / 4.873, 0.0)"));
        let tile = crate::entities::GLINT_TEXELS_PER_TILE;
        assert!(shader.contains(&format!("const GLINT_TEXELS_PER_TILE: f32 = {tile:.1};")));
    }

    #[test]
    fn the_parts_of_the_gui_sheet_cover_it_and_the_shader_knows_them() {
        let mut row = 0;
        for part in &GUI_PARTS {
            assert_eq!(part.top, row);
            assert!(part.to + part.rows <= GUI_SHEETS[part.sheet].1);
            row += part.rows;
        }
        assert_eq!(row, GUI_HEIGHT);

        let shader = include_str!("ui.wgsl");
        for (name, (_, rows)) in ["GUI_SIZE", "CELLS_SIZE", "LARGE_ICONS_SIZE"]
            .into_iter()
            .zip(GUI_SHEETS)
        {
            let line = format!("const {name}: vec2<f32> = vec2<f32>({GUI_WIDTH}.0, {rows}.0);");
            assert!(shader.contains(&line), "{line}");
        }
        for (name, top) in [
            ("CELLS_TOP", mako_assets::GUI_GLYPH_TOP),
            ("SKULLS_TOP", mako_assets::GUI_SKULL_TOP),
            ("LARGE_ICONS_TOP", mako_assets::GUI_ICONS_EXTRA_TOP),
            ("FINE_TOP", GUI_HEIGHT),
        ] {
            let line = format!("const {name}: f32 = {top}.0;");
            assert!(shader.contains(&line), "{line}");
        }
    }

    #[test]
    fn a_turned_picture_keeps_its_corners() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 2.0);
        let pos = [[1.0, 0.0], [5.0, 1.0], [4.0, 5.0], [0.0, 4.0]];
        let upright = [[16.0, 32.0], [32.0, 32.0], [32.0, 48.0], [16.0, 48.0]];
        for turn in 0..4 {
            let mut uv = upright;
            uv.rotate_left(turn);
            ui.quad(10.0, 20.0, &pos, &uv, [1.0; 4]);
            let quad = ui.quads[turn];
            for corner in 0..4 {
                let [x, y] = pos[corner];
                assert_eq!(quad.corner(corner), [(x + 10.0) * 2.0, (y + 20.0) * 2.0]);
                assert_eq!(quad.sample(corner), uv[corner], "turn {turn}");
            }
        }
    }

    #[test]
    fn the_shader_validates() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        let module = wgpu::naga::front::wgsl::parse_str(include_str!("ui.wgsl")).unwrap();
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap();
    }

    #[test]
    fn an_icon_glint_is_one_quad_masked_by_the_icon_and_scaled_by_the_strength() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 2.0);
        ui.glint_icon(3.0, 4.0, 16.0, 16.0, 5);
        assert_eq!(ui.quads.len(), 1);
        let clock = crate::v774::GlintClock::new(0.0, 0.5);
        let screen = ScreenUniform::new(&ui);
        let place = crate::v774::SpritePlace::default();
        let shown = |glint: &Quad, place: &crate::v774::SpritePlace| {
            let tiles = glint.glint_tiles([1.0, 1.0]);
            let [right, down] = screen.item_glint_sides;
            let end = clock.item_uv(place, [1.0, 1.0]);
            (0..2).all(|axis| {
                let at = screen.item_glint[axis] + right[axis] * tiles[0] + down[axis] * tiles[1];
                (at - end[axis]).abs() < 1e-5
            })
        };
        assert!(shown(&ui.quads[0], &place));
        assert_eq!(ui.quads[0].corner(2), [38.0, 40.0]);
        let tint = quad::pack_color([0.75, 0.75, 0.75, 1.0]);
        assert_eq!(ui.quads[0].color(), quad::unpack_color(tint));
        ui.begin(100, 100, 2.0);
        let second = crate::v774::SpritePlace {
            at: [19.0, 1.0],
            ..place
        };
        ui.set_icon_glint(5, vec![place, second]);
        ui.glint_icon(3.0, 4.0, 16.0, 16.0, 5);
        assert_eq!(ui.quads.len(), 2);
        assert!(shown(&ui.quads[0], &place) && shown(&ui.quads[1], &second));
        assert!(!shown(&ui.quads[1], &place));
        ui.begin(100, 100, 2.0);
        ui.glint_icon(0.0, 0.0, 16.0, 16.0, u16::MAX);
        ui.set_item_glint(clock, 0.0);
        ui.glint_icon(0.0, 0.0, 16.0, 16.0, 5);
        ui.set_item_glint(clock, f32::NAN);
        ui.glint_icon(0.0, 0.0, 16.0, 16.0, 5);
        assert!(ui.quads.is_empty());
    }

    #[test]
    fn glint_tint_colours_glint_quads_and_rejects_bad_values() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        ui.glint_sprite(0.0, 0.0, 4.0, 4.0, [[0.0; 4]; 2], [0.0; 4]);
        let tint = |color| quad::unpack_color(quad::pack_color(color));
        assert_eq!(ui.quads[0].color(), tint([0.5, 0.25, 0.8, 1.0]));
        ui.begin(100, 100, 1.0);
        ui.set_glint_tint([0.1, 0.9, 0.3]);
        ui.glint_sprite(0.0, 0.0, 4.0, 4.0, [[0.0; 4]; 2], [0.0; 4]);
        assert_eq!(ui.quads[0].color(), tint([0.1, 0.9, 0.3, 1.0]));
        ui.set_glint_tint([f32::INFINITY, 0.0, 0.0]);
        assert_eq!(ui.glint_tint, [0.5, 0.25, 0.8, 1.0]);
    }

    #[test]
    fn scaling_moves_vertices_around_the_centre_only_after_the_mark() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        ui.glint_sprite(0.0, 0.0, 10.0, 10.0, [[0.0; 4]; 2], [0.0; 4]);
        let mark = ui.vertex_count();
        ui.glint_sprite(0.0, 0.0, 10.0, 10.0, [[0.0; 4]; 2], [0.0; 4]);
        ui.scale_since(mark, (5.0, 5.0), (0.5, 2.0));
        assert_eq!(ui.quads[0].corner(2), [10.0, 10.0]);
        assert_eq!(ui.quads[1].corner(0), [2.5, -5.0]);
        assert_eq!(ui.quads[1].corner(2), [7.5, 15.0]);
    }

    #[test]
    fn fading_changes_only_what_was_drawn_after_the_mark() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, [1.0, 1.0, 1.0, 0.8], 0.0);
        let start = ui.vertex_count();
        ui.rect(20.0, 0.0, 10.0, 10.0, [1.0, 1.0, 1.0, 0.8], 0.0);
        ui.fade_since(start, 0.5);
        assert_eq!(start, 4);
        assert!((ui.quads[0].color()[3] - 0.8).abs() < 1e-4);
        assert!((ui.quads[1].color()[3] - 0.4).abs() < 1e-4);
    }

    #[test]
    fn clip_rects_are_scaled_and_reset_every_frame() {
        let mut ui = Ui::new();
        ui.begin(200, 200, 2.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 0.0);
        ui.set_clip(Some((5.0, 10.0, 20.0, 30.0)));
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 0.0);
        ui.set_clip(None);
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 0.0);
        assert_eq!(ui.quads[0].cut(), None);
        assert_eq!(ui.quads[1].cut(), Some([10, 20, 50, 80]));
        assert_eq!(ui.quads[2].cut(), None);
        ui.set_clip(Some((0.0, 0.0, 1.0, 1.0)));
        ui.begin(200, 200, 2.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 0.0);
        assert_eq!(ui.quads[0].cut(), None);
    }

    #[test]
    fn colors_from_hex() {
        assert_eq!(rgb(0xff0000), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(rgba(0x0772fe, 0.5)[3], 0.5);
    }

    #[test]
    fn text_is_measured_and_scaled() {
        let mut ui = Ui::new();
        ui.begin(1280, 720, 1.0);
        let one = ui.text_width("Resume", 16.0, Weight::SemiBold);
        assert!(one > 30.0 && one < 90.0, "{one}");
        ui.begin(2560, 1440, 2.0);
        let two = ui.text_width("Resume", 16.0, Weight::SemiBold);
        assert!((one - two).abs() < 2.0, "{one} {two}");
        assert_eq!(ui.size(), (1280.0, 720.0));
        let drawn = ui.text(10.0, 10.0, "Resume", 16.0, Weight::SemiBold, rgb(0xffffff));
        assert!((drawn - two).abs() < 1.0);
        assert_eq!(ui.index_count(), 6 * 6);
    }

    #[test]
    fn unknown_glyphs_fall_back_and_rects_skip_empty() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        assert!(ui.text_width("\u{10FFFF}", 14.0, Weight::Regular) > 0.0);
        ui.rect(0.0, 0.0, 0.0, 10.0, rgb(0), 4.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, rgba(0, 0.0), 4.0);
        assert!(ui.quads.is_empty());
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 40.0);
        assert_eq!(ui.quads[0].values(), [5.0, 5.0, 5.0, 0.0]);
        ui.stroke(0.0, 0.0, 10.0, 10.0, rgb(0), 2.0, 0.0);
        assert_eq!(ui.quads.len(), 1);
        ui.stroke(0.0, 0.0, 10.0, 10.0, rgb(0), 2.0, 1.5);
        assert_eq!(ui.quads[1].values(), [5.0, 5.0, 2.0, 1.5]);
    }

    #[test]
    fn square_rectangles_on_the_pixel_grid_need_no_smooth_edge() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 2.0);
        ui.rect(1.0, 2.0, 10.0, 4.5, rgb(0), 0.0);
        ui.rect(1.25, 2.0, 10.0, 4.5, rgb(0), 0.0);
        ui.rect(1.0, 2.0, 10.0, 4.5, rgb(0), 1.0);
        let kinds: Vec<u32> = ui.quads.iter().map(Quad::kind).collect();
        assert_eq!(kinds, [quad::FLAT, quad::SHAPE, quad::SHAPE]);
        assert_eq!(ui.quads[0].corner(2), [22.0, 13.0]);
        assert_eq!(ui.quads[1].corner(0), [1.5, 3.0]);
    }

    #[test]
    fn only_drawn_blur_rects_need_the_blurred_backdrop() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 2.0);
        ui.blur_rect(0.0, 0.0, 0.0, 10.0, rgb(0), 2.0);
        assert!(!ui.has_blur());
        ui.blur_rect(0.0, 0.0, 10.0, 10.0, rgb(0), 2.0);
        assert!(ui.has_blur());
        ui.begin(100, 100, 1.0);
        assert!(!ui.has_blur());
    }

    #[test]
    fn atlas_overflow_resets_instead_of_failing() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        for px in 0..60 {
            let size = 40.0 + px as f32;
            ui.text_width("ABCDEFGHIJKLMNOPQRSTUVWXYZ", size, Weight::SemiBold);
        }
        assert!(ui.text_width("A", 200.0, Weight::Regular) > 0.0);
    }

    #[test]
    fn particle_shapes_are_solid_in_the_middle_and_empty_in_the_corners() {
        for shape in [
            Particle::Petal,
            Particle::Dot,
            Particle::Sparkle,
            Particle::Lily,
        ] {
            let mut bitmap = [0u8; (PARTICLE_LARGE * PARTICLE_LARGE) as usize];
            bake_particle(shape, PARTICLE_LARGE, &mut bitmap);
            let at = |x: u32, y: u32| bitmap[(y * PARTICLE_LARGE + x) as usize];
            let mid = PARTICLE_LARGE / 2;
            assert!(at(mid, mid) > 150, "{shape:?} is solid in the middle");
            for (x, y) in [(0, 0), (PARTICLE_LARGE - 1, 0), (0, PARTICLE_LARGE - 1)] {
                assert_eq!(at(x, y), 0, "{shape:?} is empty in the corner");
            }
        }
        let mut ring = [0u8; (PARTICLE_LARGE * PARTICLE_LARGE) as usize];
        bake_particle(Particle::Bubble, PARTICLE_LARGE, &mut ring);
        let mid = PARTICLE_LARGE / 2;
        let edge = ring[(mid * PARTICLE_LARGE + 3) as usize];
        assert!(edge > ring[(mid * PARTICLE_LARGE + mid) as usize]);
    }

    #[test]
    fn a_particle_is_one_turned_quad_and_is_baked_once() {
        let mut ui = Ui::new();
        ui.begin(200, 200, 1.0);
        let turn = std::f32::consts::FRAC_PI_2;
        ui.particle(Particle::Petal, (50.0, 50.0), (10.0, 20.0), turn, [1.0; 4]);
        assert_eq!(ui.quad_count(), 1);
        let first = ui.quads[0].corner(0);
        assert!((first[0] - 60.0).abs() < 1e-3 && (first[1] - 45.0).abs() < 1e-3);
        let uv = ui.particles[Particle::Petal as usize][0];
        assert!(uv.is_some());
        ui.particle(Particle::Petal, (80.0, 80.0), (12.0, 12.0), 0.0, [1.0; 4]);
        assert_eq!(ui.particles[Particle::Petal as usize][0], uv);
        ui.particle(
            Particle::Dot,
            (80.0, 80.0),
            (12.0, 12.0),
            0.0,
            [1.0, 1.0, 1.0, 0.0],
        );
        assert_eq!(ui.quad_count(), 2);
    }
}
