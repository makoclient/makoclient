use std::io::Cursor;

use image::imageops::{self, FilterType};
use image::{ImageReader, Limits, RgbaImage};

pub(crate) const MAX_BYTES: usize = 4 * 1024 * 1024;
pub const COVER_SIDE: u32 = 128;
const MAX_SIDE: u32 = 4096;
const MAX_DECODED: u64 = 96 * 1024 * 1024;

const HUES: usize = 12;
const NO_COLOR: u32 = 0xd8dee9;
/// The least a picture needs of a colour, so that a few stray pixels do not count.
const LEAST_COLOR: f32 = 0.008;
const WHITE_IN_ACCENT: f32 = 0.18;

/// The picture of a song, [`COVER_SIDE`] pixels wide and high.
#[derive(Debug, Clone, PartialEq)]
pub struct Cover {
    pub rgba: Vec<u8>,
    /// Its strongest colour, bright enough for thin lines on a dark ground.
    pub accent: u32,
}

impl Cover {
    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_BYTES {
            return None;
        }
        let mut reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        let mut limits = Limits::no_limits();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(MAX_DECODED);
        reader.limits(limits);
        Some(Self::from_picture(&reader.decode().ok()?.into_rgba8()))
    }

    fn from_picture(picture: &RgbaImage) -> Self {
        let (w, h) = picture.dimensions();
        let side = w.min(h);
        let middle = imageops::crop_imm(picture, (w - side) / 2, (h - side) / 2, side, side);
        let small = imageops::resize(&*middle, COVER_SIDE, COVER_SIDE, FilterType::Triangle);
        let rgba = small.into_raw();
        Self {
            accent: accent(&rgba),
            rgba,
        }
    }
}

fn accent(rgba: &[u8]) -> u32 {
    let mut hues = [[0.0f32; 4]; HUES];
    let pixels = rgba.as_chunks::<4>().0;
    for &[r, g, b, a] in pixels {
        let [r, g, b] = [r, g, b].map(|channel| f32::from(channel) / 255.0);
        let high = r.max(g).max(b);
        let chroma = high - r.min(g).min(b);
        if a < 128 || chroma < 0.08 {
            continue;
        }
        let sector = if high == r {
            (g - b) / chroma
        } else if high == g {
            (b - r) / chroma + 2.0
        } else {
            (r - g) / chroma + 4.0
        };
        let hue = (sector.rem_euclid(6.0) * 2.0) as usize % HUES;
        let weight = chroma * chroma * high;
        for (sum, value) in hues[hue]
            .iter_mut()
            .zip([weight, r * weight, g * weight, b * weight])
        {
            *sum += value;
        }
    }
    let strongest = hues.iter().max_by(|a, b| a[0].total_cmp(&b[0]));
    match strongest {
        Some(&[weight, r, g, b]) if weight > LEAST_COLOR * pixels.len() as f32 => {
            bright([r, g, b].map(|sum| sum / weight))
        }
        _ => NO_COLOR,
    }
}

fn bright(color: [f32; 3]) -> u32 {
    let high = color.iter().copied().fold(f32::MIN_POSITIVE, f32::max);
    color.iter().fold(0, |packed, channel| {
        let lit = channel / high;
        let lit = lit + (1.0 - lit) * WHITE_IN_ACCENT;
        (packed << 8) | (lit * 255.0).round() as u32
    })
}

#[cfg(test)]
mod tests {
    use image::{ImageFormat, Rgba};

    use super::*;

    fn png(picture: &RgbaImage) -> Vec<u8> {
        let mut bytes = Vec::new();
        picture
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn a_wide_picture_keeps_its_middle() {
        let picture = RgbaImage::from_fn(600, 200, |x, _| {
            if (200..400).contains(&x) {
                Rgba([200, 20, 20, 255])
            } else {
                Rgba([20, 20, 200, 255])
            }
        });
        let cover = Cover::decode(&png(&picture)).unwrap();
        assert_eq!(cover.rgba.len(), (COVER_SIDE * COVER_SIDE * 4) as usize);
        let middle = ((COVER_SIDE / 2 * COVER_SIDE + COVER_SIDE / 2) * 4) as usize;
        assert_eq!(cover.rgba[middle..middle + 4], [200, 20, 20, 255]);
        let [_, r, g, b] = cover.accent.to_be_bytes();
        assert!(r == 255 && g < 90 && b < 90, "{:06x}", cover.accent);
    }

    #[test]
    fn small_and_narrow_pictures_work_too() {
        for (w, h) in [(1, 1), (1, 300), (300, 1), (64, 64)] {
            let picture = RgbaImage::from_pixel(w, h, Rgba([10, 200, 90, 255]));
            let cover = Cover::decode(&png(&picture)).unwrap();
            assert_eq!(cover.rgba[..4], [10, 200, 90, 255], "{w}x{h}");
        }
    }

    #[test]
    fn a_grey_picture_has_a_quiet_accent() {
        let picture = RgbaImage::from_fn(64, 64, |x, _| {
            let level = (x * 4) as u8;
            Rgba([level, level, level, 255])
        });
        assert_eq!(Cover::decode(&png(&picture)).unwrap().accent, NO_COLOR);
    }

    #[test]
    fn a_dark_colour_gets_bright() {
        let picture = RgbaImage::from_pixel(64, 64, Rgba([12, 30, 90, 255]));
        let [_, r, g, b] = Cover::decode(&png(&picture)).unwrap().accent.to_be_bytes();
        assert_eq!(b, 255);
        assert!(r < g && g < b);
    }

    #[test]
    fn broken_and_huge_files_are_no_cover() {
        let good = png(&RgbaImage::from_pixel(64, 64, Rgba([1, 2, 3, 255])));
        assert_eq!(Cover::decode(&[]), None);
        assert_eq!(Cover::decode(&good[..good.len() / 2]), None);
        assert_eq!(Cover::decode(b"GIF89a"), None);
        assert_eq!(Cover::decode(&vec![0; MAX_BYTES + 1]), None);
        let wide = png(&RgbaImage::from_pixel(
            MAX_SIDE + 1,
            1,
            Rgba([1, 2, 3, 255]),
        ));
        assert_eq!(Cover::decode(&wide), None);
    }
}
