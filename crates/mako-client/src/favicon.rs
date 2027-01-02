use std::io::Cursor;

use base64::Engine;
use mako_assets::Image;

const PREFIX: &str = "data:image/png;base64,";
const MAX_BASE64: usize = 64 * 1024;
pub const SIZE: u32 = 64;

pub fn decode(data_url: &str) -> Option<Image> {
    let payload = data_url.strip_prefix(PREFIX)?;
    if payload.len() > MAX_BASE64 {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload)
        .ok()?;
    let mut decoder = png::Decoder::new(Cursor::new(&bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.width != SIZE || info.height != SIZE {
        return None;
    }
    drop(reader);
    mako_assets::decode_png_limited(&bytes, mako_assets::MAX_IMAGE_SIZE).ok()
}

pub fn resize(image: &Image) -> Image {
    if image.width == SIZE && image.height == SIZE {
        return image.clone();
    }
    let mut rgba = vec![0; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let x0 = x * image.width / SIZE;
            let x1 = ((x + 1) * image.width / SIZE).max(x0 + 1);
            let y0 = y * image.height / SIZE;
            let y1 = ((y + 1) * image.height / SIZE).max(y0 + 1);
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let src = ((sy * image.width + sx) * 4) as usize;
                    for (channel, value) in sum.iter_mut().enumerate() {
                        *value += u32::from(image.rgba[src + channel]);
                    }
                }
            }
            let count = (x1 - x0) * (y1 - y0);
            let dst = ((y * SIZE + x) * 4) as usize;
            for (channel, value) in sum.iter().enumerate() {
                rgba[dst + channel] = (value / count) as u8;
            }
        }
    }
    Image {
        width: SIZE,
        height: SIZE,
        rgba,
    }
}

pub fn data_url(image: &Image) -> Option<String> {
    let bytes = mako_assets::encode_png(image).ok()?;
    Some(format!(
        "{PREFIX}{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon(size: u32) -> Image {
        let mut rgba = Vec::new();
        for y in 0..size {
            for x in 0..size {
                rgba.extend_from_slice(&[
                    (x * 4) as u8,
                    (y * 4) as u8,
                    0x80,
                    if (x + y) % 2 == 0 { 255 } else { 0 },
                ]);
            }
        }
        Image {
            width: size,
            height: size,
            rgba,
        }
    }

    #[test]
    fn a_png_data_url_round_trips() {
        let url = data_url(&icon(SIZE)).unwrap();
        assert!(url.starts_with(PREFIX));
        let image = decode(&url).unwrap();
        assert_eq!((image.width, image.height), (SIZE, SIZE));
        assert_eq!(image.rgba, icon(SIZE).rgba);
    }

    #[test]
    fn only_the_vanilla_prefix_is_accepted() {
        let url = data_url(&icon(SIZE)).unwrap();
        let payload = url.strip_prefix(PREFIX).unwrap();
        assert!(decode(payload).is_none());
        assert!(decode(&url.replace("image/png", "image/jpeg")).is_none());
        assert!(decode(&url.replace("base64,", "")).is_none());
        assert!(decode("").is_none());
        assert!(decode(PREFIX).is_none());
    }

    #[test]
    fn broken_base64_and_broken_png_are_rejected() {
        assert!(decode(&format!("{PREFIX}!!!!not base64!!!!")).is_none());
        assert!(decode(&format!("{PREFIX}AAAAAAAA")).is_none());
        let url = data_url(&icon(SIZE)).unwrap();
        let mut broken = url.clone();
        broken.truncate(broken.len() - 8);
        assert!(decode(&broken).is_none());
    }

    #[test]
    fn only_64x64_icons_are_accepted() {
        for size in [1u32, 32, 63, 65, 128] {
            let url = data_url(&icon(size)).unwrap();
            assert!(decode(&url).is_none(), "size {size} should be rejected");
        }
    }

    #[test]
    fn oversize_payloads_are_rejected_before_decoding() {
        let mut url = String::from(PREFIX);
        url.push_str(&"A".repeat(MAX_BASE64 + 1));
        assert!(decode(&url).is_none());
        let mut url = String::from(PREFIX);
        url.push_str(&"A".repeat(MAX_BASE64));
        assert!(decode(&url).is_none());
    }

    #[test]
    fn a_large_icon_is_rejected() {
        let url = data_url(&icon(1024)).unwrap();
        assert!(decode(&url).is_none());
    }

    #[test]
    fn the_jar_picture_is_box_filtered_to_icon_size() {
        let mut picture = icon(128);
        for pixel in picture.rgba.as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&[10, 20, 30, 255]);
        }
        let small = resize(&picture);
        assert_eq!((small.width, small.height), (SIZE, SIZE));
        assert!(
            small
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [10, 20, 30, 255])
        );
        assert_eq!(resize(&small), small);
    }
}
