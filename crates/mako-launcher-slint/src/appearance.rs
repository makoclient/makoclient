//! The launcher's look: the colours of the active `.makotheme` (`Look`), the installed themes (`themes` folder
//! next to the launcher config), importing a theme from a file or a `MAKO1.` code, and putting a theme on screen.
//!
//! Everything that touches the disk or decodes a picture runs on a worker thread; the main thread only copies
//! finished values into the `Theme` and `ThemeArt` globals. Nothing here runs per frame.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};

use mako_launcher_core::preferences::Preferences;
use mako_launcher_core::servers::game_config_dir;
use mako_mods::active_theme::{Choice, Watched};
use mako_mods::{
    GameTheme, LauncherTheme, MAX_FILE_BYTES, THEME_CODE_PREFIX, THEME_FILE_EXTENSION,
    Theme as ModTheme, ThemeBundle,
};
use slint::{Color, ComponentHandle, Weak};

use crate::builtin_themes::{self, Builtin};
use crate::theme_art;
use crate::ui::{AppWindow, Theme, UiSound};
use crate::ui_sound::{Cue, UiSounds};

/// The folder (inside the launcher config folder) that holds the installed themes.
pub const THEMES_DIR: &str = "themes";
/// The theme a developer can force from the shell, as in #299. It shows when no theme is chosen.
const ENV: &str = "MAKO_LAUNCHER_THEME";
/// How many installed themes the picker lists.
const MAX_LISTED: usize = 64;
const MAX_SLUG_CHARS: usize = 32;
/// How often the window looks for a theme saved or picked by another process.
const WATCH_EVERY: std::time::Duration = std::time::Duration::from_secs(1);
/// How long the window waits for the chosen theme before it opens with the default look.
const FIRST_FRAME_WAIT: std::time::Duration = std::time::Duration::from_millis(60);

/// The system's colour scheme, for themes with light and dark variants. Dark until the window says otherwise
/// (the compiled-in look is dark). `MAKO_LAUNCHER_SCHEME=light|dark` forces it, for tests and screenshots.
static SYSTEM_DARK: AtomicBool = AtomicBool::new(true);

pub fn system_dark() -> bool {
    SYSTEM_DARK.load(Ordering::Relaxed)
}

/// Sets the system's colour scheme; true when it changed.
pub fn set_system_dark(dark: bool) -> bool {
    SYSTEM_DARK.swap(dark, Ordering::Relaxed) != dark
}

/// The launcher palette and shape as plain numbers. `Look::default()` is the look compiled into `ui/theme.slint`
/// (a test compares the two); `Look::from_theme` lays a theme's fields over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub bg: u32,
    pub text: u32,
    pub soft: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_bright: u32,
    pub accent_deep: u32,
    pub accent_muted: u32,
    pub accent_low: u32,
    pub accent_shade: u32,
    pub run_top: u32,
    pub run_bottom: u32,
    pub start_top: u32,
    pub start_bottom: u32,
    pub banner_top: u32,
    pub banner_mid: u32,
    pub bad: u32,
    pub bad_soft: u32,
    pub surface: u32,
    pub surface_2: u32,
    pub surface_3: u32,
    pub surface_hover: u32,
    pub surface_hover_2: u32,
    /// Opacity of the three surface colours, 255 is solid.
    pub panel_alpha: u8,
    pub radius: f32,
    pub radius_lg: f32,
    /// `(from, to, angle in degrees)` of a gradient over the window background.
    pub gradient: Option<(u32, u32, f32)>,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            bg: 0x07090d,
            text: 0xeef4fa,
            soft: 0xb8c4d6,
            muted: 0x7b889c,
            accent: mako_mods::BRAND_BLUE,
            accent_hover: 0x2382d7,
            accent_bright: mako_mods::BRAND_LIGHT_BLUE,
            accent_deep: 0x0965b7,
            accent_muted: 0x173e64,
            accent_low: 0x0b4a86,
            accent_shade: 0x022349,
            run_top: 0x17406b,
            run_bottom: 0x11314f,
            start_top: 0x1477c6,
            start_bottom: 0x0f5fa6,
            banner_top: 0x0a2c5a,
            banner_mid: 0x0b1d3a,
            bad: 0xff6b78,
            bad_soft: 0xffc4ca,
            surface: 0x0e1116,
            surface_2: 0x151a21,
            surface_3: 0x1c232c,
            surface_hover: 0x26303c,
            surface_hover_2: 0x1a2029,
            panel_alpha: 255,
            radius: 10.0,
            radius_lg: 14.0,
            gradient: None,
        }
    }
}

fn channels(rgb: u32) -> [f32; 3] {
    [
        ((rgb >> 16) & 0xff) as f32,
        ((rgb >> 8) & 0xff) as f32,
        (rgb & 0xff) as f32,
    ]
}

/// `from` moved `t` (0 to 1) of the way to `to`.
fn mix(from: u32, to: u32, t: f32) -> u32 {
    let (a, b) = (channels(from), channels(to));
    let part = |i: usize| (a[i] + (b[i] - a[i]) * t).round().clamp(0.0, 255.0) as u32;
    (part(0) << 16) | (part(1) << 8) | part(2)
}

impl Look {
    pub fn from_theme(theme: &LauncherTheme) -> Self {
        let mut look = Self::default();
        let palette = &theme.palette;
        if let Some(bg) = palette.bg {
            look.bg = bg;
        }
        if palette.text.is_some() || palette.text_dim.is_some() {
            look.text = palette.text.unwrap_or(look.text);
            look.muted = palette.text_dim.unwrap_or(look.muted);
            look.soft = mix(look.muted, look.text, 0.56);
        }
        // A card colour (`components.card.bg`) is the surface colour, and wins over the palette's.
        let surface = theme.parts.card.bg.or(palette.surface);
        if surface.is_some() || palette.surface_hover.is_some() {
            look.surface = surface.unwrap_or(look.surface);
            look.surface_hover = palette
                .surface_hover
                .unwrap_or_else(|| mix(look.surface, 0xffffff, 0.12));
            look.surface_2 = mix(look.surface, look.surface_hover, 0.29);
            look.surface_3 = mix(look.surface, look.surface_hover, 0.58);
            look.surface_hover_2 = mix(look.surface, look.surface_hover, 0.5);
        }
        if let Some(accent) = palette.accent {
            look.accent = accent;
            look.accent_hover = mix(accent, 0xffffff, 0.1);
            look.accent_bright = mix(accent, 0xffffff, 0.34);
            look.accent_deep = mix(accent, 0x000000, 0.13);
            look.accent_muted = mix(look.accent_deep, look.bg, 0.45);
            look.accent_low = mix(look.accent_deep, look.bg, 0.35);
            look.accent_shade = mix(look.accent_deep, 0x000000, 0.63);
            look.run_top = mix(look.accent_deep, look.bg, 0.5);
            look.run_bottom = mix(look.accent_deep, look.bg, 0.65);
            look.start_top = mix(look.accent_deep, 0xffffff, 0.05);
            look.start_bottom = mix(look.accent_deep, 0x000000, 0.15);
            look.banner_top = mix(look.accent_deep, look.bg, 0.62);
            look.banner_mid = mix(look.accent_deep, look.bg, 0.78);
        }
        look.accent_hover = palette.accent_hover.unwrap_or(look.accent_hover);
        look.accent_bright = palette.accent_bright.unwrap_or(look.accent_bright);
        if let Some(danger) = palette.danger {
            look.bad = danger;
            look.bad_soft = mix(danger, 0xffffff, 0.6);
        }
        if let Some(opacity) = theme.panel_opacity.or(theme.parts.card.opacity) {
            look.panel_alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        if let Some(radius) = theme.corner_radius {
            look.radius = radius;
            look.radius_lg = look.radius * 1.4;
        }
        if let Some(radius) = theme.parts.card.radius {
            look.radius_lg = radius;
        }
        look.gradient = theme
            .gradient
            .map(|gradient| (gradient.from, gradient.to, gradient.angle_deg));
        look
    }

    /// The colours by the name of their `Theme` property in `ui/theme.slint`.
    #[cfg(test)]
    fn named(&self) -> Vec<(&'static str, u32)> {
        vec![
            ("bg", self.bg),
            ("text", self.text),
            ("soft", self.soft),
            ("muted", self.muted),
            ("accent", self.accent),
            ("accent-hover", self.accent_hover),
            ("accent-bright", self.accent_bright),
            ("accent-deep", self.accent_deep),
            ("accent-muted", self.accent_muted),
            ("accent-low", self.accent_low),
            ("accent-shade", self.accent_shade),
            ("run-top", self.run_top),
            ("run-bottom", self.run_bottom),
            ("start-top", self.start_top),
            ("start-bottom", self.start_bottom),
            ("banner-top", self.banner_top),
            ("banner-mid", self.banner_mid),
            ("bad", self.bad),
            ("bad-soft", self.bad_soft),
            ("surface", self.surface),
            ("surface-2", self.surface_2),
            ("surface-3", self.surface_3),
            ("surface-hover", self.surface_hover),
            ("surface-hover-2", self.surface_hover_2),
        ]
    }

    /// Copies the look into the window's `Theme` global. Main thread only.
    pub fn apply(&self, app: &AppWindow) {
        let theme = app.global::<Theme>();
        let solid = |rgb: u32| Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        let panel = |rgb: u32| {
            Color::from_argb_u8(
                self.panel_alpha,
                (rgb >> 16) as u8,
                (rgb >> 8) as u8,
                rgb as u8,
            )
        };
        theme.set_bg(solid(self.bg));
        theme.set_text(solid(self.text));
        theme.set_soft(solid(self.soft));
        theme.set_muted(solid(self.muted));
        theme.set_accent(solid(self.accent));
        theme.set_accent_hover(solid(self.accent_hover));
        theme.set_accent_bright(solid(self.accent_bright));
        theme.set_accent_deep(solid(self.accent_deep));
        theme.set_accent_muted(solid(self.accent_muted));
        theme.set_accent_low(solid(self.accent_low));
        theme.set_accent_shade(solid(self.accent_shade));
        let (mark_shade, mark_word) = mako_mods::logo_colors(self.accent);
        theme.set_mark_shade(solid(mark_shade));
        theme.set_mark_word(solid(mark_word));
        theme.set_run_top(solid(self.run_top));
        theme.set_run_bottom(solid(self.run_bottom));
        theme.set_start_top(solid(self.start_top));
        theme.set_start_bottom(solid(self.start_bottom));
        theme.set_banner_top(solid(self.banner_top));
        theme.set_banner_mid(solid(self.banner_mid));
        theme.set_bad(solid(self.bad));
        theme.set_bad_soft(solid(self.bad_soft));
        theme.set_surface(panel(self.surface));
        theme.set_surface_2(panel(self.surface_2));
        theme.set_surface_3(panel(self.surface_3));
        theme.set_surface_hover(solid(self.surface_hover));
        theme.set_surface_hover_2(solid(self.surface_hover_2));
        theme.set_radius(self.radius);
        theme.set_radius_lg(self.radius_lg);
        match self.gradient {
            Some((from, to, angle)) => {
                theme.set_gradient_from(solid(from));
                theme.set_gradient_to(solid(to));
                theme.set_gradient_angle(angle);
                theme.set_has_gradient(true);
            }
            None => theme.set_has_gradient(false),
        }
    }
}

/// A small picture of a theme's background for the picker's cards.
#[derive(Clone)]
pub struct Thumb(pub slint::SharedPixelBuffer<slint::Rgba8Pixel>);

impl PartialEq for Thumb {
    fn eq(&self, other: &Self) -> bool {
        self.0.width() == other.0.width()
            && self.0.height() == other.0.height()
            && self.0.as_bytes() == other.0.as_bytes()
    }
}

impl Eq for Thumb {}

impl std::fmt::Debug for Thumb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Thumb({}x{})", self.0.width(), self.0.height())
    }
}

/// What a theme's card shows: its window, surface and accent colours and, when it has one, its background picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub bg: u32,
    pub surface: u32,
    pub accent: u32,
    pub thumb: Option<Thumb>,
}

impl Default for Preview {
    /// The default look.
    fn default() -> Self {
        let look = Look::default();
        Self {
            bg: look.bg,
            surface: look.surface,
            accent: look.accent,
            thumb: None,
        }
    }
}

/// One installed theme, as the picker lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeEntry {
    /// The file name inside the `themes` folder.
    pub id: String,
    pub name: String,
    pub author: Option<String>,
    pub tags: Vec<String>,
    pub preview: Preview,
}

impl ThemeEntry {
    pub fn label(&self) -> String {
        match &self.author {
            Some(author) => format!("{} by {author}", self.name),
            None => self.name.clone(),
        }
    }

    /// The line under the picker: author and tags of the chosen theme.
    pub fn detail(&self) -> String {
        let mut parts = Vec::new();
        if let Some(author) = &self.author {
            parts.push(format!("by {author}"));
        }
        if !self.tags.is_empty() {
            parts.push(self.tags.join(", "));
        }
        parts.join(" · ")
    }

    fn from_bundle(id: String, bundle: &ThemeBundle) -> Option<Self> {
        let theme = bundle.theme();
        let look = Look::from_theme(&theme_art::scheme_of(theme.launcher()?, None));
        Some(Self {
            id,
            name: theme.name.clone(),
            author: theme.author.clone(),
            tags: theme.tags.clone(),
            preview: Preview {
                bg: look.bg,
                surface: look.surface,
                accent: look.accent,
                thumb: theme_art::thumbnail(bundle).map(Thumb),
            },
        })
    }

    fn builtin(builtin: &Builtin) -> Option<Self> {
        let mut entry = Self::from_bundle(builtin.id.to_owned(), &builtin.bundle()?)?;
        builtin.name.clone_into(&mut entry.name);
        entry.author = None;
        entry.tags.clear();
        Some(entry)
    }
}

pub fn builtin_entries() -> impl Iterator<Item = ThemeEntry> {
    builtin_themes::ALL.iter().filter_map(ThemeEntry::builtin)
}

/// What a choice puts on the window. `game` is the game's theme while "Match game theme" is on: with Default or
/// a built-in theme chosen the launcher shows the built-in theme of the game's menu theme, and with a theme of
/// the player's own it keeps its pictures and sounds and takes the game's colours.
pub fn compose(
    chosen: Option<&str>,
    path: Option<&Path>,
    game: Option<GameTheme>,
    cache: &theme_art::PictureCache,
) -> theme_art::Loaded {
    let picked = chosen.and_then(builtin_themes::by_id);
    let matched = game.filter(|_| picked.is_some() || (chosen.is_none() && path.is_none()));
    let builtin = match matched {
        Some(game) => builtin_themes::of(game.menu_theme),
        None => picked,
    };
    if let Some(bundle) = builtin.and_then(Builtin::bundle)
        && let Some(mut loaded) = theme_art::from_bundle(&bundle, cache)
    {
        if let Some(game) = matched
            && let Some(launcher) = bundle.theme().launcher()
        {
            let mut launcher = theme_art::scheme_of(launcher, None);
            game.tint(&mut launcher.palette);
            loaded.look = Look::from_theme(&launcher);
        }
        return loaded;
    }
    let mut loaded = path
        .and_then(|path| theme_art::load(path, cache))
        .unwrap_or_default();
    if let Some(game) = game {
        loaded.look = Look::from_theme(&game.launcher());
    }
    loaded
}

/// The game shows the launcher's chosen theme from the themes folder, so a chosen built-in theme is put there.
fn install_builtin(themes_dir: &Path, builtin: &Builtin) {
    if fs::read(themes_dir.join(builtin.id)).ok().as_deref() != Some(builtin.bytes)
        && let Err(error) = write_theme(themes_dir, builtin.id, builtin.bytes)
    {
        log::warn!("could not write the theme {}: {error}", builtin.id);
    }
}

/// A file name that is safe to join onto the themes folder.
fn id_valid(id: &str) -> bool {
    let extension = format!(".{THEME_FILE_EXTENSION}");
    id.len() > extension.len()
        && id.ends_with(&extension)
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && !id.contains("..")
}

/// The themes in the folder that have a launcher section, by name. Reads every file: call off the main thread.
pub fn list_themes(themes_dir: &Path) -> Vec<ThemeEntry> {
    let Ok(read) = fs::read_dir(themes_dir) else {
        return Vec::new();
    };
    let mut entries: Vec<ThemeEntry> = read
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let id = entry.file_name().into_string().ok()?;
            if !id_valid(&id) || !entry.file_type().ok()?.is_file() {
                return None;
            }
            let bundle = ThemeBundle::load_file(&entry.path()).ok()?;
            ThemeEntry::from_bundle(id, &bundle)
        })
        .take(MAX_LISTED)
        .collect();
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    entries
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    // Letters outside ASCII cannot be in a file name here: a short hash of the name keeps "夕焼け" and "朝焼け",
    // "Léto" and "Leto" apart.
    let mut dropped = false;
    let lower: String = name.chars().flat_map(char::to_lowercase).collect();
    for c in lower.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        dropped |= !c.is_ascii() && c.is_alphanumeric();
    }
    let out: String = out
        .trim_end_matches('-')
        .chars()
        .take(MAX_SLUG_CHARS)
        .collect();
    let out = out.trim_end_matches('-');
    let base = if out.is_empty() { "theme" } else { out };
    if dropped {
        // FNV-1a: stable between runs and versions, unlike the std hasher.
        let hash = lower.bytes().fold(0x811c_9dc5_u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
        });
        format!("{base}-{hash:08x}")
    } else {
        base.into()
    }
}

/// A theme file name for `name` that no installed file uses yet: `sunset.makotheme`, else `sunset-2.makotheme`.
fn free_id(themes_dir: &Path, name: &str) -> String {
    let base = slug(name);
    let id = format!("{base}.{THEME_FILE_EXTENSION}");
    let free = |id: &str| !themes_dir.join(id).exists() && builtin_themes::by_id(id).is_none();
    if free(&id) {
        return id;
    }
    (2..)
        .map(|n| format!("{base}-{n}.{THEME_FILE_EXTENSION}"))
        .find(|id| free(id))
        .unwrap_or(id)
}

/// `~/x` and `~` to the home folder; quotes around a pasted path are dropped.
pub fn expand_path(input: &str, home: Option<&Path>) -> PathBuf {
    let text = input.trim().trim_matches(|c| c == '"' || c == '\'');
    if text == "~" {
        return home.map_or_else(|| PathBuf::from(text), Path::to_path_buf);
    }
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\"))
        && let Some(home) = home
    {
        return home.join(rest);
    }
    PathBuf::from(text)
}

/// Adds a theme to the themes folder from a typed path to a `.makotheme` file or a pasted `MAKO1.` code. The
/// theme is fully checked first and must have a launcher section.
pub fn import_theme(
    themes_dir: &Path,
    input: &str,
    home: Option<&Path>,
) -> Result<ThemeEntry, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Type the path of a .makotheme file or paste a MAKO1. code.".into());
    }
    let bytes = if input.starts_with(THEME_CODE_PREFIX) {
        let theme = ModTheme::from_code(input).map_err(|error| format!("{error}."))?;
        theme.to_file_bytes().map_err(|error| format!("{error}."))?
    } else {
        let path = expand_path(input, home);
        let meta = fs::metadata(&path)
            .ok()
            .filter(fs::Metadata::is_file)
            .ok_or("There is no file at that path.")?;
        if meta.len() > MAX_FILE_BYTES {
            return Err("That theme file is too large.".into());
        }
        fs::read(&path).map_err(|_| "That file could not be read.".to_string())?
    };
    let bundle = ThemeBundle::from_bytes(bytes.clone())
        .map_err(|error| format!("That is not a valid theme: {error}."))?;
    let (bytes, bundle) = without_metadata(bytes, bundle)?;
    let mut id = format!("{}.{THEME_FILE_EXTENSION}", slug(&bundle.theme().name));
    if builtin_themes::by_id(&id).is_some() {
        id = free_id(themes_dir, &bundle.theme().name);
    }
    let entry =
        ThemeEntry::from_bundle(id, &bundle).ok_or("That theme has nothing for the launcher.")?;
    write_theme(themes_dir, &entry.id, &bytes).map_err(|_| "Could not save the theme.")?;
    Ok(entry)
}

/// A theme from someone else keeps no picture metadata: each picture is cleaned like the Theme Studio's
/// (`picture_clean`: EXIF, XMP and text removed, turned upright, at most 2560x1440) and the file is written
/// again. A theme without pictures stays as it is.
fn without_metadata(bytes: Vec<u8>, bundle: ThemeBundle) -> Result<(Vec<u8>, ThemeBundle), String> {
    let refs = bundle.theme().asset_refs();
    if !refs.iter().any(|(kind, _)| kind.is_picture()) {
        return Ok((bytes, bundle));
    }
    let mut assets = std::collections::BTreeMap::new();
    for (kind, name) in refs {
        let asset = bundle
            .asset(name)
            .map_err(|error| format!("That is not a valid theme: {error}."))?;
        let asset = if kind.is_picture() {
            crate::picture_clean::clean(&asset)
                .map_err(|error| format!("The picture \"{name}\" in that theme: {error}"))?
        } else {
            asset
        };
        assets.insert(name.to_owned(), asset);
    }
    let cleaned = bundle
        .theme()
        .to_file_bytes_with_assets(&assets)
        .map_err(|error| format!("That is not a valid theme: {error}."))?;
    let bundle = ThemeBundle::from_bytes(cleaned.clone())
        .map_err(|error| format!("That is not a valid theme: {error}."))?;
    Ok((cleaned, bundle))
}

pub fn write_theme(themes_dir: &Path, id: &str, bytes: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(themes_dir)?;
    let temp = themes_dir.join(format!(".{id}.tmp"));
    let result = fs::File::create(&temp)
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()))
        .and_then(|()| fs::rename(&temp, themes_dir.join(id)));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Puts themes on the window. One per launcher, shared with the Settings page.
pub struct Appearance {
    config_dir: PathBuf,
    themes_dir: PathBuf,
    window: Weak<AppWindow>,
    /// Counts the loads: a slow load that was overtaken by a newer choice is dropped.
    generation: Arc<AtomicU64>,
    sounds: Arc<UiSounds>,
    /// The theme choice on screen, so the game's look can be laid over it again.
    chosen: Mutex<Option<String>>,
    match_game: AtomicBool,
    /// Decoded pictures of the theme on screen, so showing it again (or a preview that changed no picture)
    /// decodes nothing.
    cache: Arc<theme_art::PictureCache>,
    /// The newest preview waiting for the preview worker (older ones are dropped, only the last edit counts).
    waiting_preview: Arc<Mutex<Option<WaitingPreview>>>,
    preview_worker_running: Arc<AtomicBool>,
    /// A preview of the theme editor's draft is on screen: a theme file that changes elsewhere must not
    /// replace it.
    previewing: AtomicBool,
}

/// A draft waiting for the preview worker: its generation, the theme and the variant to show (`None`: by mode).
type WaitingPreview = (u64, ThemeBundle, Option<bool>);

static CURRENT: OnceLock<Arc<Appearance>> = OnceLock::new();

/// The game has closed and the launcher window is back: show the theme the game uses now.
pub fn game_exited() {
    if let Some(appearance) = CURRENT.get() {
        appearance.reload_game_theme();
    }
}

/// Connects the window to the themes. Call once on the main thread. The theme, light mode, matching the game and
/// the sound volume come from the preferences; with nothing chosen (and no `MAKO_LAUNCHER_THEME`, no matching)
/// the compiled-in look stays and nothing loads.
pub fn attach(app: &AppWindow, config_dir: &Path, preferences: &Preferences) -> Arc<Appearance> {
    let chosen = preferences.launcher_theme.as_deref();
    let light = preferences.light_launcher;
    let sounds = UiSounds::new(light, preferences.sound_volume);
    let cues = app.global::<UiSound>();
    cues.on_click({
        let sounds = sounds.clone();
        move || sounds.play(Cue::Click)
    });
    cues.on_hover({
        let sounds = sounds.clone();
        move || sounds.play(Cue::Hover)
    });
    let appearance = Arc::new(Appearance {
        config_dir: config_dir.to_path_buf(),
        themes_dir: config_dir.join(THEMES_DIR),
        window: app.as_weak(),
        generation: Arc::new(AtomicU64::new(0)),
        sounds,
        chosen: Mutex::new(None),
        match_game: AtomicBool::new(preferences.match_game_theme),
        cache: Arc::default(),
        waiting_preview: Arc::default(),
        preview_worker_running: Arc::default(),
        previewing: AtomicBool::new(false),
    });
    let _ = CURRENT.set(appearance.clone());
    follow_system_scheme(app, &appearance);
    app.global::<Theme>().set_light(light);
    if chosen.is_some() || preferences.match_game_theme || std::env::var_os(ENV).is_some() {
        appearance.load_chosen(chosen, Some(FIRST_FRAME_WAIT));
    } else {
        crate::startup::theme_ready(app);
    }
    appearance
}

fn put_on(app: &AppWindow, sounds: &Arc<UiSounds>, mut loaded: theme_art::Loaded) {
    sounds.set_sounds(loaded.sounds.take());
    loaded.look.apply(app);
    theme_art::apply(app, loaded);
    crate::startup::theme_ready(app);
}

/// Follows the operating system's light or dark setting live: the window's `ThemeChanged` event, and once
/// shortly after start (winit reports the setting only when the window is shown).
fn follow_system_scheme(app: &AppWindow, appearance: &Arc<Appearance>) {
    use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
    match std::env::var("MAKO_LAUNCHER_SCHEME").as_deref() {
        Ok("light") => {
            set_system_dark(false);
            return;
        }
        Ok("dark") => {
            set_system_dark(true);
            return;
        }
        _ => {}
    }
    let weak = Arc::downgrade(appearance);
    app.window().on_winit_window_event({
        let weak = weak.clone();
        move |_, event| {
            match event {
                winit::event::WindowEvent::ThemeChanged(theme) => {
                    if let Some(appearance) = weak.upgrade() {
                        appearance.set_system_scheme(*theme == winit::window::Theme::Dark);
                    }
                }
                // The once-a-second watch puts the scene to sleep; waking it must not wait for that.
                winit::event::WindowEvent::Focused(true) => {
                    if let Some(app) = weak.upgrade().and_then(|a| a.window.upgrade()) {
                        app.global::<crate::ui::PlayState>().set_scene_awake(true);
                    }
                    crate::pages::warm_sign_in();
                }
                _ => {}
            }
            EventResult::Propagate
        }
    });
    let window = app.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(400), move || {
        let theme = window
            .upgrade()
            .and_then(|app| app.window().with_winit_window(|window| window.theme()))
            .flatten();
        if let (Some(theme), Some(appearance)) = (theme, weak.upgrade()) {
            appearance.set_system_scheme(theme == winit::window::Theme::Dark);
        }
    });
}

impl Appearance {
    /// The file behind a choice: an installed theme, the old `launcher.makotheme` in the config folder, or, for
    /// "Default", the file `MAKO_LAUNCHER_THEME` names (a developer override).
    fn path_for(&self, chosen: Option<&str>) -> Option<PathBuf> {
        let Some(id) = chosen else {
            return std::env::var_os(ENV).map(PathBuf::from);
        };
        if !id_valid(id) {
            return None;
        }
        let installed = self.themes_dir.join(id);
        if installed.is_file() {
            return Some(installed);
        }
        (id == theme_art::FILE_NAME).then(|| self.config_dir.join(id))
    }

    /// The file of an installed theme, by its id.
    pub fn file_of(&self, id: &str) -> Option<PathBuf> {
        self.path_for(Some(id))
    }

    /// The file of the chosen installed theme, to open it in the Theme Studio. `None` for the default look.
    pub fn chosen_file(&self) -> Option<PathBuf> {
        let chosen = self.chosen.lock().ok()?.clone()?;
        if builtin_themes::by_id(&chosen).is_some() {
            return None;
        }
        Some(self.themes_dir.join(chosen)).filter(|path| path.is_file())
    }

    /// Shows a theme now: loads it on a worker thread and swaps it in. `None` is the default look. A theme that
    /// cannot be read also gives the default look. A load that a newer choice overtook is dropped.
    pub fn select(&self, chosen: Option<&str>) {
        self.load_chosen(chosen, None);
    }

    /// [`Self::select`], but a theme that loads within `wait` is on the window when this returns, so the default
    /// look and its pictures are not drawn first. Main thread only, unless `wait` is `None`.
    fn load_chosen(&self, chosen: Option<&str>, wait: Option<std::time::Duration>) {
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.previewing.store(false, Ordering::Release);
        let latest = self.generation.clone();
        let cache = self.cache.clone();
        let path = self.path_for(chosen);
        if let Ok(mut shown) = self.chosen.lock() {
            *shown = chosen.map(str::to_owned);
        }
        let game = self.match_game.load(Ordering::Acquire);
        let themes_dir = self.themes_dir.clone();
        let chosen = chosen.map(str::to_owned);
        let window = self.window.clone();
        let sounds = self.sounds.clone();
        let (hand, taken) = wait
            .map(|wait| {
                let (hand, taken) = mpsc::sync_channel(0);
                (hand, (taken, wait))
            })
            .unzip();
        std::thread::spawn(move || {
            let chosen = chosen.as_deref();
            if let Some(builtin) = chosen.and_then(builtin_themes::by_id) {
                install_builtin(&themes_dir, builtin);
            }
            let game = game
                .then(|| game_config_dir().and_then(|dir| GameTheme::read(&dir)))
                .flatten();
            let mut loaded = compose(chosen, path.as_deref(), game, &cache);
            if let Some(hand) = hand {
                match hand.send(loaded) {
                    Ok(()) => return,
                    Err(mpsc::SendError(late)) => loaded = late,
                }
            }
            let _ = window.upgrade_in_event_loop(move |app| {
                if latest.load(Ordering::Acquire) == generation {
                    put_on(&app, &sounds, loaded);
                }
            });
        });
        if let Some((taken, wait)) = taken
            && let Ok(loaded) = taken.recv_timeout(wait)
            && let Some(app) = self.window.upgrade()
        {
            put_on(&app, &self.sounds, loaded);
        }
    }

    /// Plays one of the shown theme's sounds once (the Studio's test buttons). Silent in light mode or at
    /// volume 0, like the real sounds.
    pub fn test_sound(&self, cue: Cue) {
        self.sounds.play(cue);
    }

    /// The system's colour scheme changed (or was first read): a theme with variants shows the other one now.
    /// A draft in the Theme Studio shows the variant being edited, so it stays.
    pub fn set_system_scheme(&self, dark: bool) {
        if set_system_dark(dark) && !self.previewing.load(Ordering::Acquire) {
            self.reload_game_theme();
        }
    }

    /// Light mode: no animated scene (and no particles or video in themes that have them).
    pub fn set_light(&self, light: bool) {
        self.sounds.set_light(light);
        let _ = self
            .window
            .upgrade_in_event_loop(move |app| app.global::<Theme>().set_light(light));
    }

    pub fn set_sound_volume(&self, volume: u8) {
        self.sounds.set_volume(volume);
    }

    /// Match game theme on or off: shows the look at once.
    pub fn set_match_game(&self, on: bool) {
        self.match_game.store(on, Ordering::Release);
        self.reload_game_theme();
    }

    /// Turns Match game theme off without showing anything new, because the caller shows a theme next. Returns
    /// whether it was on.
    pub fn stop_matching_game(&self) -> bool {
        self.match_game.swap(false, Ordering::AcqRel)
    }

    fn reload_game_theme(&self) {
        let chosen = self.chosen.lock().ok().and_then(|chosen| chosen.clone());
        self.select(chosen.as_deref());
    }

    /// The built-in themes, the installed ones and the old `launcher.makotheme` if it is there. Reads files.
    pub fn list(&self) -> Vec<ThemeEntry> {
        let mut entries: Vec<_> = builtin_entries().collect();
        entries.extend(
            list_themes(&self.themes_dir)
                .into_iter()
                .filter(|entry| builtin_themes::by_id(&entry.id).is_none()),
        );
        let legacy = self.config_dir.join(theme_art::FILE_NAME);
        if let Ok(bundle) = ThemeBundle::load_file(&legacy)
            && let Some(entry) = ThemeEntry::from_bundle(theme_art::FILE_NAME.to_owned(), &bundle)
        {
            entries.push(entry);
        }
        entries
    }

    pub fn import(&self, input: &str) -> Result<ThemeEntry, String> {
        import_theme(&self.themes_dir, input, dirs::home_dir().as_deref())
    }

    /// Shows a theme that is not installed yet (the theme editor's draft). `forced` shows the dark (`Some(true)`)
    /// or light variant of a theme that has both; `None` follows the theme's mode and the system. A newer choice or preview wins.
    /// Never waits: the newest draft goes to one worker thread, which decodes only what changed and hands the
    /// result to the window; drafts that were overtaken meanwhile are skipped.
    pub fn preview(&self, bundle: ThemeBundle, forced: Option<bool>) {
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.previewing.store(true, Ordering::Release);
        if let Ok(mut waiting) = self.waiting_preview.lock() {
            *waiting = Some((generation, bundle, forced));
        }
        if self.preview_worker_running.swap(true, Ordering::AcqRel) {
            return;
        }
        let waiting = self.waiting_preview.clone();
        let running = self.preview_worker_running.clone();
        let latest = self.generation.clone();
        let cache = self.cache.clone();
        let window = self.window.clone();
        let sounds = self.sounds.clone();
        std::thread::spawn(move || {
            loop {
                let next = waiting.lock().ok().and_then(|mut waiting| waiting.take());
                let Some((generation, bundle, forced)) = next else {
                    running.store(false, Ordering::Release);
                    // A draft that arrived between the empty look and the flag: take it again.
                    let again = waiting.lock().is_ok_and(|waiting| waiting.is_some());
                    if again && !running.swap(true, Ordering::AcqRel) {
                        continue;
                    }
                    return;
                };
                if latest.load(Ordering::Acquire) != generation {
                    continue;
                }
                let mut loaded =
                    theme_art::from_bundle_as(&bundle, &cache, forced).unwrap_or_default();
                let theme_sounds = loaded.sounds.take();
                let latest = latest.clone();
                let sounds = sounds.clone();
                let _ = window.upgrade_in_event_loop(move |app| {
                    if latest.load(Ordering::Acquire) == generation {
                        sounds.set_sounds(theme_sounds);
                        loaded.look.apply(&app);
                        theme_art::apply(&app, loaded);
                    }
                });
            }
        });
    }

    /// Shows the chosen theme again, after a preview.
    pub fn restore(&self) {
        self.reload_game_theme();
    }

    /// Follows changes made outside this window: once a second (on its own thread) it reads the theme choice in
    /// `preferences.json` and the chosen file's time and size. A choice another process saved (the pop-out
    /// Theme Studio) goes to `on_choice`, which adopts it; the chosen file written again is shown again. Nothing
    /// is decoded unless something changed.
    pub fn watch(self: &Arc<Self>, on_choice: impl Fn(Choice) + Send + 'static) {
        let appearance = Arc::downgrade(self);
        let dir = self.config_dir.clone();
        let _ = std::thread::Builder::new()
            .name("theme-watch".into())
            .spawn(move || {
                let mut last = Watched::read(&dir);
                loop {
                    crate::pages::awake::wait(WATCH_EVERY);
                    let Some(appearance) = appearance.upgrade() else {
                        return;
                    };
                    let now = Watched::read(&dir);
                    if now == last {
                        continue;
                    }
                    let picked = now.choice != last.choice;
                    last = now.clone();
                    let shown = (
                        appearance
                            .chosen
                            .lock()
                            .ok()
                            .and_then(|chosen| chosen.clone()),
                        appearance.match_game.load(Ordering::Acquire),
                    );
                    if picked && (now.choice.theme.clone(), now.choice.match_game) != shown {
                        on_choice(now.choice);
                    } else if !picked && !appearance.previewing.load(Ordering::Acquire) {
                        // Not while the studio shows a draft: the reload would wipe the preview.
                        appearance.reload_game_theme();
                    }
                }
            });
    }

    /// Shows a choice that was saved elsewhere, without saving it again.
    pub fn adopt(&self, choice: &Choice) {
        self.match_game.store(choice.match_game, Ordering::Release);
        if self.previewing.load(Ordering::Acquire) {
            // A draft is on screen: only remember the choice, so Close shows it again.
            if let Ok(mut shown) = self.chosen.lock() {
                *shown = choice.theme.clone();
            }
            return;
        }
        self.select(choice.theme.as_deref());
    }

    /// Installs a theme the editor made and returns its file name. The same name replaces the earlier file.
    /// Writes an edited theme over its own file, `id` (a plain `.makotheme` file name).
    pub fn install_as(&self, id: &str, bytes: &[u8]) -> std::io::Result<()> {
        if !mako_mods::active_theme::theme_id_valid(id) {
            return Err(std::io::Error::other("not a theme file name"));
        }
        write_theme(&self.themes_dir, id, bytes)
    }

    /// Installs a new theme under a file name no other theme uses.
    pub fn install(&self, name: &str, bytes: &[u8]) -> std::io::Result<String> {
        let id = free_id(&self.themes_dir, name);
        write_theme(&self.themes_dir, &id, bytes)?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_mods::MenuTheme;
    use mako_mods::active_theme::theme_id_valid;
    use mako_mods::{LauncherGradient, LauncherPalette};

    const THEME_SLINT: &str = include_str!("../ui/theme.slint");

    fn slint_default(name: &str) -> u32 {
        let marker = format!("property <color> {name}: #");
        let start = THEME_SLINT
            .find(&marker)
            .unwrap_or_else(|| panic!("no default for {name} in theme.slint"))
            + marker.len();
        u32::from_str_radix(&THEME_SLINT[start..start + 6], 16).expect("hex colour")
    }

    #[test]
    fn a_quick_theme_is_on_the_window_before_it_opens() {
        let show = crate::intro_tests::Show::open("signed-in");
        let dir = tempfile::tempdir().unwrap();
        let themes = dir.path().join(THEMES_DIR);
        fs::create_dir_all(&themes).unwrap();
        sample_theme("Pink", true)
            .save_file(&themes.join("pink.makotheme"))
            .unwrap();
        let appearance = attach(&show.app, dir.path(), &Preferences::default());
        let accent = || show.app.global::<Theme>().get_accent();
        let before = accent();
        appearance.load_chosen(
            Some("pink.makotheme"),
            Some(std::time::Duration::from_secs(30)),
        );
        assert_ne!(accent(), before);
        assert_eq!(accent(), Color::from_rgb_u8(0xe0, 0x50, 0x8a));
    }

    #[test]
    fn matching_the_game_shows_the_picture_of_its_menu_theme() {
        let cache = theme_art::PictureCache::default();
        let game = |menu_theme, accent| Some(GameTheme { menu_theme, accent });
        let accent = mako_mods::DEFAULT_ACCENT;
        for builtin in &builtin_themes::ALL {
            let picked = compose(Some(builtin.id), None, None, &cache);
            let matched = compose(None, None, game(builtin.preset, accent), &cache);
            assert!(picked.has_background(), "{}", builtin.id);
            assert!(matched.has_background(), "{}", builtin.id);
            assert_eq!(picked.look, matched.look);
        }
        let tinted = compose(None, None, game(MenuTheme::Winter, 0x123456), &cache);
        assert_eq!(tinted.look.accent, 0x123456);
        assert!(!compose(None, None, None, &cache).has_background());
    }

    #[test]
    fn a_new_theme_never_takes_an_existing_file() {
        let dir = std::env::temp_dir().join(format!("mako-free-id-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_id(&dir, "Sunset"), "sunset.makotheme");
        fs::write(dir.join("sunset.makotheme"), b"x").unwrap();
        assert_eq!(free_id(&dir, "Sunset"), "sunset-2.makotheme");
        fs::write(dir.join("sunset-2.makotheme"), b"x").unwrap();
        assert_eq!(free_id(&dir, "Sunset"), "sunset-3.makotheme");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_default_look_is_the_one_in_theme_slint() {
        for (name, value) in Look::default().named() {
            assert_eq!(value, slint_default(name), "{name}");
        }
        let look = Look::default();
        assert!(THEME_SLINT.contains("property <length> radius: 10px;"));
        assert!(THEME_SLINT.contains("property <length> radius-lg: 14px;"));
        assert_eq!((look.radius, look.radius_lg), (10.0, 14.0));
        assert_eq!(look.panel_alpha, 255);
        assert_eq!(look.gradient, None);
    }

    #[test]
    fn the_default_logo_colours_are_the_ones_in_theme_slint() {
        let (shade, word) = mako_mods::logo_colors(Look::default().accent);
        assert_eq!(shade, slint_default("mark-shade"));
        assert_eq!(word, slint_default("mark-word"));
    }

    #[test]
    fn an_empty_launcher_section_keeps_the_default_look() {
        assert_eq!(Look::from_theme(&LauncherTheme::default()), Look::default());
    }

    #[test]
    fn palette_fields_replace_their_colours_and_derive_the_rest() {
        let theme = LauncherTheme {
            palette: LauncherPalette {
                bg: Some(0x101820),
                accent: Some(0xe0508a),
                text_dim: Some(0x8899aa),
                danger: Some(0xff0000),
                ..LauncherPalette::default()
            },
            ..LauncherTheme::default()
        };
        let look = Look::from_theme(&theme);
        assert_eq!(look.bg, 0x101820);
        assert_eq!(look.accent, 0xe0508a);
        assert_eq!(look.muted, 0x8899aa);
        assert_eq!(look.bad, 0xff0000);
        assert_ne!(look.accent_hover, Look::default().accent_hover);
        assert_ne!(look.accent_deep, Look::default().accent_deep);
        assert_ne!(
            look.soft,
            Look::default().soft,
            "soft follows the muted colour"
        );
        // Not in the theme: unchanged.
        assert_eq!(look.surface, Look::default().surface);
        assert_eq!(look.text, Look::default().text);
    }

    #[test]
    fn an_explicit_hover_wins_over_the_derived_one() {
        let theme = LauncherTheme {
            palette: LauncherPalette {
                accent: Some(0x336699),
                accent_hover: Some(0x112233),
                ..LauncherPalette::default()
            },
            ..LauncherTheme::default()
        };
        assert_eq!(Look::from_theme(&theme).accent_hover, 0x112233);
    }

    #[test]
    fn surfaces_shape_gradient_and_panel_opacity_are_mapped() {
        let theme = LauncherTheme {
            palette: LauncherPalette {
                surface: Some(0x202020),
                surface_hover: Some(0x404040),
                ..LauncherPalette::default()
            },
            gradient: Some(LauncherGradient {
                from: 0x111111,
                to: 0x222222,
                angle_deg: 45.0,
            }),
            corner_radius: Some(20.0),
            panel_opacity: Some(0.5),
            ..LauncherTheme::default()
        };
        let look = Look::from_theme(&theme);
        assert_eq!((look.surface, look.surface_hover), (0x202020, 0x404040));
        assert!(look.surface_2 > look.surface && look.surface_2 < look.surface_3);
        assert!(look.surface_3 < look.surface_hover);
        assert_eq!((look.radius, look.radius_lg), (20.0, 28.0));
        assert_eq!(look.panel_alpha, 128);
        assert_eq!(look.gradient, Some((0x111111, 0x222222, 45.0)));
    }

    #[test]
    fn mixing_hits_the_ends() {
        assert_eq!(mix(0x102030, 0xffffff, 0.0), 0x102030);
        assert_eq!(mix(0x102030, 0xffffff, 1.0), 0xffffff);
        assert_eq!(mix(0x000000, 0xfefefe, 0.5), 0x7f7f7f);
    }

    fn sample_theme(name: &str, with_launcher: bool) -> ModTheme {
        let launcher = if with_launcher {
            r##","launcher":{"palette":{"accent":"#e0508a"}}"##
        } else {
            ""
        };
        ModTheme::from_json(&format!(
            r#"{{"theme_version":1,"name":"{name}","author":"Tester","tags":["minimal"]{launcher}}}"#
        ))
        .expect("sample theme")
    }

    #[test]
    fn theme_files_are_listed_by_name_and_junk_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        for (file, name) in [("b.makotheme", "Beta"), ("a.makotheme", "alpha")] {
            sample_theme(name, true)
                .save_file(&dir.path().join(file))
                .unwrap();
        }
        sample_theme("Game only", false)
            .save_file(&dir.path().join("game.makotheme"))
            .unwrap();
        fs::write(dir.path().join("broken.makotheme"), b"not a zip").unwrap();
        fs::write(dir.path().join("notes.txt"), b"hello").unwrap();
        let entries = list_themes(dir.path());
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["alpha", "Beta"]);
        assert_eq!(entries[0].label(), "alpha by Tester");
        assert_eq!(entries[0].detail(), "by Tester · minimal");
        assert!(list_themes(&dir.path().join("missing")).is_empty());
    }

    #[test]
    fn an_imported_theme_loses_the_metadata_of_its_pictures() {
        use crate::picture_clean::tests::{GPS, contains, halves, jpeg_of, with_exif};
        use sha2::{Digest, Sha256};
        use std::io::Write as _;
        // Written by hand, as another program could: the photo keeps its EXIF with a GPS position.
        let photo = with_exif(&jpeg_of(&halves()), 6);
        let hash: String = Sha256::digest(&photo)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let json = serde_json::json!({
            "theme_version": 1,
            "name": "Holiday",
            "launcher": { "background": { "kind": "image", "file": "bg.jpg" } },
            "assets": { "bg.jpg": hash }
        });
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("theme.json", options).unwrap();
        zip.write_all(json.to_string().as_bytes()).unwrap();
        zip.start_file("assets/bg.jpg", options).unwrap();
        zip.write_all(&photo).unwrap();
        let file = zip.finish().unwrap().into_inner();
        assert!(contains(&file, GPS));

        let home = tempfile::tempdir().unwrap();
        let themes = home.path().join("themes");
        fs::write(home.path().join("holiday.makotheme"), &file).unwrap();
        let entry = import_theme(&themes, "~/holiday.makotheme", Some(home.path())).unwrap();
        let installed = themes.join(&entry.id);
        let bundle = ThemeBundle::load_file(&installed).unwrap();
        let picture = bundle.asset("bg.jpg").unwrap();
        assert!(!contains(&picture, GPS));
        assert!(!contains(&fs::read(&installed).unwrap(), GPS));
        let upright = image::load_from_memory(&picture).unwrap();
        assert_eq!((upright.width(), upright.height()), (20, 40));
    }

    #[test]
    fn import_takes_a_path_with_tilde_a_code_and_refuses_the_rest() {
        let home = tempfile::tempdir().unwrap();
        let themes = home.path().join("themes");
        sample_theme("Night Sky", true)
            .save_file(&home.path().join("sky.makotheme"))
            .unwrap();
        let entry = import_theme(&themes, "~/sky.makotheme", Some(home.path())).unwrap();
        assert_eq!(entry.id, "night-sky.makotheme");
        assert!(themes.join("night-sky.makotheme").is_file());

        let code = sample_theme("Coded", true).to_code().unwrap();
        let entry = import_theme(&themes, &format!("  {code}\n"), None).unwrap();
        assert_eq!(entry.id, "coded.makotheme");
        assert_eq!(list_themes(&themes).len(), 2);

        assert!(import_theme(&themes, "", None).is_err());
        assert!(import_theme(&themes, "~/missing.makotheme", Some(home.path())).is_err());
        assert!(import_theme(&themes, "MAKO1.@@@", None).is_err());
        fs::write(home.path().join("bad.makotheme"), b"junk").unwrap();
        assert!(import_theme(&themes, "~/bad.makotheme", Some(home.path())).is_err());
        let game_only = sample_theme("Game only", false).to_code().unwrap();
        assert!(import_theme(&themes, &game_only, None).is_err());
        assert_eq!(
            list_themes(&themes).len(),
            2,
            "nothing was added by the refused ones"
        );
    }

    #[test]
    fn ids_and_slugs_are_plain_file_names() {
        assert!(id_valid("sakura.makotheme"));
        for id in [
            "",
            ".makotheme",
            "../x.makotheme",
            "a/b.makotheme",
            "a.txt",
            ".h.makotheme",
            "a b.makotheme",
        ] {
            assert!(!id_valid(id), "{id}");
        }
        assert_eq!(slug("Sakura  Garden!"), "sakura-garden");
        assert_eq!(slug("!!!"), "theme");
        assert_eq!(slug("Leto"), "leto");
        assert_ne!(slug("夕焼け"), slug("朝焼け"));
        assert_ne!(slug("Léto"), slug("Leto"));
        assert_eq!(slug("夕焼け"), slug("夕焼け"));
        assert!(theme_id_valid(&format!("{}.makotheme", slug("夕焼け"))));
        assert!(slug(&"x".repeat(100)).len() <= MAX_SLUG_CHARS);
    }

    #[test]
    fn expand_path_handles_home_and_quotes() {
        let home = Path::new("/home/x");
        assert_eq!(
            expand_path("~/a/b.makotheme", Some(home)),
            home.join("a/b.makotheme")
        );
        assert_eq!(
            expand_path(" \"/tmp/a.makotheme\" ", Some(home)),
            Path::new("/tmp/a.makotheme")
        );
        assert_eq!(expand_path("~/a", None), Path::new("~/a"));
    }
}
