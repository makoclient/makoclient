use crate::{Error, Image, Result, SKIN_SIZE, decode_png};

pub const LEGACY_SKIN_HEIGHT: u32 = 32;
pub const CAPE_WIDTH: u32 = 64;
pub const CAPE_HEIGHT: u32 = 32;
pub const MAX_TEXTURE_BYTES: usize = 256 * 1024;

struct Mirror {
    from: (u32, u32),
    to: (u32, u32),
    size: (u32, u32),
}

const fn mirror(from: (u32, u32), to: (u32, u32), size: (u32, u32)) -> Mirror {
    Mirror { from, to, size }
}

const LEGACY_LIMBS: [Mirror; 12] = [
    mirror((4, 16), (20, 48), (4, 4)),
    mirror((8, 16), (24, 48), (4, 4)),
    mirror((8, 20), (16, 52), (4, 12)),
    mirror((4, 20), (20, 52), (4, 12)),
    mirror((0, 20), (24, 52), (4, 12)),
    mirror((12, 20), (28, 52), (4, 12)),
    mirror((44, 16), (36, 48), (4, 4)),
    mirror((48, 16), (40, 48), (4, 4)),
    mirror((48, 20), (32, 52), (4, 12)),
    mirror((44, 20), (36, 52), (4, 12)),
    mirror((40, 20), (40, 52), (4, 12)),
    mirror((52, 20), (44, 52), (4, 12)),
];

/// Outer legs, jacket and sleeves, which the client hides when they have no holes.
const OUTER_PARTS: [(u32, u32, u32, u32); 5] = [
    (0, 32, 16, 48),
    (16, 32, 40, 48),
    (40, 32, 56, 48),
    (0, 48, 16, 64),
    (48, 48, 64, 64),
];

fn check_bytes(bytes: &[u8]) -> Result<()> {
    if bytes.len() > MAX_TEXTURE_BYTES {
        return Err(Error::UnsupportedImage(format!(
            "texture is {} bytes, the limit is {MAX_TEXTURE_BYTES}",
            bytes.len()
        )));
    }
    Ok(())
}

fn check_layout(image: &Image) -> Result<()> {
    if image.rgba.len() != image.width as usize * image.height as usize * 4 {
        return Err(Error::UnsupportedImage(
            "pixel data does not match the size".into(),
        ));
    }
    Ok(())
}

pub fn player_skin(bytes: &[u8]) -> Result<Image> {
    check_bytes(bytes)?;
    convert_skin(decode_png(bytes)?)
}

/// A skin with its colours and outer parts as the 1.8.9 client shows them.
pub fn player_skin_189(bytes: &[u8]) -> Result<Image> {
    check_bytes(bytes)?;
    convert_skin_189(decode_png(bytes)?)
}

pub fn convert_skin_189(mut image: Image) -> Result<Image> {
    for [r, g, b, a] in image.rgba.as_chunks_mut::<4>().0 {
        for channel in [r, g, b] {
            *channel = drawn_by_java(*channel, *a);
        }
    }
    let mut skin = convert_skin(image)?;
    for (x0, y0, x1, y1) in OUTER_PARTS {
        clear_if_opaque(&mut skin, x0, y0, x1, y1);
    }
    Ok(skin)
}

/// The client draws a skin onto an empty image first, which loses colour where the skin is see-through.
fn drawn_by_java(channel: u8, alpha: u8) -> u8 {
    let (channel, alpha) = (u32::from(channel), u32::from(alpha));
    let faded = (channel * alpha + 127) / 255;
    (faded * 255 + alpha / 2)
        .checked_div(alpha)
        .map_or(0, |back| back.min(255) as u8)
}

pub fn convert_skin(image: Image) -> Result<Image> {
    check_layout(&image)?;
    let legacy = match (image.width, image.height) {
        (SKIN_SIZE, SKIN_SIZE) => false,
        (SKIN_SIZE, LEGACY_SKIN_HEIGHT) => true,
        (w, h) => {
            return Err(Error::UnsupportedImage(format!(
                "skin is {w}x{h}, expected 64x64 or 64x32"
            )));
        }
    };
    let mut skin = Image {
        width: SKIN_SIZE,
        height: SKIN_SIZE,
        rgba: vec![0; (SKIN_SIZE * SKIN_SIZE * 4) as usize],
    };
    skin.rgba[..image.rgba.len()].copy_from_slice(&image.rgba);
    if legacy {
        for m in &LEGACY_LIMBS {
            for y in 0..m.size.1 {
                for x in 0..m.size.0 {
                    let src = pixel(&skin, m.from.0 + x, m.from.1 + y);
                    let dst = pixel(&skin, m.to.0 + m.size.0 - 1 - x, m.to.1 + y);
                    skin.rgba.copy_within(src..src + 4, dst);
                }
            }
        }
    }
    set_opaque(&mut skin, 0, 0, 32, 16);
    clear_if_opaque(&mut skin, 32, 0, 64, 32);
    set_opaque(&mut skin, 0, 16, 64, 32);
    set_opaque(&mut skin, 16, 48, 48, 64);
    Ok(skin)
}

pub fn player_cape(bytes: &[u8]) -> Result<Image> {
    check_bytes(bytes)?;
    let image = decode_png(bytes)?;
    check_layout(&image)?;
    if (image.width, image.height) != (CAPE_WIDTH, CAPE_HEIGHT) {
        return Err(Error::UnsupportedImage(format!(
            "cape is {}x{}, expected 64x32",
            image.width, image.height
        )));
    }
    Ok(image)
}

fn pixel(image: &Image, x: u32, y: u32) -> usize {
    ((y * image.width + x) * 4) as usize
}

fn alphas(image: &mut Image, x0: u32, y0: u32, x1: u32, y1: u32) -> impl Iterator<Item = &mut u8> {
    let width = image.width;
    image
        .rgba
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
        .filter(move |(i, _)| {
            let (x, y) = (*i as u32 % width, *i as u32 / width);
            (x0..x1).contains(&x) && (y0..y1).contains(&y)
        })
        .map(|(_, p)| &mut p[3])
}

fn set_opaque(image: &mut Image, x0: u32, y0: u32, x1: u32, y1: u32) {
    for alpha in alphas(image, x0, y0, x1, y1) {
        *alpha = 255;
    }
}

fn clear_if_opaque(image: &mut Image, x0: u32, y0: u32, x1: u32, y1: u32) {
    if alphas(image, x0, y0, x1, y1).any(|a| *a < 128) {
        return;
    }
    for alpha in alphas(image, x0, y0, x1, y1) {
        *alpha = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode_png;

    fn image(width: u32, height: u32, fill: impl Fn(u32, u32) -> [u8; 4]) -> Image {
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&fill(x, y));
            }
        }
        Image {
            width,
            height,
            rgba,
        }
    }

    fn at(image: &Image, x: u32, y: u32) -> [u8; 4] {
        let i = pixel(image, x, y);
        image.rgba[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn the_old_client_hides_outer_parts_without_holes() {
        let solid = convert_skin_189(image(64, 64, |_, _| [9, 9, 9, 255])).unwrap();
        for (x, y) in [(40, 5), (0, 32), (20, 40), (50, 40), (3, 60), (60, 60)] {
            assert_eq!(at(&solid, x, y)[3], 0, "{x} {y}");
        }
        assert_eq!(at(&solid, 20, 20), [9, 9, 9, 255]);
        let holed = convert_skin_189(image(64, 64, |x, y| [9, 9, 9, ((x + y) % 2 * 255) as u8]));
        let holed = holed.unwrap();
        assert_eq!(at(&holed, 21, 40), [9, 9, 9, 255]);
        assert_eq!(at(&holed, 20, 20), [0, 0, 0, 255]);
    }

    #[test]
    fn legacy_skins_get_mirrored_left_limbs() {
        let legacy = image(64, 32, |x, y| [x as u8, y as u8, 7, 255]);
        let skin = player_skin(&encode_png(&legacy).unwrap()).unwrap();
        assert_eq!((skin.width, skin.height), (64, 64));
        assert_eq!(at(&skin, 5, 20), [5, 20, 7, 255]);
        assert_eq!(at(&skin, 23, 48), [4, 16, 7, 255]);
        assert_eq!(at(&skin, 20, 48), [7, 16, 7, 255]);
        assert_eq!(at(&skin, 19, 52), [8, 20, 7, 255]);
        assert_eq!(at(&skin, 16, 63), [11, 31, 7, 255]);
        assert_eq!(at(&skin, 31, 52), [12, 20, 7, 255]);
        assert_eq!(at(&skin, 39, 48), [44, 16, 7, 255]);
        assert_eq!(at(&skin, 35, 60), [48, 28, 7, 255]);
        assert_eq!(at(&skin, 47, 52), [52, 20, 7, 255]);
        assert_eq!(at(&skin, 0, 48)[3], 0, "left pants layer stays empty");
        assert_eq!(at(&skin, 40, 0)[3], 0, "a fully opaque hat is cleared");
    }

    #[test]
    fn base_layers_become_opaque_and_hats_with_holes_stay() {
        let modern = image(64, 64, |x, y| {
            let alpha = if x == 40 && y == 8 { 0 } else { 10 };
            [1, 2, 3, alpha]
        });
        let skin = convert_skin(modern).unwrap();
        assert_eq!(at(&skin, 8, 8)[3], 255);
        assert_eq!(at(&skin, 20, 20)[3], 255);
        assert_eq!(at(&skin, 20, 52)[3], 255);
        assert_eq!(at(&skin, 41, 8)[3], 10, "hat keeps its pixels");
        assert_eq!(at(&skin, 20, 36)[3], 10, "jacket keeps its alpha");
        assert_eq!(at(&skin, 4, 52)[3], 10, "left pants keep their alpha");
    }

    #[test]
    fn wrong_sizes_are_rejected() {
        for (w, h) in [(32, 32), (128, 128), (64, 48), (64, 16)] {
            assert!(convert_skin(image(w, h, |_, _| [0; 4])).is_err(), "{w}x{h}");
        }
        let broken = Image {
            width: 64,
            height: 64,
            rgba: vec![0; 12],
        };
        assert!(convert_skin(broken).is_err());
        assert!(player_skin(&vec![0; MAX_TEXTURE_BYTES + 1]).is_err());
        assert!(player_skin(b"not a png").is_err());
    }

    #[test]
    fn capes_must_be_64_by_32() {
        let cape = image(64, 32, |_, _| [9, 9, 9, 255]);
        assert_eq!(player_cape(&encode_png(&cape).unwrap()).unwrap(), cape);
        let wrong = image(64, 64, |_, _| [9, 9, 9, 255]);
        assert!(player_cape(&encode_png(&wrong).unwrap()).is_err());
    }
}
