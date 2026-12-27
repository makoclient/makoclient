use std::io::Cursor;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const MAX_WIDTH: u32 = 2048;
const BLURRED_WIDTH: u32 = 480;
const BLUR_RADIUS: usize = 4;
const FADE: Duration = Duration::from_millis(350);

const FILES: [(&str, &[u8]); 4] = [
    (
        "graphite",
        include_bytes!("../../../docs/images/wallpapers/graphite.webp"),
    ),
    (
        "sakura",
        include_bytes!("../../../docs/images/wallpapers/sakura.webp"),
    ),
    (
        "autumn",
        include_bytes!("../../../docs/images/wallpapers/autumn.webp"),
    ),
    (
        "winter",
        include_bytes!("../../../docs/images/wallpapers/winter.webp"),
    ),
];

pub struct Picture {
    pub size: (u32, u32),
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wanted {
    pub key: &'static str,
    pub blurred: bool,
}

pub fn decode_wanted(wanted: Wanted) -> Option<Picture> {
    let picture = decode(wanted.key)?;
    Some(if wanted.blurred {
        blurred(picture)
    } else {
        picture
    })
}

/// The picture small and soft, as behind the menus in game.
pub fn blurred(mut picture: Picture) -> Picture {
    while picture.size.0 > BLURRED_WIDTH && picture.size.1 >= 2 {
        let (rgba, w, h) = halve(&picture.rgba, picture.size.0, picture.size.1);
        picture = Picture { size: (w, h), rgba };
    }
    for _ in 0..3 {
        box_blur(&mut picture.rgba, picture.size, BLUR_RADIUS);
    }
    picture
}

fn box_blur(rgba: &mut [u8], (width, height): (u32, u32), radius: usize) {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return;
    }
    let mut line = Vec::new();
    let mut pass =
        |rgba: &mut [u8], count: usize, length: usize, at: &dyn Fn(usize, usize) -> usize| {
            for lane in 0..count {
                line.clear();
                line.extend((0..length).map(|i| {
                    let p = at(lane, i);
                    [rgba[p], rgba[p + 1], rgba[p + 2], rgba[p + 3]]
                }));
                for i in 0..length {
                    let from = i.saturating_sub(radius);
                    let to = (i + radius).min(length - 1);
                    let mut sum = [0u32; 4];
                    for pixel in &line[from..=to] {
                        for c in 0..4 {
                            sum[c] += u32::from(pixel[c]);
                        }
                    }
                    let n = (to - from + 1) as u32;
                    let p = at(lane, i);
                    for c in 0..4 {
                        rgba[p + c] = ((sum[c] + n / 2) / n) as u8;
                    }
                }
            }
        };
    pass(rgba, h, w, &|y, x| (y * w + x) * 4);
    pass(rgba, w, h, &|x, y| (y * w + x) * 4);
}

pub fn decode(key: &str) -> Option<Picture> {
    let bytes = FILES.iter().find(|(k, _)| *k == key)?.1;
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).ok()?;
    let (mut width, mut height) = decoder.dimensions();
    let alpha = decoder.has_alpha();
    let mut data = vec![0; decoder.output_buffer_size()?];
    decoder.read_image(&mut data).ok()?;
    let mut rgba = if alpha {
        data
    } else {
        data.as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect()
    };
    while width > MAX_WIDTH && height >= 2 {
        (rgba, width, height) = halve(&rgba, width, height);
    }
    Some(Picture {
        size: (width, height),
        rgba,
    })
}

fn halve(rgba: &[u8], width: u32, height: u32) -> (Vec<u8>, u32, u32) {
    let (w, h) = (width / 2, height / 2);
    let stride = width as usize * 4;
    let mut out = vec![0u8; w as usize * h as usize * 4];
    for y in 0..h as usize {
        let top = &rgba[2 * y * stride..][..stride];
        let bottom = &rgba[(2 * y + 1) * stride..][..stride];
        for x in 0..w as usize {
            for c in 0..4 {
                let at = 8 * x + c;
                let sum = u32::from(top[at])
                    + u32::from(top[at + 4])
                    + u32::from(bottom[at])
                    + u32::from(bottom[at + 4]);
                out[(y * w as usize + x) * 4 + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    (out, w, h)
}

pub fn panorama_faces() -> Option<[mako_assets::Image; 6]> {
    let mut jar = mako_assets::MinecraftDir::locate()
        .ok()?
        .version("1.8.9")
        .ok()?;
    let mut faces = Vec::with_capacity(6);
    for index in 0..6 {
        let path = format!("assets/minecraft/textures/gui/title/background/panorama_{index}.png");
        let bytes = jar.read(&path).ok()?;
        faces.push(mako_assets::decode_png(&bytes).ok()?);
    }
    faces.try_into().ok()
}

pub enum Change {
    Clear,
    Show(Picture),
}

#[derive(Default)]
pub struct Loader {
    wanted: Option<Wanted>,
    pending: Option<Receiver<(Wanted, Option<Picture>)>>,
    visible: Option<(f32, Instant)>,
}

impl Loader {
    pub fn poll(&mut self, wanted: Option<Wanted>) -> Option<Change> {
        self.ask(wanted).or_else(|| self.take())
    }

    /// A picture is on screen or on its way.
    pub fn asked(&self) -> bool {
        self.wanted.is_some()
    }

    /// Starts a load when the wish changed; only "no picture" is an answer at once.
    pub fn ask(&mut self, wanted: Option<Wanted>) -> Option<Change> {
        if wanted != self.wanted {
            self.wanted = wanted;
            self.pending = None;
            match wanted {
                None => return Some(Change::Clear),
                Some(key) => {
                    let (sender, receiver) = channel();
                    std::thread::spawn(move || {
                        let _ = sender.send((key, decode_wanted(key)));
                    });
                    self.pending = Some(receiver);
                }
            }
        }
        None
    }

    fn take(&mut self) -> Option<Change> {
        let (key, picture) = self.pending.as_ref()?.try_recv().ok()?;
        self.pending = None;
        if Some(key) != self.wanted {
            return None;
        }
        match picture {
            Some(picture) => Some(Change::Show(picture)),
            None => {
                log::warn!("wallpaper {} could not be decoded", key.key);
                Some(Change::Clear)
            }
        }
    }

    /// The picture is on screen from `now` on and fades in; `at_once` skips the fade (the first frame of the game,
    /// where there is nothing to fade from).
    pub fn set_visible(&mut self, aspect: Option<f32>, now: Instant, at_once: bool) {
        let since = at_once
            .then(|| now.checked_sub(FADE))
            .flatten()
            .unwrap_or(now);
        self.visible = aspect.map(|aspect| (aspect, since));
    }

    pub fn view(&self, now: Instant) -> Option<(f32, f32)> {
        let (aspect, since) = self.visible?;
        let fade = now.saturating_duration_since(since).as_secs_f32() / FADE.as_secs_f32();
        Some((aspect, fade.clamp(0.0, 1.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_asked_for_early_is_taken_over_later_without_a_second_load() {
        let wanted = Some(Wanted {
            key: "graphite",
            blurred: true,
        });
        let mut loader = Loader::default();
        assert!(!loader.asked());
        assert!(loader.ask(wanted).is_none());
        assert!(loader.asked());
        let deadline = Instant::now() + Duration::from_secs(20);
        let taken = loop {
            if let Some(change) = loader.poll(wanted) {
                break change;
            }
            assert!(Instant::now() < deadline, "the picture never came");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(matches!(taken, Change::Show(_)));
        assert!(loader.poll(wanted).is_none());
        assert!(matches!(loader.poll(None), Some(Change::Clear)));
    }

    #[test]
    fn a_picture_on_the_first_frame_does_not_fade_in() {
        let mut loader = Loader::default();
        let now = Instant::now() + FADE;
        loader.set_visible(Some(1.5), now, true);
        assert_eq!(loader.view(now), Some((1.5, 1.0)));
        loader.set_visible(Some(1.5), now, false);
        assert_eq!(loader.view(now), Some((1.5, 0.0)));
        assert_eq!(loader.view(now + FADE), Some((1.5, 1.0)));
    }

    #[test]
    fn every_wallpaper_is_bundled_and_decodes() {
        for (key, _) in mako_mods::WALLPAPERS {
            let bytes = FILES
                .iter()
                .find(|(k, _)| *k == key)
                .unwrap_or_else(|| panic!("{key} is not bundled"))
                .1;
            let decoder = image_webp::WebPDecoder::new(Cursor::new(bytes))
                .unwrap_or_else(|error| panic!("{key}: {error}"));
            let (width, height) = decoder.dimensions();
            assert!(width >= 1280 && height >= 720, "{key} {width}x{height}");
        }
        assert_eq!(FILES.len(), mako_mods::WALLPAPERS.len());
        let picture = decode("graphite").unwrap();
        assert!(picture.size.0 <= MAX_WIDTH, "{:?}", picture.size);
        assert_eq!(
            picture.rgba.len(),
            picture.size.0 as usize * picture.size.1 as usize * 4
        );
        let blurred = decode_wanted(Wanted {
            key: "sakura",
            blurred: true,
        })
        .unwrap();
        assert!(blurred.size.0 <= BLURRED_WIDTH, "{:?}", blurred.size);
        assert_eq!(
            blurred.rgba.len(),
            blurred.size.0 as usize * blurred.size.1 as usize * 4
        );
    }

    #[test]
    fn every_theme_and_wallpaper_choice_decodes_from_the_binary() {
        for theme in mako_mods::MenuTheme::ALL {
            for mode in [
                mako_mods::Wallpaper::Theme,
                mako_mods::Wallpaper::Picture(0),
                mako_mods::Wallpaper::Picture(1),
                mako_mods::Wallpaper::Picture(2),
                mako_mods::Wallpaper::Picture(3),
            ] {
                let key = mode.picture(theme).unwrap();
                assert!(decode(key).is_some(), "{key}");
            }
        }
    }

    #[test]
    fn box_blur_spreads_a_bright_pixel_and_keeps_flat_areas() {
        let mut rgba = vec![0u8; 5 * 5 * 4];
        for pixel in rgba.chunks_mut(4) {
            pixel.copy_from_slice(&[10, 10, 10, 255]);
        }
        let middle = (2 * 5 + 2) * 4;
        rgba[middle..middle + 3].copy_from_slice(&[250, 250, 250]);
        box_blur(&mut rgba, (5, 5), 1);
        assert!(rgba[middle] < 250 && rgba[middle] > 10);
        assert!(rgba[(2 * 5 + 3) * 4] > 10);
        assert_eq!(rgba[3], 255);
        assert_eq!(rgba[0], 10);
    }

    #[test]
    fn halving_averages_two_by_two_blocks() {
        let rgba = [
            0, 0, 0, 255, 4, 4, 4, 255, 8, 8, 8, 255, 8, 8, 8, 255, //
            8, 8, 8, 255, 4, 4, 4, 255, 8, 8, 8, 255, 8, 8, 8, 255,
        ];
        let (out, w, h) = halve(&rgba, 4, 2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(out, vec![4, 4, 4, 255, 8, 8, 8, 255]);
    }
}
