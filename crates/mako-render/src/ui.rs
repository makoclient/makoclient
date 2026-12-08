use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::frame_arena::{ArenaSlice, FrameArena};
use crate::frame_uniforms::{FrameUniforms, Slot, slot_binding};
use crate::queue_gate::GatedQueue;

const ATLAS_SIZE: u32 = 1024;
const GUI_WIDTH: u32 = mako_assets::GUI_ATLAS_SIZE;
const GUI_HEIGHT: u32 = mako_assets::GUI_ATLAS_HEIGHT;
pub const ICON_SIZE: u32 = 64;
const ICON_COLS: u32 = 8;
const ICON_ROWS: u32 = 12;
pub const ICON_SLOTS: u16 = (ICON_COLS * ICON_ROWS) as u16;
const CAPE_FACE: (u32, u32) = crate::entities::HD_CAPE_FRONT;
const CAPE_SLOTS: u32 = crate::entities::HD_CAPES as u32;
const GLINT_SIZE: u32 = mako_assets::GLINT_SIZE;
const ICON_SHEET: (u32, u32) = (ICON_COLS * ICON_SIZE, ICON_ROWS * ICON_SIZE);
const GLYPH_PADDING: u32 = 1;
const GLYPH_COLUMNS: u32 = GUI_WIDTH / mako_assets::GLYPH_CELL;
const GLYPH_SLOTS: u32 = GLYPH_COLUMNS * mako_assets::GUI_GLYPH_ROWS;
const MAX_TEXT_PX: f32 = 256.0;
const REGULAR_TTF: &[u8] = include_bytes!("../assets/fonts/Poppins-Regular.ttf");
const SEMIBOLD_TTF: &[u8] = include_bytes!("../assets/fonts/Poppins-SemiBold.ttf");
const BRAND_TTF: &[u8] = include_bytes!("../assets/fonts/Tektur-SemiBold.ttf");

pub type Color = [f32; 4];

const VANILLA_GLINT_TINT: Color = [0.5, 0.25, 0.8, 1.0];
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

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct UiVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: Color,
    local: [f32; 2],
    half: [f32; 2],
    shape: [f32; 2],
    clip: [f32; 4],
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    weight: Weight,
    px: u16,
    ch: char,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dirty {
    min_y: u32,
    max_y: u32,
}

pub const LINE_HEIGHT: f32 = 1.5;
const CAP_HEIGHT: f32 = 0.7;

pub struct Ui {
    regular: fontdue::Font,
    semibold: fontdue::Font,
    brand: fontdue::Font,
    glyphs: HashMap<GlyphKey, Option<Glyph>>,
    atlas: Vec<u8>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    dirty: Option<Dirty>,
    vertices: Vec<UiVertex>,
    indices: Vec<u32>,
    model_split: Option<u32>,
    invert: std::ops::Range<u32>,
    scale: f32,
    width: f32,
    height: f32,
    clip: [f32; 4],
    glint_time: f32,
    glint_tint: Color,
    cells: HashMap<u64, u32>,
    cells_full: bool,
    cell_uploads: Vec<(u32, Box<[u8; mako_assets::GLYPH_CELL_BYTES]>)>,
    blurs: bool,
}

impl Ui {
    pub fn new() -> Self {
        let settings = fontdue::FontSettings::default();
        let load = |bytes| match fontdue::Font::from_bytes(bytes, settings) {
            Ok(font) => font,
            Err(error) => panic!("bundled UI font is invalid: {error}"),
        };
        Self {
            regular: load(REGULAR_TTF),
            semibold: load(SEMIBOLD_TTF),
            brand: load(BRAND_TTF),
            glyphs: HashMap::new(),
            atlas: vec![0; (ATLAS_SIZE * ATLAS_SIZE) as usize],
            shelf_x: GLYPH_PADDING,
            shelf_y: GLYPH_PADDING,
            shelf_h: 0,
            dirty: None,
            vertices: Vec::new(),
            indices: Vec::new(),
            model_split: None,
            invert: 0..0,
            scale: 1.0,
            width: 1.0,
            height: 1.0,
            clip: NO_CLIP,
            glint_time: 0.0,
            glint_tint: VANILLA_GLINT_TINT,
            cells: HashMap::new(),
            cells_full: false,
            cell_uploads: Vec::new(),
            blurs: false,
        }
    }

    pub fn set_glint_tint(&mut self, tint: [f32; 3]) {
        self.glint_tint = if tint.iter().all(|c| c.is_finite()) {
            [tint[0], tint[1], tint[2], 1.0]
        } else {
            VANILLA_GLINT_TINT
        };
    }

    pub fn set_glint_time(&mut self, seconds: f32) {
        self.glint_time = if seconds.is_finite() { seconds } else { 0.0 };
    }

    pub fn begin(&mut self, width_px: u32, height_px: u32, scale: f32) {
        self.vertices.clear();
        self.indices.clear();
        self.blurs = false;
        self.model_split = None;
        self.invert = 0..0;
        self.clip = NO_CLIP;
        if self.cells_full {
            self.cells_full = false;
            self.cells.clear();
        }
        self.scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        self.width = width_px.max(1) as f32;
        self.height = height_px.max(1) as f32;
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

    pub fn set_clip(&mut self, rect: Option<(f32, f32, f32, f32)>) {
        let s = self.scale;
        self.clip = match rect {
            Some((x, y, w, h)) => [x * s, y * s, (x + w) * s, (y + h) * s],
            None => NO_CLIP,
        };
    }

    pub fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: Color) {
        let s = self.scale;
        let (ax, ay, bx, by) = (from.0 * s, from.1 * s, to.0 * s, to.1 * s);
        let (dx, dy) = (bx - ax, by - ay);
        let length = (dx * dx + dy * dy).sqrt();
        if width <= 0.0 || color[3] <= 0.0 || !length.is_finite() {
            return;
        }
        let (ux, uy) = if length > 0.0 {
            (dx / length, dy / length)
        } else {
            (1.0, 0.0)
        };
        let radius = width * s / 2.0;
        let half = [length / 2.0 + radius, radius];
        let pad = 1.0;
        let center = ((ax + bx) / 2.0, (ay + by) / 2.0);
        let base = self.vertices.len() as u32;
        for (lx, ly) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let local = [lx * (half[0] + pad), ly * (half[1] + pad)];
            self.vertices.push(UiVertex {
                pos: [
                    center.0 + local[0] * ux - local[1] * uy,
                    center.1 + local[0] * uy + local[1] * ux,
                ],
                uv: [0.0, 0.0],
                color,
                local,
                half,
                shape: [radius, 0.0],
                clip: self.clip,
            });
        }
        self.push_quad(base);
    }

    pub fn begin_invert(&mut self) {
        let at = self.indices.len() as u32;
        self.invert = at..at;
    }

    pub fn end_invert(&mut self) {
        self.invert.end = self.indices.len() as u32;
    }

    pub fn split_for_models(&mut self) {
        self.model_split = Some(self.indices.len() as u32);
    }

    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    pub fn scale_since(&mut self, start: usize, center: (f32, f32), factor: (f32, f32)) {
        let s = self.scale;
        let (cx, cy) = (center.0 * s, center.1 * s);
        for vertex in self.vertices.iter_mut().skip(start) {
            vertex.pos[0] = cx + (vertex.pos[0] - cx) * factor.0;
            vertex.pos[1] = cy + (vertex.pos[1] - cy) * factor.1;
        }
    }

    pub fn fade_since(&mut self, start: usize, opacity: f32) {
        let opacity = opacity.clamp(0.0, 1.0);
        for vertex in self.vertices.iter_mut().skip(start) {
            vertex.color[3] *= opacity;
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
        self.rounded_shape(x, y, w, h, [color; 4], radius, stroke);
    }

    pub fn gradient_rect(
        &mut self,
        (x, y, w, h): (f32, f32, f32, f32),
        (from, to): (Color, Color),
        radius: f32,
    ) {
        self.rounded_shape(x, y, w, h, [from, from, to, to], radius, 0.0);
    }

    #[allow(clippy::too_many_arguments)]
    fn rounded_shape(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        colors: [Color; 4],
        radius: f32,
        stroke: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || colors.iter().all(|color| color[3] <= 0.0) {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let half = [w / 2.0, h / 2.0];
        let radius = (radius * s).clamp(0.0, half[0].min(half[1]));
        let pad = 1.0;
        let corners = [
            (x - pad, y - pad),
            (x + w + pad, y - pad),
            (x + w + pad, y + h + pad),
            (x - pad, y + h + pad),
        ];
        let center = (x + half[0], y + half[1]);
        let base = self.vertices.len() as u32;
        for ((px, py), color) in corners.into_iter().zip(colors) {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [0.0, 0.0],
                color,
                local: [px - center.0, py - center.1],
                half,
                shape: [radius, -stroke * s],
                clip: self.clip,
            });
        }
        self.push_quad(base);
    }

    pub fn blur_rect(&mut self, x: f32, y: f32, w: f32, h: f32, tint: Color, radius: f32) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        self.blurs = true;
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let half = [w / 2.0, h / 2.0];
        let radius = (radius * s).clamp(0.0, half[0].min(half[1]));
        let pad = 1.0;
        let center = (x + half[0], y + half[1]);
        let base = self.vertices.len() as u32;
        for (px, py) in [
            (x - pad, y - pad),
            (x + w + pad, y - pad),
            (x + w + pad, y + h + pad),
            (x - pad, y + h + pad),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [0.0, 0.0],
                color: tint,
                local: [px - center.0, py - center.1],
                half,
                shape: [radius, 3.0],
                clip: self.clip,
            });
        }
        self.push_quad(base);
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
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 {
            return;
        }
        let (u_half, v_half) = cover(w / h, aspect);
        let (u0, u1, v0, v1) = (0.5 - u_half, 0.5 + u_half, 0.5 - v_half, 0.5 + v_half);
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let half = [w / 2.0, h / 2.0];
        let radius = (radius * s).clamp(0.0, half[0].min(half[1]));
        let center = (x + half[0], y + half[1]);
        let base = self.vertices.len() as u32;
        for (px, py, u, v) in [
            (x, y, u0, v0),
            (x + w, y, u1, v0),
            (x + w, y + h, u1, v1),
            (x, y + h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [u, v],
                color: tint,
                local: [px - center.0, py - center.1],
                half: [half[0] + 0.5, half[1] + 0.5],
                shape: [radius, 4.0],
                clip: self.clip,
            });
        }
        self.push_quad(base);
    }

    pub fn sprite(&mut self, x: f32, y: f32, w: f32, h: f32, src: [f32; 4], tint: Color) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let gw = GUI_WIDTH as f32;
        let gh = GUI_HEIGHT as f32;
        let (u0, v0, u1, v1) = (
            src[0] / gw,
            src[1] / gh,
            (src[0] + src[2]) / gw,
            (src[1] + src[3]) / gh,
        );
        let base = self.vertices.len() as u32;
        for (px, py, u, v) in [
            (x, y, u0, v0),
            (x + w, y, u1, v0),
            (x + w, y + h, u1, v1),
            (x, y + h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [u, v],
                color: tint,
                local: [0.0, 0.0],
                half: [0.0, 0.0],
                shape: [0.0, 2.0],
                clip: self.clip,
            });
        }
        self.push_quad(base);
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
                    return None;
                }
                let pixels = pixels()?;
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

    pub fn icon(&mut self, x: f32, y: f32, w: f32, h: f32, slot: u16, tint: Color) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 || slot >= ICON_SLOTS {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let slot = u32::from(slot);
        let (sw, sh) = (ICON_SHEET.0 as f32, ICON_SHEET.1 as f32);
        let (u0, v0) = (
            (slot % ICON_COLS * ICON_SIZE) as f32 / sw,
            (slot / ICON_COLS * ICON_SIZE) as f32 / sh,
        );
        let (u1, v1) = (u0 + ICON_SIZE as f32 / sw, v0 + ICON_SIZE as f32 / sh);
        let base = self.vertices.len() as u32;
        for (px, py, u, v) in [
            (x, y, u0, v0),
            (x + w, y, u1, v0),
            (x + w, y + h, u1, v1),
            (x, y + h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [u, v],
                color: tint,
                local: [0.0, 0.0],
                half: [0.0, 0.0],
                shape: [0.0, 5.0],
                clip: self.clip,
            });
        }
        self.push_quad(base);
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
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let half = [w / 2.0, h / 2.0];
        let radius = (radius * s).clamp(0.0, half[0].min(half[1]));
        let center = (x + half[0], y + half[1]);
        let slot = u32::from(slot);
        let (sw, sh) = (ICON_SHEET.0 as f32, ICON_SHEET.1 as f32);
        let (u0, v0) = (
            (slot % ICON_COLS * ICON_SIZE) as f32 / sw,
            (slot / ICON_COLS * ICON_SIZE) as f32 / sh,
        );
        let (u1, v1) = (u0 + ICON_SIZE as f32 / sw, v0 + ICON_SIZE as f32 / sh);
        let base = self.vertices.len() as u32;
        for (px, py, u, v) in [
            (x, y, u0, v0),
            (x + w, y, u1, v0),
            (x + w, y + h, u1, v1),
            (x, y + h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [u, v],
                color: tint,
                local: [px - center.0, py - center.1],
                half: [half[0] + 0.5, half[1] + 0.5],
                shape: [radius, 5.0],
                clip: self.clip,
            });
        }
        self.push_quad(base);
    }

    pub fn cape_face(&mut self, x: f32, y: f32, w: f32, h: f32, slot: u16, tint: Color) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 || u32::from(slot) >= CAPE_SLOTS {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let (face_w, face_h) = (CAPE_FACE.0 as f32, CAPE_FACE.1 as f32);
        let sheet_h = face_h * CAPE_SLOTS as f32;
        let (u0, u1) = (0.5 / face_w, 1.0 - 0.5 / face_w);
        let top = f32::from(slot) * face_h;
        let (v0, v1) = ((top + 0.5) / sheet_h, (top + face_h - 0.5) / sheet_h);
        let base = self.vertices.len() as u32;
        for (px, py, u, v) in [
            (x, y, u0, v0),
            (x + w, y, u1, v0),
            (x + w, y + h, u1, v1),
            (x, y + h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [u, v],
                color: tint,
                local: [0.0, 0.0],
                half: [0.0, 0.0],
                shape: [0.0, 7.0],
                clip: self.clip,
            });
        }
        self.push_quad(base);
    }

    pub fn quad(&mut self, x: f32, y: f32, pos: &[[f32; 2]; 4], uv: &[[f32; 2]; 4], tint: Color) {
        if tint[3] <= 0.0 {
            return;
        }
        let s = self.scale;
        let gw = GUI_WIDTH as f32;
        let gh = GUI_HEIGHT as f32;
        let base = self.vertices.len() as u32;
        for (p, t) in pos.iter().zip(uv) {
            self.vertices.push(UiVertex {
                pos: [(x + p[0]) * s, (y + p[1]) * s],
                uv: [t[0] / gw, t[1] / gh],
                color: tint,
                local: [0.0, 0.0],
                half: [0.0, 0.0],
                shape: [0.0, 2.0],
                clip: self.clip,
            });
        }
        self.push_quad(base);
    }

    pub fn glint_sprite(&mut self, x: f32, y: f32, w: f32, h: f32, src: [f32; 4]) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let s = self.scale;
        let gw = GUI_WIDTH as f32;
        let gh = GUI_HEIGHT as f32;
        let (u0, v0, u1, v1) = (
            src[0] / gw,
            src[1] / gh,
            (src[0] + src[2]) / gw,
            (src[1] + src[3]) / gh,
        );
        let base = self.vertices.len() as u32;
        for (lx, ly, u, v) in [
            (0.0, 0.0, u0, v0),
            (w, 0.0, u1, v0),
            (w, h, u1, v1),
            (0.0, h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [(x + lx) * s, (y + ly) * s],
                uv: [u, v],
                color: self.glint_tint,
                local: [lx, ly],
                half: [0.0, 0.0],
                shape: [0.0, 6.0],
                clip: self.clip,
            });
        }
        self.push_quad(base);
    }

    pub fn glint_quad(&mut self, x: f32, y: f32, pos: &[[f32; 2]; 4], uv: &[[f32; 2]; 4]) {
        let s = self.scale;
        let gw = GUI_WIDTH as f32;
        let gh = GUI_HEIGHT as f32;
        let base = self.vertices.len() as u32;
        for (p, t) in pos.iter().zip(uv) {
            self.vertices.push(UiVertex {
                pos: [(x + p[0]) * s, (y + p[1]) * s],
                uv: [t[0] / gw, t[1] / gh],
                color: self.glint_tint,
                local: *p,
                half: [0.0, 0.0],
                shape: [0.0, 6.0],
                clip: self.clip,
            });
        }
        self.push_quad(base);
    }

    pub fn line_height(&self, size: f32) -> f32 {
        size * LINE_HEIGHT
    }

    pub fn text_width(&mut self, text: &str, size: f32, weight: Weight) -> f32 {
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
        let px = self.pixel_size(size);
        let baseline = self.baseline(y, size);
        let mut pen = (x * self.scale).round();
        for ch in text.chars() {
            let Some(glyph) = self.glyph(weight, px, ch) else {
                continue;
            };
            if glyph.width > 0.0 {
                let left = pen + glyph.xmin;
                let top = baseline - glyph.height - glyph.ymin;
                let base = self.vertices.len() as u32;
                let [u0, v0, u1, v1] = glyph.uv;
                for (px, py, u, v) in [
                    (left, top, u0, v0),
                    (left + glyph.width, top, u1, v0),
                    (left + glyph.width, top + glyph.height, u1, v1),
                    (left, top + glyph.height, u0, v1),
                ] {
                    self.vertices.push(UiVertex {
                        pos: [px, py],
                        uv: [u, v],
                        color,
                        local: [0.0, 0.0],
                        half: [0.0, 0.0],
                        shape: [0.0, 1.0],
                        clip: self.clip,
                    });
                }
                self.push_quad(base);
            }
            pen += glyph.advance;
        }
        pen / self.scale - x
    }

    fn pixel_size(&self, size: f32) -> u16 {
        (size * self.scale).round().clamp(1.0, MAX_TEXT_PX) as u16
    }

    fn push_quad(&mut self, base: u32) {
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn glyph(&mut self, weight: Weight, px: u16, ch: char) -> Option<Glyph> {
        let ch = if ch.is_control() { ' ' } else { ch };
        let key = GlyphKey { weight, px, ch };
        if let Some(glyph) = self.glyphs.get(&key) {
            return *glyph;
        }
        let font = match weight {
            Weight::Regular => &self.regular,
            Weight::SemiBold => &self.semibold,
            Weight::Brand => &self.brand,
        };
        if font.lookup_glyph_index(ch) == 0 && ch != ' ' {
            let fallback = self.glyph(weight, px, '?');
            self.glyphs.insert(key, fallback);
            return fallback;
        }
        let (metrics, bitmap) = font.rasterize(ch, f32::from(px));
        let glyph = self.pack(&metrics, &bitmap);
        if glyph.is_none() && metrics.width > 0 {
            self.reset_atlas();
            return self.glyph(weight, px, ch);
        }
        self.glyphs.insert(key, glyph);
        glyph
    }

    fn pack(&mut self, metrics: &fontdue::Metrics, bitmap: &[u8]) -> Option<Glyph> {
        let (w, h) = (metrics.width as u32, metrics.height as u32);
        let mut uv = [0.0; 4];
        if w > 0 && h > 0 {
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
            for row in 0..h {
                let src = (row * w) as usize;
                let dst = ((y0 + row) * ATLAS_SIZE + x0) as usize;
                self.atlas[dst..dst + w as usize].copy_from_slice(&bitmap[src..src + w as usize]);
            }
            self.mark_dirty(y0, y0 + h);
            self.shelf_x += w + GLYPH_PADDING;
            self.shelf_h = self.shelf_h.max(h);
            let size = ATLAS_SIZE as f32;
            uv = [
                x0 as f32 / size,
                y0 as f32 / size,
                (x0 + w) as f32 / size,
                (y0 + h) as f32 / size,
            ];
        }
        Some(Glyph {
            uv,
            width: w as f32,
            height: h as f32,
            xmin: metrics.xmin as f32,
            ymin: metrics.ymin as f32,
            advance: metrics.advance_width,
        })
    }

    fn reset_atlas(&mut self) {
        self.glyphs.clear();
        self.atlas.fill(0);
        self.shelf_x = GLYPH_PADDING;
        self.shelf_y = GLYPH_PADDING;
        self.shelf_h = 0;
        self.vertices
            .retain(|v| v.shape[1] < 0.5 || v.shape[1] > 1.5);
        self.indices.clear();
        for quad in 0..(self.vertices.len() / 4) as u32 {
            self.push_quad(quad * 4);
        }
        self.mark_dirty(0, ATLAS_SIZE);
    }

    fn mark_dirty(&mut self, min_y: u32, max_y: u32) {
        self.dirty = Some(match self.dirty {
            Some(d) => Dirty {
                min_y: d.min_y.min(min_y),
                max_y: d.max_y.max(max_y),
            },
            None => Dirty { min_y, max_y },
        });
    }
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
    pad: [f32; 2],
}

pub struct UiRenderer {
    pipeline: wgpu::RenderPipeline,
    pipeline_in_depth_pass: wgpu::RenderPipeline,
    invert_pipeline: wgpu::RenderPipeline,
    invert_pipeline_in_depth_pass: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    screen: wgpu::Buffer,
    atlas: wgpu::Texture,
    atlas_view: wgpu::TextureView,
    gui: wgpu::Texture,
    vertices: Option<ArenaSlice>,
    indices: Option<ArenaSlice>,
    gui_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    linear: wgpu::Sampler,
    backdrop: wgpu::TextureView,
    theme: wgpu::TextureView,
    icons: wgpu::Texture,
    icons_view: wgpu::TextureView,
    capes: wgpu::Texture,
    capes_view: wgpu::TextureView,
    glint: wgpu::Texture,
    glint_view: wgpu::TextureView,
    repeat: wgpu::Sampler,
    index_count: u32,
    split: u32,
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
        let gui = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui gui sheets"),
            size: wgpu::Extent3d {
                width: GUI_WIDTH,
                height: GUI_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let gui_view = gui.create_view(&Default::default());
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
        let theme = Self::pixel_texture(device, queue, [0, 0, 0, 0]);
        let icons = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("ui server icons"),
                size: wgpu::Extent3d {
                    width: ICON_SHEET.0,
                    height: ICON_SHEET.1,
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
            &vec![0; (ICON_SHEET.0 * ICON_SHEET.1 * 4) as usize],
        );
        let icons_view = icons.create_view(&Default::default());
        let capes = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("ui cape faces"),
                size: wgpu::Extent3d {
                    width: CAPE_FACE.0,
                    height: CAPE_FACE.1 * CAPE_SLOTS,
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
            &vec![0; (CAPE_FACE.0 * CAPE_FACE.1 * CAPE_SLOTS * 4) as usize],
        );
        let capes_view = capes.create_view(&Default::default());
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
            ],
        });
        let bind_group = Self::make_bind_group(
            device,
            &layout,
            &screen,
            &view,
            &sampler,
            &gui_view,
            &backdrop,
            &linear,
            &theme,
            &icons_view,
            &glint_view,
            &repeat,
            &capes_view,
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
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
                        array_stride: std::mem::size_of::<UiVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x2, 1 => Float32x2, 2 => Float32x4,
                            3 => Float32x2, 4 => Float32x2, 5 => Float32x2,
                            6 => Float32x4
                        ],
                    })],
                },
                primitive: Default::default(),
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
        let pipeline = make_pipeline(None, premultiplied);
        let pipeline_in_depth_pass = make_pipeline(Some(depth_state()), premultiplied);
        let invert_pipeline = make_pipeline(None, invert);
        let invert_pipeline_in_depth_pass = make_pipeline(Some(depth_state()), invert);
        Self {
            pipeline,
            pipeline_in_depth_pass,
            invert_pipeline,
            invert_pipeline_in_depth_pass,
            layout,
            bind_group,
            screen,
            atlas,
            atlas_view: view,
            gui,
            vertices: None,
            indices: None,
            gui_view,
            sampler,
            linear,
            backdrop,
            theme,
            icons,
            icons_view,
            capes,
            capes_view,
            glint,
            glint_view,
            repeat,
            index_count: 0,
            split: 0,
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
        let mut destination = self.gui.as_image_copy();
        destination.origin = wgpu::Origin3d { x, y, z: 0 };
        queue.write_texture(
            destination,
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn make_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        screen: &wgpu::Buffer,
        atlas: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        gui: &wgpu::TextureView,
        backdrop: &wgpu::TextureView,
        linear: &wgpu::Sampler,
        theme: &wgpu::TextureView,
        icons: &wgpu::TextureView,
        glint: &wgpu::TextureView,
        repeat: &wgpu::Sampler,
        capes: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: slot_binding(
                        screen,
                        Slot::Screen,
                        std::mem::size_of::<ScreenUniform>() as u64,
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(atlas),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(gui),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(backdrop),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(linear),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(theme),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(icons),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(glint),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::Sampler(repeat),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(capes),
                },
            ],
        })
    }

    fn rebuild_bind_group(&mut self, device: &wgpu::Device) {
        self.bind_group = Self::make_bind_group(
            device,
            &self.layout,
            &self.screen,
            &self.atlas_view,
            &self.sampler,
            &self.gui_view,
            &self.backdrop,
            &self.linear,
            &self.theme,
            &self.icons_view,
            &self.glint_view,
            &self.repeat,
            &self.capes_view,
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
        let rows = mako_assets::GUI_GLYPH_TOP;
        queue.write_texture(
            self.gui.as_image_copy(),
            &rgba[..(GUI_WIDTH * rows * 4) as usize],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(GUI_WIDTH * 4),
                rows_per_image: Some(rows),
            },
            wgpu::Extent3d {
                width: GUI_WIDTH,
                height: rows,
                depth_or_array_layers: 1,
            },
        );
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
        if u32::from(slot) >= CAPE_SLOTS || rgba.len() != (CAPE_FACE.0 * CAPE_FACE.1 * 4) as usize {
            return false;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.capes,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: u32::from(slot) * CAPE_FACE.1,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(CAPE_FACE.0 * 4),
                rows_per_image: Some(CAPE_FACE.1),
            },
            wgpu::Extent3d {
                width: CAPE_FACE.0,
                height: CAPE_FACE.1,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub fn set_icon(&self, queue: &GatedQueue, slot: u16, rgba: &[u8]) -> bool {
        if slot >= ICON_SLOTS || rgba.len() != (ICON_SIZE * ICON_SIZE * 4) as usize {
            return false;
        }
        let slot = u32::from(slot);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.icons,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: slot % ICON_COLS * ICON_SIZE,
                    y: slot / ICON_COLS * ICON_SIZE,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ICON_SIZE * 4),
                rows_per_image: Some(ICON_SIZE),
            },
            wgpu::Extent3d {
                width: ICON_SIZE,
                height: ICON_SIZE,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub fn prepare(
        &mut self,
        queue: &GatedQueue,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        ui: &mut Ui,
    ) {
        uniforms.set(
            Slot::Screen,
            bytemuck::bytes_of(&ScreenUniform {
                size: [ui.width, ui.height],
                pad: [ui.glint_time, 0.0],
            }),
        );
        if let Some(dirty) = ui.dirty.take() {
            let start = (dirty.min_y * ATLAS_SIZE) as usize;
            let end = (dirty.max_y.min(ATLAS_SIZE) * ATLAS_SIZE) as usize;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: dirty.min_y,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &ui.atlas[start..end],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ATLAS_SIZE),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: ATLAS_SIZE,
                    height: dirty.max_y.min(ATLAS_SIZE) - dirty.min_y,
                    depth_or_array_layers: 1,
                },
            );
        }
        for (slot, pixels) in ui.cell_uploads.drain(..) {
            let cell = mako_assets::GLYPH_CELL;
            let mut destination = self.gui.as_image_copy();
            destination.origin = wgpu::Origin3d {
                x: (slot % GLYPH_COLUMNS) * cell,
                y: mako_assets::GUI_GLYPH_TOP + (slot / GLYPH_COLUMNS) * cell,
                z: 0,
            };
            queue.write_texture(
                destination,
                pixels.as_slice(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(cell * 4),
                    rows_per_image: Some(cell),
                },
                wgpu::Extent3d {
                    width: cell,
                    height: cell,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.vertices = None;
        self.indices = None;
        if !ui.vertices.is_empty() {
            self.vertices = arena.upload(bytemuck::cast_slice(&ui.vertices));
            self.indices = arena.upload(bytemuck::cast_slice(&ui.indices));
        }
        self.index_count = if self.vertices.is_some() && self.indices.is_some() {
            ui.indices.len() as u32
        } else {
            0
        };
        self.split = ui
            .model_split
            .map_or(self.index_count, |s| s.min(self.index_count));
        let end = ui.invert.end.min(self.index_count);
        self.invert = ui.invert.start.min(end)..end;
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, 0..self.index_count);
    }

    pub fn draw_in_depth_pass(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(true, pass, 0..self.index_count);
    }

    pub fn draw_before_models(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, 0..self.split);
    }

    pub fn draw_after_models(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, self.split..self.index_count);
    }

    pub fn draw_before_models_in_depth_pass(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(true, pass, 0..self.split);
    }

    pub fn draw_after_models_in_depth_pass(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(true, pass, self.split..self.index_count);
    }

    fn draw_range(
        &self,
        in_depth_pass: bool,
        pass: &mut wgpu::RenderPass<'_>,
        range: std::ops::Range<u32>,
    ) {
        let (normal, invert) = if in_depth_pass {
            (
                &self.pipeline_in_depth_pass,
                &self.invert_pipeline_in_depth_pass,
            )
        } else {
            (&self.pipeline, &self.invert_pipeline)
        };
        let start = self.invert.start.clamp(range.start, range.end);
        let end = self.invert.end.clamp(start, range.end);
        if start == end {
            self.draw_indices(normal, pass, range);
            return;
        }
        self.draw_indices(normal, pass, range.start..start);
        self.draw_indices(invert, pass, start..end);
        self.draw_indices(normal, pass, end..range.end);
    }

    fn draw_indices(
        &self,
        pipeline: &wgpu::RenderPipeline,
        pass: &mut wgpu::RenderPass<'_>,
        range: std::ops::Range<u32>,
    ) {
        if range.is_empty() {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        let (Some(vertices), Some(indices)) = (&self.vertices, &self.indices) else {
            return;
        };
        pass.set_vertex_buffer(0, vertices.slice());
        pass.set_index_buffer(indices.slice(), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(range, 0, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn glint_quads_carry_the_item_local_position_and_the_glint_shape() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 2.0);
        ui.glint_sprite(3.0, 4.0, 16.0, 16.0, [0.0, 0.0, 16.0, 16.0]);
        assert_eq!(ui.indices.len(), 6);
        assert!(ui.vertices.iter().all(|v| v.shape == [0.0, 6.0]));
        assert_eq!(ui.vertices[2].local, [16.0, 16.0]);
        assert_eq!(ui.vertices[2].pos, [38.0, 40.0]);
    }

    #[test]
    fn glint_tint_colours_glint_quads_and_rejects_bad_values() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        ui.glint_sprite(0.0, 0.0, 4.0, 4.0, [0.0; 4]);
        assert!(ui.vertices.iter().all(|v| v.color == [0.5, 0.25, 0.8, 1.0]));
        ui.begin(100, 100, 1.0);
        ui.set_glint_tint([0.1, 0.9, 0.3]);
        ui.glint_sprite(0.0, 0.0, 4.0, 4.0, [0.0; 4]);
        assert!(ui.vertices.iter().all(|v| v.color == [0.1, 0.9, 0.3, 1.0]));
        ui.set_glint_tint([f32::INFINITY, 0.0, 0.0]);
        assert_eq!(ui.glint_tint, [0.5, 0.25, 0.8, 1.0]);
    }

    #[test]
    fn scaling_moves_vertices_around_the_centre_only_after_the_mark() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        ui.glint_sprite(0.0, 0.0, 10.0, 10.0, [0.0; 4]);
        let mark = ui.vertex_count();
        ui.glint_sprite(0.0, 0.0, 10.0, 10.0, [0.0; 4]);
        ui.scale_since(mark, (5.0, 5.0), (0.5, 2.0));
        assert_eq!(ui.vertices[2].pos, [10.0, 10.0]);
        assert_eq!(ui.vertices[4].pos, [2.5, -5.0]);
        assert_eq!(ui.vertices[6].pos, [7.5, 15.0]);
    }

    #[test]
    fn fading_changes_only_what_was_drawn_after_the_mark() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, [1.0, 1.0, 1.0, 0.8], 0.0);
        let start = ui.vertex_count();
        ui.rect(20.0, 0.0, 10.0, 10.0, [1.0, 1.0, 1.0, 0.8], 0.0);
        ui.fade_since(start, 0.5);
        assert!(ui.vertices[..start].iter().all(|v| v.color[3] == 0.8));
        assert!(
            ui.vertices[start..]
                .iter()
                .all(|v| (v.color[3] - 0.4).abs() < 1e-6)
        );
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
        assert!(ui.vertices[..4].iter().all(|v| v.clip == NO_CLIP));
        assert!(
            ui.vertices[4..8]
                .iter()
                .all(|v| v.clip == [10.0, 20.0, 50.0, 80.0])
        );
        assert!(ui.vertices[8..].iter().all(|v| v.clip == NO_CLIP));
        ui.set_clip(Some((0.0, 0.0, 1.0, 1.0)));
        ui.begin(200, 200, 2.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 0.0);
        assert!(ui.vertices.iter().all(|v| v.clip == NO_CLIP));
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
        assert_eq!(ui.indices.len(), 6 * 6);
    }

    #[test]
    fn unknown_glyphs_fall_back_and_rects_skip_empty() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        assert!(ui.text_width("\u{10FFFF}", 14.0, Weight::Regular) > 0.0);
        ui.rect(0.0, 0.0, 0.0, 10.0, rgb(0), 4.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, rgba(0, 0.0), 4.0);
        assert!(ui.vertices.is_empty());
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 40.0);
        assert_eq!(ui.vertices[0].shape[0], 5.0);
        ui.stroke(0.0, 0.0, 10.0, 10.0, rgb(0), 2.0, 0.0);
        assert_eq!(ui.vertices.len(), 4);
        ui.stroke(0.0, 0.0, 10.0, 10.0, rgb(0), 2.0, 1.5);
        assert_eq!(ui.vertices[4].shape, [2.0, -1.5]);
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
}
