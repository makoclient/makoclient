//! The styles of a line on a 1.8.9 sign and how much of it fits.

use mako_assets::{Glyph, UnicodeFont, glyph_advance, glyph_for};

const MAX_WIDTH: i32 = 90;
const COLORS: [u32; 16] = [
    0x000000, 0x0000aa, 0x00aa00, 0x00aaaa, 0xaa0000, 0xaa00aa, 0xffaa00, 0xaaaaaa, 0x555555,
    0x5555ff, 0x55ff55, 0x55ffff, 0xff5555, 0xff55ff, 0xffff55, 0xffffff,
];
const WHITE: u32 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Style {
    pub color: [f32; 3],
    pub bold: bool,
    pub italic: bool,
    pub underlined: bool,
    pub struck: bool,
}

impl Style {
    pub fn apply(&mut self, code: char) {
        match code.to_ascii_lowercase() {
            'k' => {}
            'l' => self.bold = true,
            'm' => self.struck = true,
            'n' => self.underlined = true,
            'o' => self.italic = true,
            'r' => *self = Self::default(),
            code => {
                let rgb = COLORS[code.to_digit(16).unwrap_or(WHITE) as usize];
                *self = Self {
                    color: [16, 8, 0].map(|shift| (rgb >> shift & 255) as f32 / 255.0),
                    ..Self::default()
                };
            }
        }
    }
}

/// Width the real client measures, which is not always how far it moves on after drawing the letter.
pub(crate) fn measured(glyph: Glyph, widths: &[u8; 256], unicode: Option<&UnicodeFont>) -> i32 {
    if let (Glyph::Page(point), Some(unicode)) = (glyph, unicode) {
        let ink = unicode.sizes().ink_width(point) as i32;
        let end = unicode.sizes().start(point) as i32 + ink;
        return if end > 8 { 9 } else { ink / 2 + 1 };
    }
    glyph_advance(glyph, widths, unicode, false) as i32
}

/// Width of `line` and the byte where it gets wider than `limit`.
pub(crate) fn measure(
    line: &str,
    widths: &[u8; 256],
    unicode: Option<&UnicodeFont>,
    limit: i32,
) -> (i32, usize) {
    let (mut width, mut bold) = (0, false);
    let mut chars = line.char_indices();
    while let Some((index, c)) = chars.next() {
        if c == '§' {
            match chars.next().map(|(_, code)| code) {
                Some('l' | 'L') => bold = true,
                Some('r' | 'R') => bold = false,
                _ => {}
            }
            continue;
        }
        let advance = measured(glyph_for(c, unicode), widths, unicode);
        let next = width + advance + i32::from(bold && advance > 0);
        if next > limit {
            return (width, index);
        }
        width = next;
    }
    (width, line.len())
}

/// The part of `line` that the board shows, cut between words where possible, and its width.
pub(crate) fn fit<'a>(
    line: &'a str,
    widths: &[u8; 256],
    unicode: Option<&UnicodeFont>,
) -> (&'a str, i32) {
    let line = line.split('\n').next().unwrap_or_default();
    let (width, end) = measure(line, widths, unicode, MAX_WIDTH);
    if end == line.len() {
        return (line, width);
    }
    let words = line[..end].rfind(' ').map(|space| &line[..space]);
    [words, Some(&line[..end])]
        .into_iter()
        .flatten()
        .map(|part| (part, measure(part, widths, unicode, MAX_WIDTH).0))
        .find(|(_, width)| *width > 0)
        .unwrap_or(("", 0))
}
