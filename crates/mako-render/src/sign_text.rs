//! Text on 1.8.9 signs. The rules are those of the real client's font renderer, see docs/block-mesh-oracle.md.

use std::collections::HashMap;

use glam::{Mat4, Vec3};
use mako_assets::{
    Glyph, Image, SheetRect, TILE_GLYPH_SLOTS, TileSheet, UnicodeFont, bold_offset, glyph_advance,
    glyph_for, tile_glyph_rect,
};

use crate::sign_line::{Style, fit};
use crate::tile_mesh::{SHEET_H, SHEET_W, TileVertex};

const LINE_HEIGHT: f32 = 10.0;
/// The real client scales the normal of the text down with the letters, so only its ambient light is left.
const SHADE: f32 = 0.4;
const PAGE_INSET: f32 = 0.02;
const GLYPH_HEIGHT: f32 = 7.99;
/// The full block of the letter sheet, whose texels are all white.
const FULL_BLOCK: u8 = 219;

/// Sheet slots of the unicode page glyphs already uploaded for the sign strip. A slot keeps its glyph until the
/// font changes, so a glyph is copied to the GPU once, when a sign that uses it is first meshed.
#[derive(Debug, Default)]
pub(crate) struct SignGlyphs {
    font: u32,
    slots: HashMap<u16, usize>,
}

impl SignGlyphs {
    fn rect(
        &mut self,
        unicode: &UnicodeFont,
        point: u16,
        upload: &mut impl FnMut(SheetRect, &Image) -> bool,
    ) -> Option<SheetRect> {
        if self.font != unicode.id() {
            self.font = unicode.id();
            self.slots.clear();
        }
        if let Some(&slot) = self.slots.get(&point) {
            return tile_glyph_rect(slot);
        }
        let slot = self.slots.len();
        if slot >= TILE_GLYPH_SLOTS {
            return None;
        }
        let rect = tile_glyph_rect(slot)?;
        let image = Image {
            width: rect.width,
            height: rect.height,
            rgba: unicode.cell(point)?.to_vec(),
        };
        if !upload(rect, &image) {
            return None;
        }
        self.slots.insert(point, slot);
        Some(rect)
    }
}

pub(crate) struct SignFont<'a, U> {
    pub unicode: Option<&'a UnicodeFont>,
    pub glyphs: &'a mut SignGlyphs,
    pub upload: &'a mut U,
}

/// A rectangle as `[x, y, width, height]`.
type Rect = [f32; 4];

impl<U: FnMut(SheetRect, &Image) -> bool> SignFont<'_, U> {
    /// The texels of a glyph and its size in sign pixels.
    fn glyph(&mut self, ascii: SheetRect, glyph: Glyph) -> Option<(Rect, [f32; 2])> {
        match glyph {
            Glyph::Sheet(code) => Some((sheet_cell(ascii, code), [8.0, 8.0])),
            Glyph::Page(point) => {
                let unicode = self.unicode?;
                let rect = self.glyphs.rect(unicode, point, self.upload)?;
                let ink = unicode.sizes().ink_width(point) as f32 - PAGE_INSET;
                let texels = [
                    rect.x as f32 + unicode.sizes().start(point) as f32,
                    rect.y as f32,
                    ink,
                    rect.height as f32 - PAGE_INSET,
                ];
                Some((texels, [ink / 2.0, GLYPH_HEIGHT]))
            }
            Glyph::Space | Glyph::Empty => None,
        }
    }
}

fn sheet_cell(ascii: SheetRect, code: u8) -> Rect {
    let cell = ascii.width as f32 / 16.0;
    [
        ascii.x as f32 + f32::from(code % 16) * cell,
        ascii.y as f32 + f32::from(code / 16) * cell,
        cell,
        cell,
    ]
}

struct Pen<'a> {
    matrix: &'a Mat4,
    light: [f32; 2],
    out: &'a mut Vec<TileVertex>,
}

impl Pen<'_> {
    fn quad(&mut self, [x, y, w, h]: Rect, slant: f32, [u, v, du, dv]: Rect, color: [f32; 3]) {
        let [r, g, b] = color.map(|c| c * SHADE);
        let corners = [
            (x + slant, y, u, v),
            (x + w + slant, y, u + du, v),
            (x + w - slant, y + h, u + du, v + dv),
            (x - slant, y + h, u, v + dv),
        ];
        for index in [0, 1, 2, 0, 2, 3] {
            let (x, y, u, v) = corners[index];
            self.out.push(TileVertex {
                position: self
                    .matrix
                    .transform_point3(Vec3::new(x, y, 0.0))
                    .to_array(),
                uv: [u / SHEET_W, v / SHEET_H],
                color: [r, g, b, 1.0],
                light: self.light,
            });
        }
    }
}

/// Draws the four lines of a sign. `matrix` takes sign pixels to the world.
pub(crate) fn draw(
    sheet: &TileSheet,
    matrix: &Mat4,
    lines: &[String; 4],
    light: [f32; 2],
    out: &mut Vec<TileVertex>,
    font: &mut SignFont<'_, impl FnMut(SheetRect, &Image) -> bool>,
) {
    let Some(ascii) = sheet.rect("font") else {
        return;
    };
    let [u, v, cell, _] = sheet_cell(ascii, FULL_BLOCK);
    let white = [u + cell / 2.0, v + cell / 2.0, 0.0, 0.0];
    let mut pen = Pen { matrix, light, out };
    for (row, line) in lines.iter().enumerate() {
        let (line, width) = fit(line, &sheet.font_widths, font.unicode);
        let mut x = -(width / 2) as f32;
        let y = (row as f32 - 2.0) * LINE_HEIGHT;
        let mut style = Style::default();
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            if c == '§' {
                if let Some(code) = chars.next() {
                    style.apply(code);
                }
                continue;
            }
            let glyph = glyph_for(c, font.unicode);
            if let Some((texels, [w, h])) = font.glyph(ascii, glyph) {
                let slant = f32::from(u8::from(style.italic));
                pen.quad([x, y, w, h], slant, texels, style.color);
                if style.bold {
                    let echo = x + bold_offset(glyph);
                    pen.quad([echo, y, w, h], slant, texels, style.color);
                }
            }
            let advance = glyph_advance(glyph, &sheet.font_widths, font.unicode, false)
                + f32::from(u8::from(style.bold));
            if style.struck {
                pen.quad([x, y + 3.0, advance, 1.0], 0.0, white, style.color);
            }
            if style.underlined {
                pen.quad(
                    [x - 1.0, y + 8.0, advance + 1.0, 1.0],
                    0.0,
                    white,
                    style.color,
                );
            }
            x += advance.trunc();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTHS: [u8; 256] = [5; 256];

    fn unicode_font(entries: &[(u16, u8)]) -> UnicodeFont {
        let mut bytes = vec![0u8; mako_assets::GLYPH_COUNT];
        for &(point, value) in entries {
            bytes[usize::from(point)] = value;
        }
        let page = Image {
            width: 256,
            height: 256,
            rgba: vec![255; 256 * 256 * 4],
        };
        let sizes = mako_assets::GlyphSizes::parse(&bytes).unwrap();
        UnicodeFont::new(sizes, move |_| Some(page.clone()))
    }

    #[test]
    fn lines_skip_codes_and_break_between_words() {
        assert_eq!(fit("ab", &WIDTHS, None), ("ab", 12));
        assert_eq!(fit("§ca§lb", &WIDTHS, None), ("§ca§lb", 13));
        assert_eq!(fit("§", &WIDTHS, None), ("§", 0));
        assert_eq!(fit("first\nsecond", &WIDTHS, None).0, "first");
        assert_eq!(fit(&"x".repeat(40), &WIDTHS, None).0.len(), 15);
        let (line, _) = fit("A line too long to fit", &WIDTHS, None);
        assert_eq!(line, "A line too long");
    }

    #[test]
    fn a_colour_ends_bold_text_only_for_drawing() {
        assert_eq!(fit("§la§cb", &WIDTHS, None).1, 14);
        assert_eq!(fit("§la§rb", &WIDTHS, None).1, 13);
    }

    #[test]
    fn page_glyphs_are_measured_in_whole_pixels() {
        let font = unicode_font(&[
            (0x0160, 0x0f),
            (0x0159, 0x07),
            (0x0416, 0x1d),
            (0x00c1, 0x0f),
        ]);
        let width = |line: &str| fit(line, &WIDTHS, Some(&font)).1;
        assert_eq!(width("Á"), 6);
        assert_eq!(width("Š"), 9);
        assert_eq!(width("ř"), 5);
        assert_eq!(width("Ж"), 9);
        assert_eq!(width("a😀b"), 12, "both halves of an emoji are empty");
        assert_eq!(fit("Š", &WIDTHS, None).1, 6, "a question mark");
        assert_eq!(
            fit(&"Š".repeat(30), &WIDTHS, Some(&font)),
            ("ŠŠŠŠŠŠŠŠŠŠ", 90)
        );
        font.set_forced(true);
        assert_eq!(fit("Á", &WIDTHS, Some(&font)).1, 9);
    }

    #[test]
    fn styles_follow_legacy_codes() {
        let mut style = Style::default();
        style.apply('c');
        assert_eq!(style.color, [1.0, 85.0 / 255.0, 85.0 / 255.0]);
        for code in ['L', 'm', 'n', 'o'] {
            style.apply(code);
        }
        assert!(style.bold && style.struck && style.underlined && style.italic);
        style.apply('a');
        assert!(!style.bold && !style.struck && !style.underlined && !style.italic);
        style.apply('z');
        assert_eq!(style.color, [1.0; 3], "an unknown code is white");
        style.apply('r');
        assert_eq!(style, Style::default());
    }
}
