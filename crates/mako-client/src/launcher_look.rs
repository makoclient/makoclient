//! The theme the launcher shows (picked or made in its Theme Studio), or a theme file with pictures applied in
//! the game's Themes page, on the game's title screen and menus.
//!
//! The launcher's choice is read with `mako_mods::active_theme`. A worker thread reads the `.makotheme`, decodes
//! its background, figure and logo once, shrinks them to the window and packs them into one picture for the UI's
//! theme texture. The main thread only swaps the finished result in, so the menus never wait on the disk or a
//! decoder and nothing is allocated per frame.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use mako_mods::active_theme::{self, Choice, Watched};
use mako_mods::picture_contrast::{Area, Grid, Pick, luminance_of};
use mako_mods::{ArtSide, BackgroundFit, BackgroundKind, ThemeBundle};

use crate::wallpaper::Picture;

/// Backgrounds are shrunk to the window, at most 1440p: the menus are blurred or dimmed, and a bigger atlas costs
/// tens of megabytes of upload on the render thread.
const MAX_BACKGROUND: (u32, u32) = (2560, 1440);
const MAX_ART: u32 = 1536;
const MAX_LOGO: u32 = 1024;
/// A small file can unpack to a huge picture: refuse before allocating.
const MAX_DECODE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SIDE: u32 = 8192;
/// Empty rows between the parts of the packed picture, so smooth sampling never reaches the next part.
const GAP: u32 = 2;
/// Window sizes are rounded up to this, so small resizes do not decode again.
const BUCKET: u32 = 256;
/// A window that grew is decoded again only once its size has not changed for this long.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(300);
/// The game's menu backdrop under a picture (`menu_theme::Palette::panel`).
pub const WINDOW_COLOUR: u32 = 0x111317;
/// Light and dark text over the picture, as the launcher's Studio offers them.
pub const LIGHT_TEXT: u32 = 0xf5f8fc;
pub const DARK_TEXT: u32 = 0x0b0f14;

/// A part of the theme texture: `[u0, v0, u1, v1]` and its width over height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub region: [f32; 4],
    pub aspect: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Art {
    pub part: Part,
    pub left: bool,
    pub scale: f32,
    pub opacity: f32,
}

/// One freely placed figure (`launcher.figures`), already mirrored in the texture when the theme flips it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Figure {
    pub part: Part,
    /// Centre as fractions of the window.
    pub x: f32,
    pub y: f32,
    /// Height as a fraction of the window's height.
    pub height: f32,
    pub opacity: f32,
}

/// What the menus draw of a launcher theme. The pictures are already in the UI's theme texture.
#[derive(Debug, Clone)]
pub struct Shown {
    pub name: String,
    pub background: Option<Part>,
    pub contain: bool,
    /// How much of the window colour lies over the picture.
    pub dim: f32,
    pub art: Option<Art>,
    /// Placed figures, back to front; when there are any, `art` is `None`.
    pub figures: Vec<Figure>,
    pub logo: Option<Part>,
    pub accent: Option<u32>,
    /// The theme's own text colour over the picture; `None` picks light or dark per area (`ink`).
    pub picture_text: Option<u32>,
    /// The theme's corner radius in launcher pixels (the game draws buttons at half of it).
    pub radius: Option<f32>,
    /// The theme's in-game colours (crosshair, hotbar, mod widgets).
    pub hud: mako_mods::HudColors,
    /// The theme's drifting particles (the same pool as the launcher's Play page), not on the soft in-game picture.
    pub particles: Option<Arc<mako_mods::ParticlePool>>,
    /// The background as luminance values, for the text colours over it. Not set for the blurred picture.
    grid: Option<Grid>,
}

/// The text colour and the scrim behind it for one area over the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ink {
    pub color: u32,
    /// 0 to 1: black behind light text, white behind dark text.
    pub scrim: f32,
    pub dark: bool,
}

impl Default for Ink {
    fn default() -> Self {
        Self {
            color: LIGHT_TEXT,
            scrim: 0.0,
            dark: false,
        }
    }
}

impl Shown {
    /// The text colour for `area` of a `width` x `height` window, as the launcher works it out (`contrast.rs`).
    /// Cheap, but meant to be cached until the window size changes.
    pub fn ink(&self, width: f32, height: f32, area: Area) -> Ink {
        let Some(grid) = &self.grid else {
            return Ink {
                color: self.picture_text.unwrap_or(LIGHT_TEXT),
                ..Ink::default()
            };
        };
        let custom = self.picture_text.map(luminance_of);
        let Pick { dark, scrim, .. } = grid.pick_with(width, height, area, custom, 0.0);
        let color = self
            .picture_text
            .unwrap_or(if dark { DARK_TEXT } else { LIGHT_TEXT });
        Ink { color, scrim, dark }
    }

    /// As `ink`, but for something that is always drawn in light colours (the brand logo): only the dark
    /// backing it needs over `area` (`scrim`), never a different colour.
    pub fn light_ink(&self, width: f32, height: f32, area: Area) -> Ink {
        let Some(grid) = &self.grid else {
            return Ink::default();
        };
        let light = Some(luminance_of(LIGHT_TEXT));
        let Pick { dark, scrim, .. } = grid.pick_with(width, height, area, light, 0.0);
        Ink {
            color: LIGHT_TEXT,
            scrim,
            dark,
        }
    }
}

/// What the game wants: a theme on or off (a file applied in the game, else the launcher's choice), the window
/// size in pixels and whether the picture is the soft one behind the menus in game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want<'a> {
    pub enabled: bool,
    /// A theme file applied in the game; `None` shows the launcher's choice.
    pub file: Option<&'a std::path::Path>,
    pub size: (u32, u32),
    pub blurred: bool,
    /// The system is in dark mode: picks the variant of a theme that follows the system.
    pub dark: bool,
}

/// What the main thread must do with the theme texture.
pub enum Change {
    /// Upload this packed picture; `Loader::shown` describes it.
    Show(Picture),
    /// No launcher theme any more: the built-in wallpaper takes the texture back.
    Clear,
}

/// The launcher theme's file, if the launcher shows one.
pub fn chosen_file() -> Option<PathBuf> {
    let dir = active_theme::launcher_config_dir()?;
    Choice::read(&dir).path(&dir)
}

struct Loaded {
    result: Option<(Shown, Picture)>,
}

/// What the last load was for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    enabled: bool,
    size: (u32, u32),
    blurred: bool,
    dark: bool,
    file: Option<PathBuf>,
}

#[derive(Default)]
pub struct Loader {
    asked: Option<Asked>,
    pending: Option<Receiver<Loaded>>,
    shown: Option<Arc<Shown>>,
    /// Counts the swaps, so the menus can tell a new theme from the one they cached.
    generation: u64,
    watch: Option<Watch>,
    /// The newest request number; a decode thread with an older one stops.
    latest: Arc<AtomicU64>,
    /// The window size seen last while waiting for a resize to settle, and since when.
    resizing: Option<((u32, u32), Instant)>,
}

/// The watch thread of the theme on screen.
struct Watch {
    /// Says the theme changed on disk.
    signal: Receiver<()>,
    /// Keeps the thread alive; it ends within a second of this being dropped.
    _alive: Arc<()>,
    /// The theme file applied in the game it watches; `None` watches the launcher's choice.
    file: Option<PathBuf>,
}

/// What the watch compares once a second: the launcher's choice and its file, or the applied file's time and size.
#[derive(Debug, PartialEq, Eq)]
enum Stamp {
    Launcher(Watched),
    File(Option<(Option<std::time::SystemTime>, u64)>),
}

impl Stamp {
    fn read(file: Option<&std::path::Path>, launcher_dir: Option<&std::path::Path>) -> Self {
        match file {
            Some(file) => Self::File(
                std::fs::metadata(file)
                    .ok()
                    .map(|meta| (meta.modified().ok(), meta.len())),
            ),
            None => Self::Launcher(launcher_dir.map(Watched::read).unwrap_or_default()),
        }
    }
}

/// How often the watch thread looks at the launcher's choice and the chosen file.
const WATCH_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// Looks once a second whether the theme changed on disk (the Theme Studio saved, or another theme was picked in
/// the launcher) and says so. Reads file metadata and the small `preferences.json`; never decodes. Ends when the
/// loader drops the watch.
fn start_watch(file: Option<PathBuf>) -> Option<Watch> {
    let dir = active_theme::launcher_config_dir();
    let alive = Arc::new(());
    let token = Arc::downgrade(&alive);
    let (sender, signal) = channel();
    let watched = file.clone();
    std::thread::Builder::new()
        .name("launcher-theme-watch".into())
        .spawn(move || {
            let stamp = || Stamp::read(watched.as_deref(), dir.as_deref());
            let mut last = stamp();
            loop {
                std::thread::sleep(WATCH_EVERY);
                if token.upgrade().is_none() {
                    return;
                }
                let now = stamp();
                if now != last {
                    last = now;
                    if sender.send(()).is_err() {
                        return;
                    }
                }
            }
        })
        .ok()?;
    Some(Watch {
        signal,
        _alive: alive,
        file,
    })
}

fn bucket(size: (u32, u32)) -> (u32, u32) {
    let up = |v: u32| v.max(1).div_ceil(BUCKET) * BUCKET;
    (
        up(size.0).min(MAX_BACKGROUND.0),
        up(size.1).min(MAX_BACKGROUND.1),
    )
}

impl Loader {
    /// The theme on screen now, if any.
    pub fn shown(&self) -> Option<&Arc<Shown>> {
        self.shown.as_ref()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Reads the launcher's choice again on a worker thread, for example after the Theme Studio saved. A load that
    /// is still running is kept: it read the choice a moment ago, and a new window gets its focus event while the
    /// first theme is being decoded.
    pub fn reload(&mut self) {
        if self.pending.is_none() {
            self.asked = None;
        }
    }

    /// The first theme is still being decoded and nothing stands in for it.
    pub fn waiting(&self) -> bool {
        self.pending.is_some() && self.shown.is_none()
    }

    /// Starts a load when the wish changed and hands over a finished one. Call once a frame; it only compares a
    /// few numbers when nothing changed.
    pub fn poll(&mut self, want: Want<'_>) -> Option<Change> {
        self.ask(want).or_else(|| self.take())
    }

    /// Starts a load when the wish changed (on or off, the soft picture, or a window larger than the decoded
    /// one). Only a theme that was switched off is an answer at once.
    pub fn ask(&mut self, want: Want<'_>) -> Option<Change> {
        if want.enabled {
            if self
                .watch
                .as_ref()
                .is_none_or(|watch| watch.file.as_deref() != want.file)
            {
                self.watch = start_watch(want.file.map(PathBuf::from));
            }
            if let Some(watch) = &self.watch
                && watch.signal.try_recv().is_ok()
            {
                // Saved in the Studio or picked in the launcher: decode again; the old theme stays until then.
                self.asked = None;
            }
        } else {
            self.watch = None;
        }
        let size = bucket(want.size);
        let grown = self
            .asked
            .as_ref()
            .is_none_or(|asked| size.0 > asked.size.0 || size.1 > asked.size.1);
        let changed = self.asked.as_ref().is_none_or(|asked| {
            asked.enabled != want.enabled
                || asked.blurred != want.blurred
                || asked.dark != want.dark
                || asked.file.as_deref() != want.file
        });
        let settled = !grown || changed || self.asked.is_none() || {
            // A growing window decodes again once its size stood still for a moment, not for every bucket.
            match self.resizing {
                Some((size, since)) if size == want.size => since.elapsed() >= SETTLE,
                _ => {
                    self.resizing = Some((want.size, Instant::now()));
                    false
                }
            }
        };
        if !grown {
            self.resizing = None;
        }
        if (changed || grown) && settled {
            self.resizing = None;
            let keep = match &self.asked {
                Some(asked) if !changed => (asked.size.0.max(size.0), asked.size.1.max(size.1)),
                _ => size,
            };
            self.asked = Some(Asked {
                enabled: want.enabled,
                size: keep,
                blurred: want.blurred,
                dark: want.dark,
                file: want.file.map(PathBuf::from),
            });
            if !want.enabled {
                self.latest.fetch_add(1, Ordering::SeqCst);
                self.pending = None;
                return self.shown.take().map(|_| {
                    self.generation += 1;
                    Change::Clear
                });
            }
            let (sender, receiver) = channel();
            let id = self.latest.fetch_add(1, Ordering::SeqCst) + 1;
            let latest = Arc::clone(&self.latest);
            let (blurred, dark) = (want.blurred, want.dark);
            let file = want.file.map(PathBuf::from);
            std::thread::Builder::new()
                .name("launcher-theme".into())
                .spawn(move || {
                    let result = file.or_else(chosen_file).and_then(|path| {
                        let bundle = ThemeBundle::load_file(&path).ok()?;
                        build_until(&bundle, keep, blurred, dark, &|| {
                            latest.load(Ordering::SeqCst) != id
                        })
                    });
                    let _ = sender.send(Loaded { result });
                })
                .ok()?;
            self.pending = Some(receiver);
        }
        None
    }

    fn take(&mut self) -> Option<Change> {
        let loaded = match self.pending.as_ref()?.try_recv() {
            Ok(loaded) => loaded,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                self.pending = None;
                return None;
            }
        };
        self.pending = None;
        self.generation += 1;
        match loaded.result {
            Some((shown, picture)) => {
                self.shown = Some(Arc::new(shown));
                Some(Change::Show(picture))
            }
            None => self.shown.take().map(|_| Change::Clear),
        }
    }
}

/// A theme file as the game shows it in a window of `size` pixels, for the snapshot tool.
pub fn load_file(
    path: &std::path::Path,
    size: (u32, u32),
    blurred: bool,
    dark: bool,
) -> Option<(Shown, Picture)> {
    build(
        &ThemeBundle::load_file(path).ok()?,
        bucket(size),
        blurred,
        dark,
    )
}

fn decode(bytes: &[u8]) -> Option<image::RgbaImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::no_limits();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    Some(reader.decode().ok()?.to_rgba8())
}

/// Shrinks `picture` by one factor until it fits `max` (never enlarges).
fn fit_inside(picture: image::RgbaImage, max: (u32, u32)) -> image::RgbaImage {
    let (w, h) = picture.dimensions();
    let scale = (max.0 as f32 / w as f32).min(max.1 as f32 / h as f32);
    shrink(picture, scale)
}

/// Shrinks `picture` so it still covers `target` (never enlarges).
fn fit_cover(picture: image::RgbaImage, target: (u32, u32)) -> image::RgbaImage {
    let (w, h) = picture.dimensions();
    let scale = (target.0 as f32 / w as f32).max(target.1 as f32 / h as f32);
    let picture = shrink(picture, scale);
    fit_inside(picture, MAX_BACKGROUND)
}

fn shrink(picture: image::RgbaImage, scale: f32) -> image::RgbaImage {
    if !(scale.is_finite() && scale < 1.0) {
        return picture;
    }
    let (w, h) = picture.dimensions();
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    image::imageops::resize(&picture, nw, nh, image::imageops::FilterType::Triangle)
}

/// Decodes the theme's pictures for a window of `size` pixels and packs them into one picture: background,
/// figure and logo stacked from the top. `None` when the theme has nothing for the launcher.
fn build(
    bundle: &ThemeBundle,
    size: (u32, u32),
    blurred: bool,
    dark: bool,
) -> Option<(Shown, Picture)> {
    build_until(bundle, size, blurred, dark, &|| false)
}

/// `build`, giving up between pictures once `stop` says a newer request replaced this one.
fn build_until(
    bundle: &ThemeBundle,
    size: (u32, u32),
    blurred: bool,
    system_dark: bool,
    stop: &dyn Fn() -> bool,
) -> Option<(Shown, Picture)> {
    let theme = bundle.theme();
    // A theme with light and dark variants shows the one its mode picks (`LauncherTheme::for_scheme`).
    let launcher = &theme.launcher()?.for_scheme(system_dark);
    let picture = |name: &str| {
        if stop() {
            return None;
        }
        decode(&bundle.asset(name).ok()?)
    };
    let background = launcher
        .background
        .as_ref()
        .filter(|background| background.kind == BackgroundKind::Image)
        .and_then(|background| picture(background.file.as_deref()?))
        .map(|background| fit_cover(background, size));
    let dim = launcher.dim.unwrap_or(0.0).clamp(0.0, 1.0);
    let contain = launcher.fit == Some(BackgroundFit::Contain);
    let window = launcher.palette.bg.unwrap_or(WINDOW_COLOUR);
    let grid = background.as_ref().and_then(|background| {
        let (w, h) = background.dimensions();
        Grid::from_rgba(
            w as usize,
            h as usize,
            background.as_raw(),
            dim,
            window,
            contain,
        )
    });
    let background = background.map(|background| {
        let (w, h) = background.dimensions();
        let picture = Picture {
            size: (w, h),
            rgba: background.into_raw(),
        };
        if blurred {
            crate::wallpaper::blurred(picture)
        } else {
            picture
        }
    });
    // In game only the soft background shows behind the menus. Placed figures replace the single art.
    let art = launcher
        .art
        .as_ref()
        .filter(|_| !blurred && launcher.figures.is_empty())
        .and_then(|art| {
            let max = MAX_ART.min(size.1.max(1));
            Some((fit_inside(picture(&art.file)?, (MAX_ART, max)), art))
        });
    let logo = launcher
        .logo
        .as_deref()
        .filter(|_| !blurred)
        .and_then(|logo| {
            let max = MAX_LOGO.min(size.1.max(2) / 2);
            Some(fit_inside(picture(logo)?, (MAX_LOGO, max)))
        });
    // The figures share what is left of the packed picture's height, each at most as tall as it is drawn.
    let used = background.as_ref().map_or(0, |b| b.size.1 + GAP)
        + art.as_ref().map_or(0, |(a, _)| a.height() + GAP)
        + logo.as_ref().map_or(0, |l| l.height() + GAP);
    let count = u32::try_from(launcher.figures.len())
        .unwrap_or(u32::MAX)
        .max(1);
    let share = (MAX_SIDE.saturating_sub(used) / count).saturating_sub(GAP);
    let figures: Vec<(image::RgbaImage, &mako_mods::LauncherFigure)> = launcher
        .figures
        .iter()
        .filter(|_| !blurred)
        .filter_map(|figure| {
            let drawn = (size.1 as f32 * figure.height).ceil() as u32;
            let max = drawn.min(MAX_ART).min(share).max(1);
            let mut picture = fit_inside(picture(&figure.file)?, (MAX_ART, max));
            if figure.flip {
                image::imageops::flip_horizontal_in_place(&mut picture);
            }
            Some((picture, figure))
        })
        .collect();
    let mut parts: Vec<(u32, u32, &[u8])> = Vec::with_capacity(3 + figures.len());
    if let Some(background) = &background {
        parts.push((background.size.0, background.size.1, &background.rgba));
    }
    if let Some((art, _)) = &art {
        parts.push((art.width(), art.height(), art.as_raw()));
    }
    if let Some(logo) = &logo {
        parts.push((logo.width(), logo.height(), logo.as_raw()));
    }
    for (picture, _) in &figures {
        parts.push((picture.width(), picture.height(), picture.as_raw()));
    }
    let (atlas, regions) = pack(&parts)?;
    let mut regions = regions.into_iter();
    let shown = Shown {
        name: theme.name.clone(),
        background: background.as_ref().and_then(|_| regions.next()),
        contain,
        dim,
        art: art.as_ref().and_then(|(_, art)| {
            Some(Art {
                part: regions.next()?,
                left: art.side == ArtSide::Left,
                scale: art.scale,
                opacity: art.opacity,
            })
        }),
        logo: logo.as_ref().and_then(|_| regions.next()),
        figures: figures
            .iter()
            .filter_map(|(_, figure)| {
                Some(Figure {
                    part: regions.next()?,
                    x: figure.x,
                    y: figure.y,
                    height: figure.height,
                    opacity: figure.opacity,
                })
            })
            .collect(),
        accent: launcher.palette.accent.or(theme.accent),
        picture_text: launcher.palette.picture_text,
        radius: launcher.corner_radius,
        hud: launcher.hud,
        particles: launcher
            .particles
            .as_ref()
            .filter(|_| !blurred)
            .and_then(mako_mods::ParticlePool::build)
            .map(Arc::new),
        grid: if blurred { None } else { grid },
    };
    Some((shown, atlas))
}

/// Stacks the parts from the top with a small gap. An empty list gives a 1x1 clear picture, so the texture never
/// keeps an old theme's pixels.
fn pack(parts: &[(u32, u32, &[u8])]) -> Option<(Picture, Vec<Part>)> {
    let width = parts.iter().map(|part| part.0).max().unwrap_or(1).max(1);
    let height = parts
        .iter()
        .map(|part| part.1 + GAP)
        .sum::<u32>()
        .saturating_sub(GAP)
        .max(1);
    if width > MAX_SIDE || height > MAX_SIDE {
        return None;
    }
    let stride = width as usize * 4;
    let mut rgba = vec![0u8; stride * height as usize];
    let mut regions = Vec::with_capacity(parts.len());
    let mut top = 0u32;
    for &(w, h, pixels) in parts {
        if pixels.len() != w as usize * h as usize * 4 {
            return None;
        }
        for row in 0..h as usize {
            let from = &pixels[row * w as usize * 4..][..w as usize * 4];
            let at = (top as usize + row) * stride;
            rgba[at..at + from.len()].copy_from_slice(from);
        }
        // Half a pixel inside the part, so smooth sampling stays in it.
        let (fw, fh) = (width as f32, height as f32);
        regions.push(Part {
            region: [
                0.5 / fw,
                (top as f32 + 0.5) / fh,
                (w as f32 - 0.5) / fw,
                ((top + h) as f32 - 0.5) / fh,
            ],
            aspect: w as f32 / h.max(1) as f32,
        });
        top += h + GAP;
    }
    Some((
        Picture {
            size: (width, height),
            rgba,
        },
        regions,
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn a_reload_keeps_the_load_that_is_still_running() {
        let missing = std::path::Path::new("/no/such/theme.makotheme");
        let want = || Want {
            enabled: true,
            file: Some(missing),
            size: (1280, 720),
            blurred: false,
            dark: true,
        };
        let mut loader = Loader::default();
        assert!(!loader.waiting());
        assert!(loader.ask(want()).is_none());
        assert!(loader.waiting());
        loader.reload();
        assert!(loader.asked.is_some());
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        while loader.waiting() {
            assert!(loader.poll(want()).is_none());
            assert!(Instant::now() < deadline, "the load never ended");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        loader.reload();
        assert!(loader.asked.is_none());
    }

    #[test]
    fn a_replaced_request_stops_before_decoding() {
        let bundle = bundle([20, 30, 40, 255], None);
        let (live, _) = build_until(&bundle, (512, 256), false, true, &|| false).unwrap();
        assert!(live.background.is_some());
        let (stopped, _) = build_until(&bundle, (512, 256), false, true, &|| true).unwrap();
        assert!(stopped.background.is_none());
    }

    #[test]
    fn the_watch_sees_an_applied_file_saved_again() {
        let dir = std::env::temp_dir().join(format!("mako-look-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.makotheme");
        let missing = Stamp::read(Some(&file), None);
        assert_eq!(missing, Stamp::File(None));
        std::fs::write(&file, b"one").unwrap();
        let first = Stamp::read(Some(&file), None);
        assert_ne!(first, missing);
        std::fs::write(&file, b"longer").unwrap();
        assert_ne!(Stamp::read(Some(&file), None), first);
        // No applied file and no launcher folder: nothing to see.
        assert_eq!(Stamp::read(None, None), Stamp::Launcher(Watched::default()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn png(width: u32, height: u32, colour: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::from_pixel(width, height, image::Rgba(colour))
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn bundle(background: [u8; 4], text: Option<u32>) -> ThemeBundle {
        use mako_mods::{LauncherArt, LauncherBackground, LauncherPalette, LauncherTheme};
        let theme = mako_mods::Theme {
            name: "Test".into(),
            author: None,
            description: None,
            tags: Vec::new(),
            launcher: Some(LauncherTheme {
                palette: LauncherPalette {
                    accent: Some(0x123456),
                    picture_text: text,
                    ..LauncherPalette::default()
                },
                corner_radius: Some(22.0),
                background: Some(LauncherBackground {
                    kind: BackgroundKind::Image,
                    file: Some("background.png".into()),
                }),
                art: Some(LauncherArt {
                    file: "figure.png".into(),
                    side: ArtSide::Left,
                    scale: 1.0,
                    opacity: 1.0,
                }),
                logo: Some("logo.png".into()),
                ..LauncherTheme::default()
            }),
            menu_theme: None,
            wallpaper: None,
            accent: Some(0xe0508a),
            panel_opacity: None,
            crosshair: None,
            hud: None,
        };
        let mut assets = BTreeMap::new();
        assets.insert("background.png".to_owned(), png(1600, 900, background));
        assets.insert("figure.png".to_owned(), png(300, 600, [10, 200, 10, 128]));
        assets.insert("logo.png".to_owned(), png(400, 100, [200, 10, 10, 255]));
        let bytes = theme.to_file_bytes_with_assets(&assets).unwrap();
        ThemeBundle::from_bytes(bytes).unwrap()
    }

    #[test]
    fn the_pictures_are_packed_and_shrunk_to_the_window() {
        let (shown, atlas) =
            build(&bundle([20, 30, 40, 255], None), (512, 256), false, true).unwrap();
        assert_eq!(shown.accent, Some(0x123456), "the launcher accent wins");
        assert_eq!(shown.radius, Some(22.0));
        let background = shown.background.unwrap();
        let art = shown.art.unwrap();
        let logo = shown.logo.unwrap();
        assert!(art.left);
        // The background covers 512x256 (16:9 is 512x288), the figure is at most the window high.
        assert!((background.aspect - 16.0 / 9.0).abs() < 0.02);
        assert_eq!(atlas.size.0, 512);
        assert_eq!(atlas.size.1, 288 + GAP + 256 + GAP + 100);
        assert!((art.part.aspect - 0.5).abs() < 0.01);
        assert!((logo.aspect - 4.0).abs() < 0.05);
        assert!(background.region[3] < art.part.region[1]);
        assert!(art.part.region[3] < logo.region[1]);
        assert_eq!(atlas.rgba.len(), (atlas.size.0 * atlas.size.1 * 4) as usize);
        // The first pixel is the background colour.
        assert_eq!(&atlas.rgba[..4], &[20, 30, 40, 255]);
    }

    #[test]
    fn placed_figures_replace_the_art_and_are_mirrored() {
        let theme = mako_mods::Theme {
            name: "Figures".into(),
            author: None,
            description: None,
            tags: Vec::new(),
            launcher: Some(mako_mods::LauncherTheme {
                art: Some(mako_mods::LauncherArt {
                    file: "a.png".into(),
                    side: ArtSide::Left,
                    scale: 1.0,
                    opacity: 1.0,
                }),
                figures: vec![
                    mako_mods::LauncherFigure {
                        file: "a.png".into(),
                        x: 0.2,
                        y: 0.7,
                        height: 0.5,
                        opacity: 1.0,
                        flip: false,
                    },
                    mako_mods::LauncherFigure {
                        file: "a.png".into(),
                        x: 0.8,
                        y: 0.6,
                        height: 0.25,
                        opacity: 0.5,
                        flip: true,
                    },
                ],
                ..mako_mods::LauncherTheme::default()
            }),
            menu_theme: None,
            wallpaper: None,
            accent: None,
            panel_opacity: None,
            crosshair: None,
            hud: None,
        };
        // Left half red, right half blue, so the mirrored copy starts blue.
        let half = image::RgbaImage::from_fn(40, 80, |x, _| {
            if x < 20 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 255, 255])
            }
        });
        let mut bytes = Vec::new();
        half.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        let assets = BTreeMap::from([("a.png".to_owned(), bytes)]);
        let file = theme.to_file_bytes_with_assets(&assets).unwrap();
        let (shown, atlas) = build(
            &ThemeBundle::from_bytes(file).unwrap(),
            (512, 256),
            false,
            true,
        )
        .unwrap();
        assert!(shown.art.is_none());
        assert_eq!(shown.figures.len(), 2);
        let (plain, flipped) = (shown.figures[0], shown.figures[1]);
        assert!((plain.part.aspect - 0.5).abs() < 0.05);
        assert!((flipped.opacity - 0.5).abs() < 1e-6);
        let pixel = |part: Part| {
            let x = (part.region[0] * atlas.size.0 as f32).ceil() as usize;
            let y = (part.region[1] * atlas.size.1 as f32).ceil() as usize;
            let at = (y * atlas.size.0 as usize + x) * 4;
            [atlas.rgba[at], atlas.rgba[at + 2]]
        };
        assert_eq!(pixel(plain.part), [255, 0]);
        assert_eq!(pixel(flipped.part), [0, 255]);
        // In game (the soft picture) no figures are drawn.
        let soft = build(
            &ThemeBundle::from_bytes(theme.to_file_bytes_with_assets(&assets).unwrap()).unwrap(),
            (512, 256),
            true,
            true,
        )
        .unwrap()
        .0;
        assert!(soft.figures.is_empty());
    }

    #[test]
    fn text_is_light_on_dark_pictures_and_dark_on_light_ones() {
        let area = Area {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 100.0,
        };
        let (dark, _) = build(&bundle([15, 15, 20, 255], None), (800, 450), false, true).unwrap();
        assert_eq!(dark.ink(800.0, 450.0, area).color, LIGHT_TEXT);
        let (light, _) =
            build(&bundle([250, 250, 245, 255], None), (800, 450), false, true).unwrap();
        assert_eq!(light.ink(800.0, 450.0, area).color, DARK_TEXT);
        // The theme's own colour is kept, with the scrim it needs.
        let (custom, _) = build(
            &bundle([250, 250, 245, 255], Some(0xffffff)),
            (800, 450),
            false,
            true,
        )
        .unwrap();
        let ink = custom.ink(800.0, 450.0, area);
        assert_eq!(ink.color, 0xffffff);
        assert!(ink.scrim > 0.0);
    }

    #[test]
    fn a_theme_with_variants_shows_the_one_its_mode_picks() {
        use mako_mods::{LauncherBackground, LauncherVariant, LauncherVariants, SchemeMode};
        let area = Area {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 100.0,
        };
        let day = LauncherVariant {
            background: Some(LauncherBackground {
                kind: BackgroundKind::Image,
                file: Some("day.png".into()),
            }),
            ..LauncherVariant::default()
        };
        let make = |mode| {
            let mut theme = bundle([15, 15, 20, 255], None).theme().clone();
            let mut launcher = theme.launcher().unwrap().clone();
            launcher.variants = Some(LauncherVariants {
                mode,
                light: day.clone(),
                dark: LauncherVariant::default(),
            });
            theme.launcher = Some(launcher);
            let mut assets = BTreeMap::new();
            assets.insert(
                "background.png".to_owned(),
                png(1600, 900, [15, 15, 20, 255]),
            );
            assets.insert("day.png".to_owned(), png(1600, 900, [250, 250, 245, 255]));
            assets.insert("figure.png".to_owned(), png(300, 600, [10, 200, 10, 128]));
            assets.insert("logo.png".to_owned(), png(400, 100, [200, 10, 10, 255]));
            ThemeBundle::from_bytes(theme.to_file_bytes_with_assets(&assets).unwrap()).unwrap()
        };
        let ink = |mode, system_dark| {
            let (shown, _) = build(&make(mode), (800, 450), false, system_dark).unwrap();
            shown.ink(800.0, 450.0, area).color
        };
        assert_eq!(ink(SchemeMode::System, true), LIGHT_TEXT);
        assert_eq!(ink(SchemeMode::System, false), DARK_TEXT);
        assert_eq!(ink(SchemeMode::Light, true), DARK_TEXT);
        assert_eq!(ink(SchemeMode::Dark, false), LIGHT_TEXT);
    }

    #[test]
    fn the_logo_stays_light_and_gets_a_dark_backing_on_light_pictures() {
        let area = Area {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 100.0,
        };
        let (light, _) =
            build(&bundle([250, 250, 245, 255], None), (800, 450), false, true).unwrap();
        let ink = light.light_ink(800.0, 450.0, area);
        assert_eq!((ink.color, ink.dark), (LIGHT_TEXT, false));
        assert!(ink.scrim > 0.5);
        let (dark, _) = build(&bundle([15, 15, 20, 255], None), (800, 450), false, true).unwrap();
        assert_eq!(dark.light_ink(800.0, 450.0, area).scrim, 0.0);
    }

    #[test]
    fn the_soft_picture_has_only_the_background() {
        let (shown, atlas) =
            build(&bundle([20, 30, 40, 255], None), (1920, 1080), true, true).unwrap();
        assert!(shown.grid.is_none());
        assert!(shown.art.is_none() && shown.logo.is_none());
        assert!(atlas.size.0 <= 480);
    }

    #[test]
    fn window_sizes_are_bucketed_and_capped() {
        assert_eq!(bucket((1, 1)), (256, 256));
        assert_eq!(bucket((1920, 1080)), (2048, 1280));
        assert_eq!(bucket((9000, 9000)), MAX_BACKGROUND);
    }

    #[test]
    fn an_empty_theme_packs_one_clear_pixel() {
        let (picture, regions) = pack(&[]).unwrap();
        assert_eq!(picture.size, (1, 1));
        assert!(regions.is_empty());
    }
}
