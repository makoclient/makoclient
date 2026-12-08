use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use mako_assets::Image;
use mako_render::custom_sky;

use crate::mods::Mods;

pub const PICTURE_CHOICE: usize = 4;
const MAX_FILES: usize = 64;
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

pub fn skies_dir(mods: &Mods) -> Option<PathBuf> {
    Some(mods.path()?.parent()?.join("skies"))
}

pub fn wanted(mods: &Mods) -> Option<PathBuf> {
    let config = &mods.config;
    if config.choice(mako_mods::CUSTOM_SKY, "sky") != PICTURE_CHOICE {
        return None;
    }
    let name = config.sky_picture();
    (!name.is_empty()).then(|| skies_dir(mods).map(|dir| dir.join(name)))?
}

pub fn scan(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            Path::new(name)
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
        })
        .collect();
    files.sort_by_key(|name| name.to_lowercase());
    files.truncate(MAX_FILES);
    files
}

fn read_limited(path: &Path) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_FILE_BYTES).then_some(bytes)
}

fn decode_jpeg(bytes: &[u8]) -> Option<Image> {
    use zune_jpeg::JpegDecoder;
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let edge = custom_sky::MAX_PICTURE_EDGE as usize;
    let options = DecoderOptions::default()
        .set_max_width(edge)
        .set_max_height(edge)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().ok()?;
    let (width, height) = decoder.dimensions()?;
    if width == 0 || height == 0 || (width as u64) * (height as u64) > custom_sky::MAX_PICTURE_TEXELS
    {
        return None;
    }
    let size = decoder.output_buffer_size()?;
    if size != width * height * 4 {
        return None;
    }
    let mut rgba = vec![0; size];
    decoder.decode_into(&mut rgba).ok()?;
    Some(Image {
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
        rgba,
    })
}

fn decode_webp(bytes: &[u8]) -> Option<Image> {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).ok()?;
    let (width, height) = decoder.dimensions();
    if width == 0
        || height == 0
        || width > custom_sky::MAX_PICTURE_EDGE
        || height > custom_sky::MAX_PICTURE_EDGE
        || u64::from(width) * u64::from(height) > custom_sky::MAX_PICTURE_TEXELS
    {
        return None;
    }
    let alpha = decoder.has_alpha();
    let mut data = vec![0; decoder.output_buffer_size()?];
    decoder.read_image(&mut data).ok()?;
    let rgba = if alpha {
        data
    } else {
        data.as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect()
    };
    Some(Image {
        width,
        height,
        rgba,
    })
}

pub fn decode(bytes: &[u8]) -> Option<Image> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return mako_assets::decode_png(bytes).ok();
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return decode_jpeg(bytes);
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return decode_webp(bytes);
    }
    None
}

pub fn load(path: &Path) -> Option<Image> {
    let image = decode(&read_limited(path)?)?;
    custom_sky::picture_cube(&image)
}

#[derive(Default)]
pub struct SkyPictures {
    loaded: Option<PathBuf>,
    pending: Option<(PathBuf, Receiver<Option<Image>>)>,
}

impl SkyPictures {
    pub fn pump(&mut self, wanted: Option<PathBuf>) -> Option<Option<Image>> {
        if let Some(result) = self.pending.as_ref().map(|(_, rx)| rx.try_recv()) {
            let cube = match result {
                Err(TryRecvError::Empty) => return None,
                Ok(cube) => cube,
                Err(TryRecvError::Disconnected) => None,
            };
            self.loaded = self.pending.take().map(|(path, _)| path);
            return Some(cube);
        }
        match wanted {
            None => self.loaded.take().map(|_| None),
            Some(path) if self.loaded.as_ref() != Some(&path) => {
                let (tx, rx) = mpsc::channel();
                let job = path.clone();
                let spawned = std::thread::Builder::new()
                    .name("sky picture".into())
                    .spawn(move || {
                        let _ = tx.send(load(&job));
                    });
                if spawned.is_ok() {
                    self.pending = Some((path, rx));
                } else {
                    self.loaded = Some(path);
                }
                None
            }
            Some(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = Image {
            width,
            height,
            rgba: vec![120; width as usize * height as usize * 4],
        };
        mako_assets::encode_png(&image).unwrap()
    }

    #[test]
    fn pictures_decode_and_bad_bytes_are_refused() {
        let image = decode(&png(8, 4)).unwrap();
        assert_eq!((image.width, image.height), (8, 4));
        assert!(decode(b"not a picture").is_none());
        assert!(decode(&[0xFF, 0xD8, 0xFF, 0x00, 0x01]).is_none());
        assert!(decode(b"RIFF\0\0\0\0WEBPjunk").is_none());
        assert!(decode(&[]).is_none());
    }

    #[test]
    fn the_folder_lists_only_pictures_and_loads_them() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("b.PNG"), png(16, 8)).unwrap();
        std::fs::write(dir.path().join("a.jpg"), b"x").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"x").unwrap();
        std::fs::create_dir(dir.path().join("c.png")).unwrap();
        assert_eq!(scan(dir.path()), ["a.jpg", "b.PNG"]);
        assert!(load(&dir.path().join("a.jpg")).is_none());
        let cube = load(&dir.path().join("b.PNG")).unwrap();
        assert!(custom_sky::valid_cube(&cube));
        assert!(scan(&dir.path().join("missing")).is_empty());
    }

    #[test]
    fn the_loader_reports_a_picture_once_and_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.png");
        std::fs::write(&path, png(16, 8)).unwrap();
        let mut pictures = SkyPictures::default();
        assert!(pictures.pump(None).is_none());
        assert!(pictures.pump(Some(path.clone())).is_none());
        let mut result = None;
        for _ in 0..500 {
            if let Some(cube) = pictures.pump(Some(path.clone())) {
                result = Some(cube);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(result.flatten().is_some());
        assert!(pictures.pump(Some(path.clone())).is_none());
        assert!(matches!(pictures.pump(None), Some(None)));
        assert!(pictures.pump(None).is_none());
    }
}
