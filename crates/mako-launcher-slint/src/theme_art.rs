//! The pictures of a `.makotheme` launcher section: decoded once on a worker thread, handed to the window as
//! finished images. Nothing reads the disk while the window draws.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::path::Path;
use std::sync::{Arc, Mutex};

use mako_mods::{ArtSide, BackgroundFit, BackgroundKind, ThemeBundle};
use slint::{ComponentHandle, Rgba8Pixel, SharedPixelBuffer};

use crate::appearance::Look;
use crate::contrast;
use crate::theme_check;
use crate::theme_particles::{self, Particles};
use crate::theme_parts::{self, Parts};
use crate::ui::{AppWindow, ThemeArt};
use crate::ui_sound::ThemeSounds;

/// The old place of the launcher theme: `launcher.makotheme` in the config folder. It still shows in the picker.
pub const FILE_NAME: &str = "launcher.makotheme";
/// Backgrounds are scaled down to a 4K screen, art to this many pixels on the long side.
const MAX_BACKGROUND: (u32, u32) = (3840, 2160);
const MAX_ART: u32 = 2048;
/// Each of several figures: smaller, so eight of them stay within a sensible amount of memory.
const MAX_FIGURE: u32 = 1536;
const MAX_LOGO: u32 = 512;
/// A picture for the top bar, the side menu or the Play button.
const MAX_PART: u32 = 1920;
/// The picture on a theme's card in the picker: twice the card size for sharp HiDPI screens.
const THUMB: (u32, u32) = (384, 216);
/// A small file can unpack to a huge picture: refuse before allocating.
const MAX_DECODE_BYTES: u64 = 256 * 1024 * 1024;

/// How much the picture is darkened when the theme does not say (`ThemeArt.dim`). None: the text picks its colour
/// from the picture and a scrim is added only where that is not enough (`contrast.rs`), so a bright picture
/// stays bright instead of turning grey.
const DEFAULT_DIM: f32 = 0.0;

type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// What identifies a decoded picture: the file's bytes, the size it is scaled to and whether it is mirrored.
type PictureKey = (u64, usize, u32, u32, bool);
type SoundKey = (u64, usize);
type Sound = Option<Arc<mako_audio::Sample>>;

fn picture_key(bytes: &[u8], max: (u32, u32), flip: bool) -> PictureKey {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    (hasher.finish(), bytes.len(), max.0, max.1, flip)
}

/// The pictures and sounds of the theme last shown, still decoded. An edit in the Theme Studio that does not
/// touch a picture (a slider, a colour) then costs no decoding at all, and the window gets the very same
/// pixel buffers again, so the graphics card keeps its textures.
#[derive(Default)]
pub struct PictureCache {
    pictures: Mutex<HashMap<PictureKey, Option<Pixels>>>,
    sounds: Mutex<HashMap<SoundKey, Sound>>,
}

/// The entries one load used; the rest of the cache is dropped when the load is done.
#[derive(Default)]
struct Used {
    pictures: HashMap<PictureKey, Option<Pixels>>,
    sounds: HashMap<SoundKey, Sound>,
}

impl PictureCache {
    fn picture(
        &self,
        used: &mut Used,
        bytes: &[u8],
        max: (u32, u32),
        flip: bool,
    ) -> Option<Pixels> {
        let key = picture_key(bytes, max, flip);
        let known = used
            .pictures
            .get(&key)
            .cloned()
            .or_else(|| self.pictures.lock().ok()?.get(&key).cloned());
        let pixels = known.unwrap_or_else(|| {
            let mut pixels = decode(bytes, max.0, max.1)?;
            if flip {
                mirror(&mut pixels);
            }
            Some(pixels)
        });
        used.pictures.insert(key, pixels.clone());
        pixels
    }

    fn sound(&self, used: &mut Used, bytes: &[u8]) -> Sound {
        let key = {
            let key = picture_key(bytes, (0, 0), false);
            (key.0, key.1)
        };
        let known = used
            .sounds
            .get(&key)
            .cloned()
            .or_else(|| self.sounds.lock().ok()?.get(&key).cloned());
        let sample = known.unwrap_or_else(|| mako_audio::decode_any(bytes).ok().map(Arc::new));
        used.sounds.insert(key, sample.clone());
        sample
    }

    fn keep(&self, used: Used) {
        if let Ok(mut pictures) = self.pictures.lock() {
            *pictures = used.pictures;
        }
        if let Ok(mut sounds) = self.sounds.lock() {
            *sounds = used.sounds;
        }
    }
}

thread_local! {
    /// The images the window shows now, by their pixel buffer. A picture that stays the same keeps its image,
    /// so the renderer does not upload it to the graphics card again.
    static SHOWN: RefCell<Vec<(usize, slint::Image)>> = const { RefCell::new(Vec::new()) };
}

/// Puts the pictures into images, reusing the image of a buffer that is already shown. Main thread only.
struct Images {
    before: Vec<(usize, slint::Image)>,
    now: Vec<(usize, slint::Image)>,
}

impl Images {
    fn take() -> Self {
        Self {
            before: SHOWN.with(|shown| std::mem::take(&mut *shown.borrow_mut())),
            now: Vec::new(),
        }
    }

    fn image(&mut self, pixels: Pixels) -> slint::Image {
        let id = pixels.as_bytes().as_ptr() as usize;
        let image = self
            .now
            .iter()
            .chain(&self.before)
            .find(|(known, _)| *known == id)
            .map_or_else(
                || slint::Image::from_rgba8(pixels),
                |(_, image)| image.clone(),
            );
        self.now.push((id, image.clone()));
        image
    }

    /// `keep_old` also keeps the images of the theme that was shown before, for a look that is only on the
    /// window for a moment (`with_shown`), so neither set is uploaded to the graphics card again.
    fn done(mut self, keep_old: bool) {
        if keep_old {
            for (id, image) in self.before {
                if !self.now.iter().any(|(known, _)| *known == id) {
                    self.now.push((id, image));
                }
            }
        }
        SHOWN.with(|shown| *shown.borrow_mut() = self.now);
    }
}

/// A theme read off the main thread: its look and its finished pictures. `Default` is the default look.
#[derive(Clone, Default)]
pub struct Loaded {
    pub look: Look,
    background: Option<Pixels>,
    contain: bool,
    dim: Option<f32>,
    art: Option<(Pixels, bool, f32, f32)>,
    /// Freely placed figures: picture (mirrored when flipped), x, y, height and opacity.
    figures: Vec<(Pixels, f32, f32, f32, f32)>,
    pub sounds: Option<ThemeSounds>,
    logo: Option<Pixels>,
    particles: Option<Particles>,
    /// Per-part colours, pictures, effects and the font.
    parts: Parts,
    /// A colour or video background: the Play page shows the window colour, not the reef scene.
    plain: bool,
    video: bool,
    /// The background picture as luminance values, for the text colours over it (`contrast.rs`).
    grid: Option<contrast::Grid>,
    /// The theme's own colour for text over the picture.
    picture_text: Option<u32>,
    /// Text that is hard to read in this theme (`theme_check`), for the Theme Studio.
    issues: Vec<theme_check::Issue>,
}

thread_local! {
    /// The theme `apply` put on the window last (pictures are shared, so this costs no copy of them).
    static LAST: RefCell<Option<Loaded>> = const { RefCell::new(None) };
}

/// Puts the pictures on the window and clears the ones a previous theme left. Main thread only.
pub fn apply(app: &AppWindow, loaded: Loaded) {
    LAST.with(|last| *last.borrow_mut() = Some(loaded.clone()));
    show(app, loaded, false);
}

/// Puts `loaded` on the window, runs `draw` (a snapshot of the window, for the Theme Studio's compare) and puts
/// the theme that was shown back, all in one turn of the event loop, so no frame ever shows `loaded`.
/// Main thread only.
pub fn with_shown<R>(app: &AppWindow, loaded: &Loaded, draw: impl FnOnce() -> R) -> R {
    let back = LAST.with(|last| last.borrow().clone()).unwrap_or_default();
    loaded.look.apply(app);
    show(app, loaded.clone(), true);
    let result = draw();
    back.look.apply(app);
    show(app, back, true);
    result
}

fn show(app: &AppWindow, loaded: Loaded, keep_old: bool) {
    let art = app.global::<ThemeArt>();
    let mut images = Images::take();
    theme_check::show(app, &loaded.issues);
    art.set_plain_background(loaded.plain);
    art.set_has_video(loaded.video);
    match loaded.logo {
        Some(logo) => {
            art.set_logo(images.image(logo));
            art.set_has_logo(true);
        }
        None => {
            art.set_has_logo(false);
            art.set_logo(slint::Image::default());
        }
    }
    theme_particles::apply(app, loaded.particles);
    theme_parts::apply(app, &loaded.parts, &mut |pixels| images.image(pixels));
    contrast::show(app, loaded.grid, loaded.picture_text);
    match loaded.background {
        Some(background) => {
            art.set_background(images.image(background));
            art.set_background_contain(loaded.contain);
            art.set_dim(loaded.dim.unwrap_or(DEFAULT_DIM));
            art.set_has_background(true);
        }
        None => {
            art.set_has_background(false);
            art.set_background(slint::Image::default());
        }
    }
    match loaded.art {
        Some((pixels, left, scale, opacity)) => {
            art.set_art(images.image(pixels));
            art.set_art_left(left);
            art.set_art_scale(scale);
            art.set_art_opacity(opacity);
            art.set_has_art(true);
        }
        None => {
            art.set_has_art(false);
            art.set_art(slint::Image::default());
        }
    }
    let figures: Vec<crate::ui::Figure> = loaded
        .figures
        .into_iter()
        .map(|(pixels, x, y, height, opacity)| crate::ui::Figure {
            image: images.image(pixels),
            x,
            y,
            height,
            opacity,
        })
        .collect();
    // In place, so the figures on screen (and one being dragged in the Theme Studio) are not rebuilt.
    crate::rows::update(&art.get_figures(), figures, |model| art.set_figures(model));
    images.done(keep_old);
}

/// A soft copy of a picture for the theme's blur effect (`launcher.blur`, 0 to 32). It is worked out once, on
/// the worker thread, on a copy at a quarter of the size (the window scales it back up, which only adds to the
/// softness), so a 4K picture takes well under a second.
fn blurred(pixels: &Pixels, strength: f32) -> Pixels {
    const SHRINK: u32 = 4;
    let (width, height) = (pixels.width(), pixels.height());
    let Some(source) =
        image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(width, height, pixels.as_bytes())
    else {
        return pixels.clone();
    };
    let small =
        image::imageops::thumbnail(&source, (width / SHRINK).max(1), (height / SHRINK).max(1));
    let soft = image::imageops::blur(&small, (strength / SHRINK as f32).max(0.5));
    let mut out = Pixels::new(soft.width(), soft.height());
    out.make_mut_bytes().copy_from_slice(soft.as_raw());
    out
}

/// Mirrors a picture left to right, in place.
fn mirror(pixels: &mut Pixels) {
    let width = pixels.width() as usize;
    for row in pixels.make_mut_slice().chunks_exact_mut(width.max(1)) {
        row.reverse();
    }
}

impl Loaded {
    #[cfg(test)]
    pub fn has_background(&self) -> bool {
        self.background.is_some()
    }
}

pub fn load(path: &Path, cache: &PictureCache) -> Option<Loaded> {
    from_bundle(&ThemeBundle::load_file(path).ok()?, cache)
}

/// The look and pictures of a theme that is already read, for example the one the theme editor builds. A
/// picture or sound that `cache` knows is not decoded again.
pub fn from_bundle(bundle: &ThemeBundle, cache: &PictureCache) -> Option<Loaded> {
    from_bundle_as(bundle, cache, None)
}

/// As `from_bundle`, but showing the dark (`Some(true)`) or the light variant of a theme that has both,
/// whatever its mode says: the Theme Studio shows the variant being edited.
pub fn from_bundle_as(
    bundle: &ThemeBundle,
    cache: &PictureCache,
    forced: Option<bool>,
) -> Option<Loaded> {
    let mut used = Used::default();
    let loaded = from_bundle_using(bundle, cache, &mut used, forced);
    cache.keep(used);
    loaded
}

fn from_bundle_using(
    bundle: &ThemeBundle,
    cache: &PictureCache,
    used: &mut Used,
    forced: Option<bool>,
) -> Option<Loaded> {
    let launcher = &scheme_of(bundle.theme().launcher()?, forced);
    let background = launcher.background.as_ref().and_then(|background| {
        // A video only plays in the game; the launcher shows the theme's colours instead.
        (background.kind == BackgroundKind::Image).then_some(())?;
        let bytes = bundle.asset(background.file.as_deref()?).ok()?;
        let pixels = cache.picture(used, &bytes, MAX_BACKGROUND, false)?;
        Some(match launcher.blur {
            Some(blur) if blur > 0.0 => blurred(&pixels, blur),
            _ => pixels,
        })
    });
    // Placed figures replace the single `art`, which a theme keeps only for older launchers.
    let figures: Vec<_> = launcher
        .figures
        .iter()
        .filter_map(|figure| {
            let bytes = bundle.asset(&figure.file).ok()?;
            let pixels = cache.picture(used, &bytes, (MAX_FIGURE, MAX_FIGURE), figure.flip)?;
            Some((pixels, figure.x, figure.y, figure.height, figure.opacity))
        })
        .collect();
    let art = launcher
        .art
        .as_ref()
        .filter(|_| launcher.figures.is_empty())
        .and_then(|art| {
            let bytes = bundle.asset(&art.file).ok()?;
            let pixels = cache.picture(used, &bytes, (MAX_ART, MAX_ART), false)?;
            Some((pixels, art.side == ArtSide::Left, art.scale, art.opacity))
        });
    let mut sound = |name: &Option<String>| {
        let bytes = bundle.asset(name.as_deref()?).ok()?;
        cache.sound(used, &bytes)
    };
    let sounds = ThemeSounds {
        click: sound(&launcher.sounds.click),
        hover: sound(&launcher.sounds.hover),
        launch: sound(&launcher.sounds.launch),
    };
    let logo = launcher
        .logo
        .as_deref()
        .and_then(|file| bundle.asset(file).ok())
        .and_then(|bytes| cache.picture(used, &bytes, (MAX_LOGO, MAX_LOGO), false));
    let kind = launcher
        .background
        .as_ref()
        .map(|background| background.kind);
    let look = Look::from_theme(launcher);
    let contain = launcher.fit == Some(BackgroundFit::Contain);
    let grid = background.as_ref().and_then(|pixels| {
        contrast::grid(
            pixels,
            launcher.dim.unwrap_or(DEFAULT_DIM),
            look.bg,
            contain,
        )
    });
    let issues = theme_check::check(&theme_check::Input::new(launcher, &look, grid.as_ref()));
    Some(Loaded {
        sounds: Some(sounds),
        issues,
        look,
        grid,
        picture_text: launcher.palette.picture_text,
        logo,
        particles: launcher.particles.as_ref().and_then(theme_particles::build),
        parts: Parts::new(launcher, |part| {
            let bytes = bundle.asset(part.image.as_deref()?).ok()?;
            cache.picture(used, &bytes, (MAX_PART, MAX_PART), false)
        }),
        plain: matches!(kind, Some(BackgroundKind::Color | BackgroundKind::Video)),
        video: kind == Some(BackgroundKind::Video),
        background,
        contain,
        dim: launcher.dim,
        art,
        figures,
    })
}

/// The look a theme shows now: its light or dark variant (`forced`, else the one its mode picks for the
/// system's colour scheme).
pub fn scheme_of(
    launcher: &mako_mods::LauncherTheme,
    forced: Option<bool>,
) -> mako_mods::LauncherTheme {
    match forced {
        Some(dark) => launcher.resolved(dark),
        None => launcher.for_scheme(crate::appearance::system_dark()),
    }
}

/// The theme's background picture, small, for its card in the picker. None for a colour or video background.
pub fn thumbnail(bundle: &ThemeBundle) -> Option<Pixels> {
    let launcher = scheme_of(bundle.theme().launcher()?, None);
    let background = launcher.background.as_ref()?;
    (background.kind == BackgroundKind::Image).then_some(())?;
    let bytes = bundle.asset(background.file.as_deref()?).ok()?;
    decode(&bytes, THUMB.0, THUMB.1)
}

/// A background picture for the Theme Studio's framing step, small enough to draw quickly.
pub fn frame_pixels(bytes: &[u8]) -> Option<Pixels> {
    decode(bytes, 1600, 1000)
}

fn decode(bytes: &[u8], max_width: u32, max_height: u32) -> Option<Pixels> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::no_limits();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let picture = if picture.width() > max_width || picture.height() > max_height {
        picture.thumbnail(max_width, max_height)
    } else {
        picture
    };
    let rgba = picture.into_rgba8();
    let mut pixels = Pixels::new(rgba.width(), rgba.height());
    pixels.make_mut_bytes().copy_from_slice(rgba.as_raw());
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirroring_reverses_each_row() {
        let mut pixels = Pixels::new(3, 2);
        for (i, pixel) in pixels.make_mut_slice().iter_mut().enumerate() {
            pixel.r = u8::try_from(i).unwrap();
        }
        mirror(&mut pixels);
        let reds: Vec<u8> = pixels.as_slice().iter().map(|pixel| pixel.r).collect();
        assert_eq!(reds, [2, 1, 0, 5, 4, 3]);
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::DynamicImage::new_rgba8(width, height)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn a_picture_that_did_not_change_is_not_decoded_again() {
        let cache = PictureCache::default();
        let bytes = png(64, 32);
        let mut used = Used::default();
        let first = cache.picture(&mut used, &bytes, (64, 64), false).unwrap();
        cache.keep(used);
        let mut used = Used::default();
        let started = std::time::Instant::now();
        let again = cache.picture(&mut used, &bytes, (64, 64), false).unwrap();
        // The very same pixel buffer, so the window keeps its image and the graphics card its texture.
        assert_eq!(first.as_bytes().as_ptr(), again.as_bytes().as_ptr());
        assert!(started.elapsed() < std::time::Duration::from_millis(2));
        // Another size or a mirrored copy is another picture; a picture left out of a load is forgotten.
        let flipped = cache.picture(&mut used, &bytes, (64, 64), true).unwrap();
        assert_ne!(first.as_bytes().as_ptr(), flipped.as_bytes().as_ptr());
        cache.keep(Used::default());
        assert!(cache.pictures.lock().unwrap().is_empty());
    }

    #[test]
    fn a_big_picture_is_scaled_down_and_garbage_is_refused() {
        let pixels = decode(&png(400, 200), 100, 100).unwrap();
        assert_eq!((pixels.width(), pixels.height()), (100, 50));
        assert!(decode(b"not a picture", 100, 100).is_none());
    }
}
