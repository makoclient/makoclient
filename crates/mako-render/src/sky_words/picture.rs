use crate::mc_font::{self, GlyphInfo};
use crate::ui::SEMIBOLD_TTF;

pub(super) const WIDTH: usize = 1024;
pub(super) const HEIGHT: usize = 288;
/// All lengths of the words are in em, the size of the font. Around them is clear room for the glow.
pub(super) const MARGIN: f32 = 1.0;
/// From one row to the next.
pub(super) const ROW: f32 = 1.3;
/// How high a capital letter is.
pub(super) const CAP: f32 = 0.7;
/// How far from the edge of a letter the distance to it is kept.
const REACH: f32 = 0.25;
const MOST_TEXELS: f32 = 64.0;
/// A wider text is written in two rows.
const WIDEST_ROW: f32 = 11.5;
const SPACING: f32 = 0.01;
/// A pixel of the game's font, whose capitals are seven high.
const PIXEL: f32 = 0.1;
/// The glow is a narrow one and a wide one together.
const GLOWS: [(f32, f32); 2] = [(0.11, 0.55), (0.34, 0.45)];
const FAR: f32 = 1e10;

/// A line of text for the sky, one or two rows, drawn once on any thread.
pub struct WordsPicture {
    /// The distance to the edge of a letter, half inside and half outside, and the glow.
    pub(super) texels: Vec<[u8; 2]>,
    pub(super) rows: usize,
    /// Of the widest row.
    pub(super) wide: f32,
    /// Texels per em.
    pub(super) em: f32,
}

/// The smooth letters of the client's own screens.
pub struct SmoothFont(fontdue::Font);

impl SmoothFont {
    pub fn load() -> Option<Self> {
        let settings = fontdue::FontSettings {
            load_substitutions: false,
            ..fontdue::FontSettings::default()
        };
        fontdue::Font::from_bytes(SEMIBOLD_TTF, settings)
            .ok()
            .map(Self)
    }

    fn has(&self, text: &str) -> bool {
        text.chars().all(|c| self.0.has_glyph(c))
    }

    /// Calls `each` with every letter and where it starts. Returns where the text ends.
    fn walk(&self, text: &str, mut each: impl FnMut(char, f32)) -> f32 {
        let mut pen = 0.0;
        let mut before = None;
        for c in text.chars() {
            if let Some(before) = before {
                pen += self.0.horizontal_kern(before, c, 1.0).unwrap_or(0.0) + SPACING;
            }
            each(c, pen);
            pen += self.0.metrics(c, 1.0).advance_width;
            before = Some(c);
        }
        pen
    }
}

impl WordsPicture {
    /// In smooth letters, or `None` when the font does not have all of them.
    pub fn smooth(text: &str, font: &SmoothFont) -> Option<Self> {
        if !font.has(text) {
            return None;
        }
        let page = Page::new(text, |text| font.walk(text, |_, _| {}), |em| em);
        Some(page.write(|canvas, text, [x, y], em| {
            font.walk(text, |c, pen| {
                let (size, alpha) = font.0.rasterize(c, em);
                let left = (x + pen * em).round() as i32 + size.xmin;
                let top = y.round() as i32 - size.ymin - size.height as i32;
                canvas.stamp([left, top], size.width, &alpha);
            });
        }))
    }

    /// In the letters of the game's font.
    pub fn pixels(text: &str, letter: impl Fn(char) -> GlyphInfo) -> Self {
        let width = |text: &str| {
            let advance: f32 = text.chars().map(|c| letter(c).advance).sum();
            (advance - 1.0).max(0.0) * PIXEL
        };
        let whole_pixels = |em: f32| (em * PIXEL).floor().max(1.0) / PIXEL;
        Page::new(text, width, whole_pixels).write(|canvas, text, [x, y], em| {
            let side = em * PIXEL;
            let top = y - mc_font::BASELINE * side;
            let mut pen = x;
            for c in text.chars() {
                let letter = letter(c);
                if let Some(ink) = &letter.ink {
                    let (w, h) = (ink.bitmap.w.max(1), ink.bitmap.h.max(1));
                    let step = [ink.width * side / w as f32, ink.height * side / h as f32];
                    for texel in 0..(w * h) as usize {
                        let alpha = ink.bitmap.pixels.rgba(texel)[3];
                        if alpha > 0 {
                            let (column, row) = (texel as u32 % w, texel as u32 / w);
                            let left = pen + column as f32 * step[0];
                            let top = top + ink.top * side + row as f32 * step[1];
                            let right = [left + step[0], top + step[1]];
                            canvas.fill([left, top], right, f32::from(alpha) / 255.0);
                        }
                    }
                }
                pen += letter.advance * side;
            }
        })
    }

    /// From the middle to the upper edge of the capitals of the first row.
    pub(super) fn half_height(&self) -> f32 {
        half_height(self.rows)
    }
}

fn half_height(rows: usize) -> f32 {
    (CAP + ROW * (rows.max(1) - 1) as f32) / 2.0
}

/// The rows of a text with their widths, and the size they are drawn at.
struct Page<'a> {
    rows: Vec<(&'a str, f32)>,
    wide: f32,
    em: f32,
}

impl<'a> Page<'a> {
    fn new(text: &'a str, width: impl Fn(&str) -> f32, whole: impl Fn(f32) -> f32) -> Self {
        let rows = rows(text, width);
        let wide = rows.iter().fold(0.0f32, |wide, row| wide.max(row.1));
        Self {
            em: whole(MOST_TEXELS.min(WIDTH as f32 / (wide + 2.0 * MARGIN))),
            rows,
            wide,
        }
    }

    /// `draw` gets a row, the left end of its baseline and the size.
    fn write(self, mut draw: impl FnMut(&mut Canvas, &str, [f32; 2], f32)) -> WordsPicture {
        let mut canvas = Canvas(vec![0.0; WIDTH * HEIGHT]);
        let first = HEIGHT as f32 / 2.0 + (CAP - half_height(self.rows.len())) * self.em;
        for (index, (text, width)) in self.rows.iter().enumerate() {
            let left = (WIDTH as f32 - width * self.em) / 2.0;
            let baseline = first + index as f32 * ROW * self.em;
            draw(&mut canvas, text, [left, baseline], self.em);
        }
        WordsPicture {
            texels: canvas.texels(self.em),
            rows: self.rows.len(),
            wide: self.wide,
            em: self.em,
        }
    }
}

/// The text in one row, or cut into two of about the same width.
fn rows(text: &str, width: impl Fn(&str) -> f32) -> Vec<(&str, f32)> {
    let whole = width(text);
    if whole <= WIDEST_ROW {
        return vec![(text, whole)];
    }
    let cuts = text.char_indices().filter_map(|(at, c)| {
        let next = at + c.len_utf8();
        let first = match c {
            ' ' => &text[..at],
            // Chinese and Japanese have no spaces to cut at.
            '\u{2e80}'.. => &text[..next],
            _ => return None,
        };
        let second = &text[next..];
        Some([(first, width(first)), (second, width(second))])
    });
    let wider = |rows: &[(&str, f32); 2]| rows[0].1.max(rows[1].1);
    cuts.min_by(|a, b| wider(a).total_cmp(&wider(b)))
        .map_or_else(|| vec![(text, whole)], |rows| rows.to_vec())
}

/// How much of each texel the letters cover.
struct Canvas(Vec<f32>);

impl Canvas {
    fn stamp(&mut self, [left, top]: [i32; 2], width: usize, alpha: &[u8]) {
        for (y, row) in (top..).zip(alpha.chunks(width.max(1))) {
            for (x, alpha) in (left..).zip(row) {
                if let Some(texel) = self.at(x, y) {
                    *texel = texel.max(f32::from(*alpha) / 255.0);
                }
            }
        }
    }

    fn fill(&mut self, from: [f32; 2], to: [f32; 2], alpha: f32) {
        let covered = |at: i32, from: f32, to: f32| to.min(at as f32 + 1.0) - from.max(at as f32);
        for y in from[1].floor() as i32..to[1].ceil() as i32 {
            for x in from[0].floor() as i32..to[0].ceil() as i32 {
                if let Some(texel) = self.at(x, y) {
                    let part = covered(x, from[0], to[0]) * covered(y, from[1], to[1]);
                    *texel = (*texel + part * alpha).min(1.0);
                }
            }
        }
    }

    fn at(&mut self, x: i32, y: i32) -> Option<&mut f32> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        (x < WIDTH && y < HEIGHT).then(|| &mut self.0[y * WIDTH + x])
    }

    fn texels(&self, em: f32) -> Vec<[u8; 2]> {
        let outside = distances(&self.0, |cover| 0.5 - cover);
        let inside = distances(&self.0, |cover| cover - 0.5);
        let mut glow = vec![0.0; self.0.len()];
        for (sigma, share) in GLOWS {
            for (glow, blurred) in glow.iter_mut().zip(blurred(&self.0, sigma * em)) {
                *glow += share * blurred;
            }
        }
        let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        let edge = outside.iter().zip(&inside);
        edge.zip(&glow)
            .map(|((outside, inside), glow)| {
                let depth = (inside - outside) / (em * REACH);
                [byte(0.5 + 0.5 * depth), byte(*glow)]
            })
            .collect()
    }
}

/// How far every texel is from where `beyond` is no longer positive. On the edge itself, where a letter covers a
/// part of a texel, that part says how far away the edge is.
fn distances(cover: &[f32], beyond: impl Fn(f32) -> f32) -> Vec<f32> {
    let start = |&cover: &f32| match beyond(cover) {
        gap if gap >= 0.5 => FAR,
        gap => gap.max(0.0).powi(2),
    };
    let mut squares: Vec<f32> = cover.iter().map(start).collect();
    let mut curves = Curves::default();
    each_line(&mut squares, |line| curves.lowest(line));
    squares.iter().map(|square| square.sqrt()).collect()
}

/// Every column and then every row of a picture.
fn each_line(picture: &mut [f32], mut change: impl FnMut(&mut [f32])) {
    let mut column = [0.0; HEIGHT];
    for x in 0..WIDTH {
        for (to, from) in column.iter_mut().zip(picture[x..].iter().step_by(WIDTH)) {
            *to = *from;
        }
        change(&mut column);
        for (to, from) in picture[x..].iter_mut().step_by(WIDTH).zip(&column) {
            *to = *from;
        }
    }
    for row in picture.as_chunks_mut::<WIDTH>().0 {
        change(row);
    }
}

/// The parabolas that are the lowest somewhere on a line, from left to right, and where each begins.
#[derive(Default)]
struct Curves(Vec<(usize, f32, f32)>);

impl Curves {
    /// Gives every place the lowest sum of another place's value and the square of the way there
    /// (Felzenszwalb and Huttenlocher, "Distance Transforms of Sampled Functions").
    fn lowest(&mut self, line: &mut [f32]) {
        self.0.clear();
        for (at, &value) in line.iter().enumerate() {
            let crossing = |&(other, height, _): &(usize, f32, f32)| {
                let (a, b) = (other as f32, at as f32);
                (value + b * b - height - a * a) / (2.0 * (b - a))
            };
            while self.0.last().is_some_and(|last| crossing(last) <= last.2) {
                self.0.pop();
            }
            let begins = self.0.last().map_or(f32::NEG_INFINITY, crossing);
            self.0.push((at, value, begins));
        }
        let mut curves = self.0.iter().copied().peekable();
        let Some(mut curve) = curves.next() else {
            return;
        };
        for (at, value) in line.iter_mut().enumerate() {
            while let Some(next) = curves.next_if(|next| next.2 < at as f32) {
                curve = next;
            }
            *value = curve.1 + (at as f32 - curve.0 as f32).powi(2);
        }
    }
}

/// Three box blurs are close to a Gaussian one.
fn blurred(picture: &[f32], sigma: f32) -> Vec<f32> {
    let radius = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round() as usize;
    let mut picture = picture.to_vec();
    let mut before = Vec::with_capacity(WIDTH);
    each_line(&mut picture, |line| {
        for _ in 0..3 {
            before.clear();
            before.extend_from_slice(line);
            let mut sum: f32 = before.iter().take(radius).sum();
            for (at, value) in line.iter_mut().enumerate() {
                sum += before.get(at + radius).copied().unwrap_or(0.0);
                *value = sum / (2 * radius + 1) as f32;
                if at >= radius {
                    sum -= before[at - radius];
                }
            }
        }
    });
    picture
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mc_font::{Bitmap, Ink, Pixels};

    fn texel(picture: &WordsPicture, x: f32, y: f32) -> [f32; 2] {
        let column = (WIDTH as f32 / 2.0 + x * picture.em) as usize;
        let row = (HEIGHT as f32 / 2.0 - y * picture.em) as usize;
        picture.texels[row * WIDTH + column].map(|byte| f32::from(byte) / 255.0)
    }

    /// Letters as the game's font has them: a full block seven pixels high and five wide.
    fn block(c: char) -> GlyphInfo {
        let ink = (c != ' ').then(|| Ink {
            width: 5.0,
            height: 7.0,
            top: 0.0,
            bitmap: Bitmap {
                w: 5,
                h: 7,
                pixels: Pixels::Alpha(vec![255; 35]),
            },
        });
        GlyphInfo {
            advance: 6.0,
            bold: 1.0,
            ink,
            object: false,
        }
    }

    #[test]
    fn a_long_text_is_cut_into_two_rows_of_about_the_same_width() {
        let width = |text: &str| text.chars().count() as f32;
        assert_eq!(rows("one row", width), [("one row", 7.0)]);
        assert_eq!(
            rows("two rows of some words", width),
            [("two rows of", 11.0), ("some words", 10.0)]
        );
        assert_eq!(rows("oneverylongword", width), [("oneverylongword", 15.0)]);
        let signs = "一二三四五六七八九十一二三四";
        assert_eq!(rows(signs, width).len(), 2);
        assert!(rows(signs, width).iter().all(|row| row.1 == 7.0));
        assert_eq!(rows("", width), [("", 0.0)]);
    }

    #[test]
    fn distances_are_measured_to_the_edge() {
        let mut cover = vec![0.0; WIDTH * HEIGHT];
        for y in 100..110 {
            cover[y * WIDTH + 200..y * WIDTH + 260].fill(1.0);
            cover[y * WIDTH + 260] = 0.25;
        }
        let outside = distances(&cover, |cover| 0.5 - cover);
        let inside = distances(&cover, |cover| cover - 0.5);
        let at = |picture: &[f32], x: usize, y: usize| picture[y * WIDTH + x];
        assert_eq!(at(&outside, 230, 105), 0.0);
        assert!((at(&inside, 230, 104) - 5.0).abs() < 1e-3);
        assert!((at(&outside, 230, 90) - 10.0).abs() < 1e-3);
        assert!((at(&outside, 196, 97) - 5.0).abs() < 1e-3);
        assert!((at(&outside, 260, 105) - 0.25).abs() < 1e-3);
        assert!((at(&outside, 270, 105) - 10.0).abs() < 0.5);
        assert_eq!(at(&inside, 0, 0), 0.0);
    }

    #[test]
    fn a_blur_keeps_the_light_and_spreads_it() {
        let mut picture = vec![0.0; WIDTH * HEIGHT];
        picture[140 * WIDTH + 500] = 1.0;
        let wide = blurred(&picture, 6.48);
        assert!((wide.iter().sum::<f32>() - 1.0).abs() < 1e-3);
        let middle = wide[140 * WIDTH + 500];
        let gauss = 1.0 / (std::f32::consts::TAU * 42.0);
        assert!((middle / gauss - 1.0).abs() < 0.2, "{middle} {gauss}");
        for (x, y) in [(493, 140), (507, 140), (500, 133), (500, 147)] {
            let side = wide[y * WIDTH + x] / middle;
            assert!((0.5..0.7).contains(&side), "{x} {y}: {side}");
        }
    }

    #[test]
    fn smooth_words_stand_in_the_middle() {
        let font = SmoothFont::load().unwrap();
        let words = WordsPicture::smooth("HHH", &font).unwrap();
        assert_eq!((words.rows, words.em), (1, 64.0));
        assert!((1.5..3.0).contains(&words.wide), "{}", words.wide);
        let [edge, glow] = texel(&words, 0.0, 0.0);
        assert!(edge > 0.55 && glow > 0.35, "{edge} {glow}");
        let beside = texel(&words, words.wide / 2.0 + 0.2, 0.0);
        assert!(beside[0] < 0.2 && beside[1] > 0.02, "{beside:?}");
        assert_eq!(texel(&words, words.wide / 2.0 + 3.0, 1.9), [0.0, 0.0]);
        let long = "These words need more than one row";
        let long = WordsPicture::smooth(long, &font).unwrap();
        assert_eq!(long.rows, 2);
        assert!((long.half_height() - 1.0).abs() < 1e-5);
        assert!(long.wide < 11.5);
        let high = long.texels[..WIDTH].iter().all(|texel| texel[1] < 2);
        assert!(high, "the glow reaches the edge of the picture");
    }

    #[test]
    fn letters_stay_in_the_row_the_shader_gives_them() {
        const BELOW: f32 = 0.295;
        let shader = include_str!("../sky_words.wgsl");
        let measures = [
            ("ROW", ROW),
            ("CAP", CAP),
            ("REACH", REACH),
            ("BELOW", BELOW),
        ];
        for (name, value) in measures {
            let same = shader.contains(&format!("const {name}: f32 = {value};"));
            assert!(same, "{name}");
        }
        let font = SmoothFont::load().unwrap();
        for c in "gjpqyçýğşșţțąęQ()ÁČĎÉĚÍŇÓŘŠŤÚŮÝŽÄÖÜÅŐŰŚŹŻİ".chars()
        {
            assert!(font.0.has_glyph(c), "{c}");
            let bounds = font.0.metrics(c, 1.0).bounds;
            let (low, high) = (bounds.ymin, bounds.ymin + bounds.height);
            assert!(
                low > CAP + BELOW - ROW && high < CAP + BELOW,
                "{c}: {low} {high}"
            );
        }
    }

    #[test]
    fn a_letter_the_smooth_font_lacks_sends_the_line_to_the_games_font() {
        let font = SmoothFont::load().unwrap();
        assert!(WordsPicture::smooth("žluťoučký kůň", &font).is_some());
        assert!(WordsPicture::smooth("これは", &font).is_none());
    }

    #[test]
    fn letters_of_the_game_are_drawn_pixel_by_pixel() {
        let words = WordsPicture::pixels("a b", block);
        assert_eq!((words.rows, words.em), (1, 60.0));
        assert!((words.wide - 1.7).abs() < 1e-5, "{}", words.wide);
        assert!(texel(&words, -0.6, 0.0)[0] > 0.9);
        assert!(texel(&words, 0.0, 0.0)[0] < 0.1);
        assert!(texel(&words, 0.6, 0.3)[0] > 0.5);
        assert!(texel(&words, 0.6, 0.4)[0] < 0.5);
        let endless = "b".repeat(300);
        let words = WordsPicture::pixels(&endless, block);
        assert_eq!((words.rows, words.em), (1, 10.0));
        assert_eq!(words.texels.len(), WIDTH * HEIGHT);
    }

    #[test]
    fn nothing_to_write_is_a_clear_picture() {
        let words = WordsPicture::pixels("", block);
        assert_eq!((words.rows, words.wide), (1, 0.0));
        assert!(words.texels.iter().all(|texel| *texel == [0, 0]));
    }
}
