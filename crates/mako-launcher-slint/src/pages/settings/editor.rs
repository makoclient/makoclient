//! The Theme Studio (Settings -> Appearance -> Make a theme): the draft the player edits. It becomes a normal
//! `.makotheme` file (`mako_mods::Theme` with a launcher section and its pictures), the same format the launcher
//! imports and the game lists in its themes folder.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mako_mods::{
    ArtSide, AssetKind, BackgroundFit, BackgroundKind, LauncherArt, LauncherBackground,
    LauncherButton, LauncherEffects, LauncherFigure, LauncherGradient, LauncherPalette,
    LauncherPart, LauncherParticles, LauncherParts, LauncherSounds, LauncherTheme, LauncherVariant,
    LauncherVariants, MAX_FIGURE_HEIGHT, MAX_FIGURES, MAX_PARTICLE_DENSITY, MAX_PARTICLE_SPEED,
    MIN_FIGURE_HEIGHT, MIN_PARTICLE_SPEED, ParticleKind, SchemeMode, Theme as ModTheme,
    ThemeBundle,
};

use crate::appearance::expand_path;

/// The accent colours offered as swatches. The first is the default look's accent.
pub const SWATCHES: [u32; 8] = [
    mako_mods::BRAND_BLUE,
    0x7c4dff,
    0xe0508a,
    0xe5484d,
    0xf27b1f,
    0xe8b100,
    0x2fbf71,
    0x14a7b8,
];
/// Button styles: their label and the theme's corner radius (buttons are drawn at 0.8 of it).
pub const STYLES: [(&str, f32); 3] = [("Square", 2.0), ("Rounded", 10.0), ("Round", 22.0)];
const DEFAULT_STYLE: usize = 1;
const MAX_NAME_CHARS: usize = 32;

/// The folder the game lists themes from (`mods/themes` in its config folder, see `mod_menu/theme_share.rs`).
pub fn game_themes_dir(game_config: &Path) -> PathBuf {
    game_config.join("mods").join("themes")
}

/// The pictures a theme can carry, one slot each in the studio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// The Play hero, and behind the other pages.
    Background,
    /// A figure standing at the bottom of the Play page (the theme's `art`).
    Figure,
    /// Drawn in place of the Mako mark in the top bar.
    Logo,
    /// A picture behind the top bar.
    TopBar,
    /// A picture behind the Settings side menu.
    Sidebar,
    /// A picture on the Play button.
    PlayButton,
}

impl Slot {
    pub const ALL: [Self; 6] = [
        Self::Background,
        Self::Figure,
        Self::Logo,
        Self::TopBar,
        Self::Sidebar,
        Self::PlayButton,
    ];

    /// The pictures of the launcher's parts, kept in `Extras::images` in this order.
    pub const fn part_index(self) -> Option<usize> {
        match self {
            Self::TopBar => Some(0),
            Self::Sidebar => Some(1),
            Self::PlayButton => Some(2),
            _ => None,
        }
    }

    /// Photos are kept as JPEG, which is smaller; the other slots keep their see-through parts.
    pub const fn allows_jpeg(self) -> bool {
        matches!(
            self,
            Self::Background | Self::TopBar | Self::Sidebar | Self::PlayButton
        )
    }

    pub fn from_index(index: i32) -> Option<Self> {
        usize::try_from(index)
            .ok()
            .and_then(|index| Self::ALL.get(index))
            .copied()
    }

    pub const fn kind(self) -> AssetKind {
        match self {
            Self::Background | Self::TopBar | Self::Sidebar | Self::PlayButton => AssetKind::Image,
            Self::Figure => AssetKind::Art,
            Self::Logo => AssetKind::Logo,
        }
    }

    /// The file name inside the theme, before the extension.
    const fn stem(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Figure => "figure",
            Self::Logo => "logo",
            Self::TopBar => "top-bar",
            Self::Sidebar => "sidebar",
            Self::PlayButton => "play-button",
        }
    }

    /// What the slot takes, for its error message: "a PNG, JPEG or WebP picture".
    pub fn takes(self) -> &'static str {
        match self {
            Self::Background | Self::TopBar | Self::Sidebar | Self::PlayButton => {
                "a PNG, JPEG or WebP picture"
            }
            Self::Figure => "a PNG or WebP picture (with a see-through background)",
            Self::Logo => "a PNG picture",
        }
    }
}

/// Text over the picture: chosen by the launcher, or one of these.
pub const TEXT_LIGHT: u32 = 0xf5f8fc;
pub const TEXT_DARK: u32 = 0x0b0f14;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// The file name inside the theme (`background.png`).
    pub asset: String,
    /// The name of the file the player picked, shown next to the field.
    pub source: String,
    /// Shared, so the studio's undo history keeps many drafts without copying their pictures.
    pub bytes: Arc<[u8]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub name: String,
    pub accent: u32,
    pub style: usize,
    /// The background picture.
    pub picture: Option<Picture>,
    /// Figures placed on the Play page, back to front.
    pub figures: Vec<PlacedFigure>,
    pub logo: Option<Picture>,
    /// The colour of text over the picture; `None` lets the launcher pick light or dark.
    pub text: Option<u32>,
    /// The background shows whole (`fit: contain`) instead of filling the window.
    pub contain: bool,
    /// The background as it came in, before it was framed, so it can be framed again.
    pub background_source: Option<Picture>,
    /// The file name of the saved theme this draft was opened from. Saving replaces that file, even under a
    /// new name; `None` saves under a file named after the theme.
    pub file_id: Option<String>,
    /// Darkening, panels, gradient, particles and sounds.
    pub extras: Extras,
    /// A light and a dark variant. The fields above (and `extras.dim`, `extras.gradient`, `extras.colors`) are the
    /// variant being edited; `pair.other` holds the other one. `None`: the theme has one look.
    pub pair: Option<Pair>,
}

/// What a light or dark variant holds of its own: colours, the background picture and the text ink. Everything
/// else in a draft is shared by both variants.
#[derive(Clone, Debug, PartialEq)]
pub struct VariantLook {
    pub accent: u32,
    pub text: Option<u32>,
    pub picture: Option<Picture>,
    pub background_source: Option<Picture>,
    pub contain: bool,
    pub dim: Option<f32>,
    pub gradient: Option<(u32, u32, f32)>,
    pub colors: [Option<u32>; PartColor::ALL.len()],
}

/// The second variant of a draft and how the theme chooses between them.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub mode: SchemeMode,
    /// The draft's own fields are the dark variant (else the light one).
    pub dark: bool,
    pub other: VariantLook,
}

/// A figure on the Play page: its picture and where it stands (`mako_mods::LauncherFigure`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedFigure {
    pub picture: Picture,
    /// Centre, as fractions of the Play area.
    pub x: f32,
    pub y: f32,
    /// Height as a fraction of the Play area's height.
    pub height: f32,
    pub opacity: f32,
    pub flip: bool,
    /// The layer name the player gave it (`clean_name`), or empty. It is kept in the picture's file name inside the
    /// theme (`figure-2-surfer.png`), so it survives saving and opening.
    pub name: String,
}

/// The longest figure name, in characters.
pub const MAX_FIGURE_NAME: usize = 24;

/// A layer name as the theme can keep it: lower-case letters and digits in words separated by single spaces, at
/// most `MAX_FIGURE_NAME` characters. Anything else is dropped (the name becomes part of a file name).
pub fn clean_name(text: &str) -> String {
    let mut name = String::new();
    for word in text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str(&word.to_ascii_lowercase());
    }
    name.truncate(MAX_FIGURE_NAME);
    name.trim_end().to_owned()
}

/// The name kept in a figure's file name (`figure-2-big-surfer.png` is "big surfer"), empty for `figure-2.png`
/// and for any other file name.
fn name_in_asset(file: &str) -> String {
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let Some(rest) = stem.strip_prefix("figure-") else {
        return String::new();
    };
    let Some((number, slug)) = rest.split_once('-') else {
        return String::new();
    };
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return String::new();
    }
    clean_name(&slug.replace('-', " "))
}

/// How far a figure's centre may go past the edges (it can stand partly outside).
const FIGURE_REACH: (f32, f32) = (
    -mako_mods::FIGURE_OVERHANG,
    1.0 + mako_mods::FIGURE_OVERHANG,
);

impl PlacedFigure {
    /// A new figure standing on the bottom edge, right of the middle.
    pub fn new(picture: Picture) -> Self {
        Self {
            picture,
            x: 0.78,
            y: 0.66,
            height: 0.6,
            opacity: 1.0,
            flip: false,
            name: String::new(),
        }
    }

    /// Gives the figure a layer name; false when it already has it.
    pub fn rename(&mut self, text: &str) -> bool {
        let name = clean_name(text);
        let changed = name != self.name;
        self.name = name;
        changed
    }

    /// Moves the centre, kept within reach of the area.
    pub fn place(&mut self, x: f32, y: f32) {
        self.x = x.clamp(FIGURE_REACH.0, FIGURE_REACH.1);
        self.y = y.clamp(FIGURE_REACH.0, FIGURE_REACH.1);
    }

    pub fn resize(&mut self, height: f32) {
        self.height = height.clamp(MIN_FIGURE_HEIGHT, MAX_FIGURE_HEIGHT);
    }
}

/// The particle kinds the studio offers, in its order. "None" is no particles.
pub const PARTICLE_KINDS: [ParticleKind; 6] = [
    ParticleKind::None,
    ParticleKind::Petals,
    ParticleKind::Snow,
    ParticleKind::Stars,
    ParticleKind::Lilies,
    ParticleKind::Bubbles,
];
/// The particle count when the theme does not say.
pub const DEFAULT_DENSITY: u16 = 60;

/// A theme's sounds, one slot each in the studio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundSlot {
    Click,
    Hover,
    Launch,
}

impl SoundSlot {
    pub const ALL: [Self; 3] = [Self::Click, Self::Hover, Self::Launch];

    pub fn from_index(index: i32) -> Option<Self> {
        usize::try_from(index)
            .ok()
            .and_then(|index| Self::ALL.get(index))
            .copied()
    }

    const fn stem(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::Hover => "hover",
            Self::Launch => "launch",
        }
    }
}

/// The controls beyond pictures and colours. `None` leaves a value to the launcher.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extras {
    /// How much the picture is darkened, 0 to 1.
    pub dim: Option<f32>,
    /// How see-through the panels are, 0 to 1 (1 is solid).
    pub panel_opacity: Option<f32>,
    /// From, to and angle in degrees: a gradient over the window colour.
    pub gradient: Option<(u32, u32, f32)>,
    /// Drifting particles over the window.
    pub particles: Option<LauncherParticles>,
    /// Click, hover and launch sounds (`Picture` holds any asset: its name, source and bytes).
    pub sounds: [Option<Picture>; 3],
    /// Colours of the launcher's parts, by `PartColor`.
    pub colors: [Option<u32>; PartColor::ALL.len()],
    /// Sizes and strengths of the parts and effects, by `PartNumber`, in the format's units.
    pub numbers: [Option<f32>; PartNumber::ALL.len()],
    /// Pictures for the top bar, the side menu and the Play button (see `Slot::part_index`).
    pub images: [Option<Picture>; 3],
    /// An index into `mako_mods::FONT_FAMILIES`; `None` is the launcher's own font.
    pub font: Option<usize>,
}

/// One colour of a launcher part, in the order of the studio's colour list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartColor {
    Text,
    TextDim,
    OnAccent,
    TopBar,
    Sidebar,
    Card,
    CardBorder,
    Button,
    ButtonHover,
    ButtonPressed,
    ButtonBorder,
    Input,
    InputBorder,
    InputText,
    /// The in-game HUD (`launcher.hud`).
    HudCrosshair,
    HudCrosshairOutline,
    HudHotbarSelection,
    HudHotbarTint,
    HudWidgetText,
    HudWidgetBackground,
    /// The window colour behind everything (`palette.bg`).
    Window,
}

impl PartColor {
    pub const ALL: [Self; 21] = [
        Self::Text,
        Self::TextDim,
        Self::OnAccent,
        Self::TopBar,
        Self::Sidebar,
        Self::Card,
        Self::CardBorder,
        Self::Button,
        Self::ButtonHover,
        Self::ButtonPressed,
        Self::ButtonBorder,
        Self::Input,
        Self::InputBorder,
        Self::InputText,
        Self::HudCrosshair,
        Self::HudCrosshairOutline,
        Self::HudHotbarSelection,
        Self::HudHotbarTint,
        Self::HudWidgetText,
        Self::HudWidgetBackground,
        Self::Window,
    ];

    pub fn from_index(index: i32) -> Option<Self> {
        usize::try_from(index)
            .ok()
            .and_then(|index| Self::ALL.get(index))
            .copied()
    }

    /// A colour of the in-game HUD (`launcher.hud`), which a light or dark variant does not change.
    pub const fn is_hud(self) -> bool {
        matches!(
            self,
            Self::HudCrosshair
                | Self::HudCrosshairOutline
                | Self::HudHotbarSelection
                | Self::HudHotbarTint
                | Self::HudWidgetText
                | Self::HudWidgetBackground
        )
    }
}

/// One size or strength of a launcher part or effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartNumber {
    ButtonRadius,
    CardRadius,
    TopBarOpacity,
    SidebarOpacity,
    Blur,
    Vignette,
    Pan,
}

impl PartNumber {
    pub const ALL: [Self; 7] = [
        Self::ButtonRadius,
        Self::CardRadius,
        Self::TopBarOpacity,
        Self::SidebarOpacity,
        Self::Blur,
        Self::Vignette,
        Self::Pan,
    ];

    pub fn from_index(index: i32) -> Option<Self> {
        usize::try_from(index)
            .ok()
            .and_then(|index| Self::ALL.get(index))
            .copied()
    }

    /// How the studio's whole-number slider maps to the format's value: the value is `slider / scale`.
    pub const fn scale(self) -> f32 {
        match self {
            Self::ButtonRadius | Self::CardRadius | Self::Blur => 1.0,
            Self::TopBarOpacity | Self::SidebarOpacity | Self::Vignette | Self::Pan => 100.0,
        }
    }

    /// The format's largest value.
    pub const fn max(self) -> f32 {
        match self {
            Self::ButtonRadius | Self::CardRadius => mako_mods::MAX_RADIUS,
            Self::Blur => mako_mods::MAX_BLUR,
            Self::TopBarOpacity | Self::SidebarOpacity => 1.0,
            Self::Vignette => mako_mods::MAX_VIGNETTE,
            Self::Pan => mako_mods::MAX_PAN,
        }
    }
}

/// A change to one of the part colours, numbers or the font.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PartEdit {
    Color(PartColor, Option<u32>),
    Number(PartNumber, Option<f32>),
    Font(Option<usize>),
}

impl Extras {
    pub fn color(&self, color: PartColor) -> Option<u32> {
        self.colors[color as usize]
    }

    pub fn number(&self, number: PartNumber) -> Option<f32> {
        self.numbers[number as usize]
    }

    pub fn apply(&mut self, edit: PartEdit) {
        match edit {
            PartEdit::Color(color, value) => self.colors[color as usize] = value,
            PartEdit::Number(number, value) => {
                self.numbers[number as usize] = value.map(|v| v.clamp(0.0, number.max()));
            }
            PartEdit::Font(font) => {
                self.font = font.filter(|font| *font < mako_mods::FONT_FAMILIES.len());
            }
        }
    }

    /// The in-game HUD colours these choices make.
    pub fn hud(&self) -> mako_mods::HudColors {
        mako_mods::HudColors {
            crosshair: self.color(PartColor::HudCrosshair),
            crosshair_outline: self.color(PartColor::HudCrosshairOutline),
            hotbar_selection: self.color(PartColor::HudHotbarSelection),
            hotbar_tint: self.color(PartColor::HudHotbarTint),
            widget_text: self.color(PartColor::HudWidgetText),
            widget_background: self.color(PartColor::HudWidgetBackground),
        }
    }

    /// The colours and numbers of a saved theme (its pictures and font are read where the file is open).
    fn from_launcher(launcher: &LauncherTheme) -> Self {
        let parts = &launcher.parts;
        let mut extras = Self::default();
        for (color, value) in [
            (PartColor::Text, launcher.palette.text),
            (PartColor::TextDim, launcher.palette.text_dim),
            (PartColor::OnAccent, parts.button.text),
            (PartColor::TopBar, parts.top_bar.bg),
            (PartColor::Sidebar, parts.sidebar.bg),
            (PartColor::Card, parts.card.bg),
            (PartColor::CardBorder, parts.card.border),
            (PartColor::Button, parts.button.bg),
            (PartColor::ButtonHover, parts.button.hover),
            (PartColor::ButtonPressed, parts.button.pressed),
            (PartColor::ButtonBorder, parts.button.border),
            (PartColor::Input, parts.input.bg),
            (PartColor::InputBorder, parts.input.border),
            (PartColor::InputText, parts.input.text),
            (PartColor::Window, launcher.palette.bg),
            (PartColor::HudCrosshair, launcher.hud.crosshair),
            (
                PartColor::HudCrosshairOutline,
                launcher.hud.crosshair_outline,
            ),
            (PartColor::HudHotbarSelection, launcher.hud.hotbar_selection),
            (PartColor::HudHotbarTint, launcher.hud.hotbar_tint),
            (PartColor::HudWidgetText, launcher.hud.widget_text),
            (
                PartColor::HudWidgetBackground,
                launcher.hud.widget_background,
            ),
        ] {
            extras.colors[color as usize] = value;
        }
        for (number, value) in [
            (PartNumber::ButtonRadius, parts.button.radius),
            (PartNumber::CardRadius, parts.card.radius),
            (PartNumber::TopBarOpacity, parts.top_bar.opacity),
            (PartNumber::SidebarOpacity, parts.sidebar.opacity),
            (PartNumber::Blur, launcher.blur),
            (PartNumber::Vignette, launcher.effects.vignette),
            (PartNumber::Pan, launcher.effects.pan),
        ] {
            extras.numbers[number as usize] = value;
        }
        extras
    }

    /// The launcher parts, effects and the blur these choices make.
    fn launcher_parts(&self) -> (LauncherPalette, LauncherParts, LauncherEffects, Option<f32>) {
        let palette = LauncherPalette {
            bg: self.color(PartColor::Window),
            text: self.color(PartColor::Text),
            text_dim: self.color(PartColor::TextDim),
            ..LauncherPalette::default()
        };
        let image = |slot: Slot| {
            self.images[slot.part_index().unwrap_or(0)]
                .as_ref()
                .map(|picture| picture.asset.clone())
        };
        let parts = LauncherParts {
            top_bar: LauncherPart {
                bg: self.color(PartColor::TopBar),
                opacity: self.number(PartNumber::TopBarOpacity),
                image: image(Slot::TopBar),
                ..LauncherPart::default()
            },
            sidebar: LauncherPart {
                bg: self.color(PartColor::Sidebar),
                opacity: self.number(PartNumber::SidebarOpacity),
                image: image(Slot::Sidebar),
                ..LauncherPart::default()
            },
            card: LauncherPart {
                bg: self.color(PartColor::Card),
                border: self.color(PartColor::CardBorder),
                radius: self.number(PartNumber::CardRadius),
                ..LauncherPart::default()
            },
            input: LauncherPart {
                bg: self.color(PartColor::Input),
                border: self.color(PartColor::InputBorder),
                text: self.color(PartColor::InputText),
                ..LauncherPart::default()
            },
            play_button: LauncherPart {
                image: image(Slot::PlayButton),
                ..LauncherPart::default()
            },
            button: LauncherButton {
                bg: self.color(PartColor::Button),
                hover: self.color(PartColor::ButtonHover),
                pressed: self.color(PartColor::ButtonPressed),
                text: self.color(PartColor::OnAccent),
                border: self.color(PartColor::ButtonBorder),
                radius: self.number(PartNumber::ButtonRadius),
            },
        };
        let effects = LauncherEffects {
            vignette: self.number(PartNumber::Vignette),
            pan: self.number(PartNumber::Pan),
        };
        (palette, parts, effects, self.number(PartNumber::Blur))
    }
}

impl Extras {
    pub fn sound(&self, slot: SoundSlot) -> Option<&Picture> {
        self.sounds[slot as usize].as_ref()
    }

    pub fn set_sound(&mut self, slot: SoundSlot, sound: Option<Picture>) {
        self.sounds[slot as usize] = sound;
    }
}

/// Reads a sound for `slot` from a typed path: an OGG or WAV file up to 2 MB, checked by its content. Call off
/// the main thread.
pub fn load_sound(input: &str, home: Option<&Path>, slot: SoundSlot) -> Result<Picture, String> {
    const TAKES: &str = "an OGG or WAV sound";
    if input.trim().is_empty() {
        return Err(format!("Type the path of {TAKES}."));
    }
    let path = expand_path(input, home);
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|extension| AssetKind::Sound.extensions().contains(&extension.as_str()))
        .ok_or_else(|| format!("Pick {TAKES}."))?;
    let meta = fs::metadata(&path)
        .ok()
        .filter(fs::Metadata::is_file)
        .ok_or("There is no file at that path.")?;
    if meta.len() > AssetKind::Sound.max_bytes() {
        return Err("That sound is larger than 2 MB.".into());
    }
    let bytes = fs::read(&path).map_err(|_| "That file could not be read.".to_string())?;
    if !sound_matches(&bytes, &extension) {
        return Err(format!("That file is not {TAKES}."));
    }
    let source = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("sound")
        .to_owned();
    Ok(Picture {
        asset: format!("{}.{extension}", slot.stem()),
        source,
        bytes: bytes.into(),
    })
}

/// The content is what the extension says: an Ogg stream or a RIFF WAVE file.
fn sound_matches(bytes: &[u8], extension: &str) -> bool {
    match extension {
        "ogg" => bytes.starts_with(b"OggS"),
        "wav" => bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE",
        _ => false,
    }
}

/// A particle spec from the studio's controls: the kind (an index into `PARTICLE_KINDS`), an optional colour,
/// the count and the speed, each kept in the format's range. `None` for no particles.
pub fn particles(
    kind: usize,
    color: Option<u32>,
    density: u16,
    speed: f32,
) -> Option<LauncherParticles> {
    let kind = *PARTICLE_KINDS.get(kind)?;
    (kind != ParticleKind::None).then(|| LauncherParticles {
        kind,
        density: Some(density.min(MAX_PARTICLE_DENSITY)),
        color,
        speed: Some(speed.clamp(MIN_PARTICLE_SPEED, MAX_PARTICLE_SPEED)),
    })
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            name: String::new(),
            accent: SWATCHES[0],
            style: DEFAULT_STYLE,
            picture: None,
            figures: Vec::new(),
            logo: None,
            text: None,
            contain: false,
            background_source: None,
            file_id: None,
            extras: Extras::default(),
            pair: None,
        }
    }
}

impl Draft {
    /// Puts one section of the studio (0 Background, 1 Figures, 2 Top bar, 3 Accent, 4 Text, 5 Panels, 6 Buttons,
    /// 7 Particles, 8 Sounds, 9 Name) back as a new theme has it.
    pub fn reset(&mut self, section: usize) {
        let new = Self::default();
        match section {
            0 => {
                self.picture = None;
                self.background_source = None;
                self.contain = new.contain;
                self.extras.dim = None;
                self.extras.gradient = None;
            }
            1 => self.figures.clear(),
            2 => self.logo = None,
            3 => self.accent = new.accent,
            4 => self.text = None,
            5 => self.extras.panel_opacity = None,
            6 => self.style = new.style,
            7 => self.extras.particles = None,
            8 => self.extras.sounds = Extras::default().sounds,
            9 => self.name.clear(),
            _ => {}
        }
    }
}

/// How many steps the studio can undo.
const HISTORY: usize = 60;

/// The studio's undo and redo: earlier and later drafts, newest last. Pictures are shared (`Picture::bytes`), so a
/// step costs a few small copies.
#[derive(Default)]
pub struct History {
    past: Vec<Draft>,
    future: Vec<Draft>,
    /// The draft before a run of quick edits (a slider being dragged), kept until the run ends, so the whole run is
    /// one step.
    run: Option<Draft>,
}

impl History {
    /// An edit replaced `before`. `settled` is false while more edits of the same run wait in the queue.
    pub fn record(&mut self, before: Draft, settled: bool) {
        let before = self.run.take().unwrap_or(before);
        if !settled {
            self.run = Some(before);
            return;
        }
        self.past.push(before);
        if self.past.len() > HISTORY {
            self.past.remove(0);
        }
        self.future.clear();
    }

    /// A settled edit that changed nothing still ends a run of quick edits, so the next edit is a step of its own.
    pub fn end_run(&mut self, current: &Draft) {
        if let Some(run) = self.run.take()
            && run != *current
        {
            self.past.push(run);
            self.future.clear();
        }
    }

    /// The draft before `current`, which redo then brings back.
    pub fn undo(&mut self, current: Draft) -> Option<Draft> {
        self.settle();
        let previous = self.past.pop()?;
        self.future.push(current);
        Some(previous)
    }

    pub fn redo(&mut self, current: Draft) -> Option<Draft> {
        self.settle();
        let next = self.future.pop()?;
        self.past.push(current);
        Some(next)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// A run that did not end with a settled edit (undo came first) counts as one step.
    fn settle(&mut self) {
        if let Some(run) = self.run.take() {
            self.past.push(run);
            self.future.clear();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}

/// The main colours of a picture, most striking first, for the colour pickers and the accent suggestion. The
/// picture is shrunk to a few thousand pixels and counted in 4-bit colour buckets, weighted towards vivid,
/// mid-light colours; colours that are too close to one already taken are skipped. Call off the main thread.
pub fn picture_colors(bytes: &[u8], count: usize) -> Vec<u32> {
    let Ok(picture) = image::load_from_memory(bytes) else {
        return Vec::new();
    };
    let small = picture.thumbnail(64, 64).to_rgba8();
    let mut buckets = vec![(0.0_f32, [0.0_f32; 3]); 4096];
    for pixel in small.pixels() {
        let [r, g, b, a] = pixel.0;
        if a < 128 {
            continue;
        }
        let (high, low) = (r.max(g).max(b), r.min(g).min(b));
        let value = f32::from(high) / 255.0;
        let saturation = if high == 0 {
            0.0
        } else {
            f32::from(high - low) / f32::from(high)
        };
        // Vivid colours count more; near-black and near-white count little.
        let weight = 0.15 + saturation * (1.0 - (value - 0.65).abs());
        let key = usize::from(r >> 4) << 8 | usize::from(g >> 4) << 4 | usize::from(b >> 4);
        let bucket = &mut buckets[key];
        bucket.0 += weight;
        for (sum, channel) in bucket.1.iter_mut().zip([r, g, b]) {
            *sum += f32::from(channel) * weight;
        }
    }
    let mut ranked: Vec<(f32, u32)> = buckets
        .iter()
        .filter(|(weight, _)| *weight > 0.0)
        .map(|(weight, sums)| {
            let channel = |i: usize| (sums[i] / weight).round().clamp(0.0, 255.0) as u32;
            (*weight, channel(0) << 16 | channel(1) << 8 | channel(2))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut picked: Vec<u32> = Vec::new();
    for (_, color) in ranked {
        let far = picked.iter().all(|other| {
            let d =
                |shift: u32| i32::from((color >> shift) as u8) - i32::from((*other >> shift) as u8);
            d(16).pow(2) + d(8).pow(2) + d(0).pow(2) > 48 * 48
        });
        if far {
            picked.push(color);
            if picked.len() == count {
                break;
            }
        }
    }
    picked
}

/// A readable accent from a list of picture colours: the most saturated one, lifted when it is too dark to
/// stand out on the launcher's dark window.
pub fn suggest_accent(colors: &[u32]) -> Option<u32> {
    let saturation = |color: u32| {
        let channels = [(color >> 16) as u8, (color >> 8) as u8, color as u8];
        let (high, low) = (
            channels.iter().copied().max().unwrap_or(0),
            channels.iter().copied().min().unwrap_or(0),
        );
        if high == 0 {
            0.0
        } else {
            f32::from(high - low) / f32::from(high)
        }
    };
    let best = colors
        .iter()
        .copied()
        .max_by(|a, b| saturation(*a).total_cmp(&saturation(*b)))?;
    let channels = [(best >> 16) as u8, (best >> 8) as u8, best as u8];
    let high = f32::from(channels.iter().copied().max().unwrap_or(0));
    let lift = if high < 150.0 {
        150.0 / high.max(1.0)
    } else {
        1.0
    };
    let lifted = |channel: u8| (f32::from(channel) * lift).round().min(255.0) as u32;
    Some(lifted(channels[0]) << 16 | lifted(channels[1]) << 8 | lifted(channels[2]))
}

/// `#rrggbb` or `rrggbb`.
pub fn parse_hex(text: &str) -> Option<u32> {
    let hex = text.trim();
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

pub fn hex(rgb: u32) -> String {
    format!("#{rgb:06x}")
}

/// The largest picture file the Studio opens. It is shrunk to 2560x1440 and must then fit the theme's 8 MB.
const MAX_SOURCE_BYTES: u64 = 40 * 1024 * 1024;

/// Reads a picture for `slot` from a typed path. Reads and may re-encode the file: call off the main thread.
/// Metadata (EXIF with a GPS position, XMP, text) is removed, a turned photo is turned upright and a picture
/// larger than 2560x1440 is shrunk (`picture_clean`); the result must fit the format's 8 MB limit.
pub fn load_picture(input: &str, home: Option<&Path>, slot: Slot) -> Result<Picture, String> {
    let kind = slot.kind();
    if input.trim().is_empty() {
        return Err(format!("Type the path of {}.", slot.takes()));
    }
    let path = expand_path(input, home);
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|extension| kind.extensions().contains(&extension.as_str()))
        .ok_or_else(|| format!("Pick {}.", slot.takes()))?;
    let meta = fs::metadata(&path)
        .ok()
        .filter(fs::Metadata::is_file)
        .ok_or("There is no file at that path.")?;
    if meta.len() > MAX_SOURCE_BYTES {
        return Err("That picture is larger than 40 MB.".into());
    }
    let bytes = fs::read(&path).map_err(|_| "That file could not be read.".to_string())?;
    let format =
        image::guess_format(&bytes).map_err(|_| "That file is not a picture.".to_string())?;
    // The extension must match the content: a renamed JPEG is not a PNG logo.
    let matches = match extension.as_str() {
        "png" => format == image::ImageFormat::Png,
        "jpg" | "jpeg" => format == image::ImageFormat::Jpeg,
        "webp" => format == image::ImageFormat::WebP,
        _ => false,
    };
    if !matches {
        return Err(format!("That file is not {}.", slot.takes()));
    }
    let bytes = crate::picture_clean::clean(&bytes)?;
    if bytes.len() as u64 > kind.max_bytes() {
        return Err("That picture is larger than 8 MB, even shrunk to 2560x1440.".into());
    }
    let source = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("picture")
        .to_owned();
    Ok(Picture {
        asset: format!("{}.{extension}", slot.stem()),
        source,
        bytes: bytes.into(),
    })
}

/// A picture pasted from the clipboard (RGBA rows) for `slot`: shrunk to fit, a JPEG background when it has no
/// see-through parts, otherwise a PNG. Call off the main thread.
pub fn pasted_picture(
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    slot: Slot,
) -> Result<Picture, String> {
    let (bytes, extension) =
        crate::picture_clean::from_pixels(width, height, rgba, slot.allows_jpeg())?;
    if bytes.len() as u64 > slot.kind().max_bytes() {
        return Err("That picture is larger than 8 MB, even shrunk to 2560x1440.".into());
    }
    Ok(Picture {
        asset: format!("{}.{extension}", slot.stem()),
        source: "Pasted picture".into(),
        bytes: bytes.into(),
    })
}

/// The file a copied file stands for in clipboard text: a plain path, or the first `file://` line a file
/// manager puts there (with `%20` and the like decoded). `None` for other text.
pub fn copied_path(text: &str) -> Option<String> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))?;
    let Some(uri) = line.strip_prefix("file://") else {
        let looks_like_path = line.starts_with('/')
            || line.starts_with('~')
            || line.get(1..3) == Some(":\\")
            || line.get(1..3) == Some(":/");
        return looks_like_path.then(|| line.to_owned());
    };
    // `file:///home/a.png` or `file://localhost/home/a.png`; on Windows `file:///C:/a.png`.
    let path = uri.strip_prefix("localhost").unwrap_or(uri);
    // `/C:/a.png`: the slash before a drive letter goes. Checked on bytes, so a multi-byte first character is safe.
    let drive = matches!(path.as_bytes(), [b'/', letter, b':', ..] if letter.is_ascii_alphabetic());
    let path = if drive {
        path.strip_prefix('/').unwrap_or(path)
    } else {
        path
    };
    let mut bytes = Vec::with_capacity(path.len());
    let raw = path.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%'
            && let Some(byte) = raw
                .get(i + 1..i + 3)
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            bytes.push(byte);
            i += 3;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    String::from_utf8(bytes)
        .ok()
        .filter(|path| path.starts_with('/') || path.get(1..2) == Some(":"))
}

/// The shape of the launcher window the background is framed for (its default size, as in the preview).
pub const FRAME_ASPECT: f32 = 1180.0 / 780.0;
/// The most a background can be zoomed in the framing step.
pub const MAX_ZOOM: f32 = 4.0;

/// Where the background is framed: the zoom (1 shows as much as fits the window's shape) and the centre, 0 to 1
/// across the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
}

/// The part of a `width`x`height` picture the frame shows: left, top, width and height in pixels, with the shape
/// `aspect` and always inside the picture.
pub fn crop_rect(width: u32, height: u32, aspect: f32, frame: Frame) -> (u32, u32, u32, u32) {
    let (w, h) = (f64::from(width), f64::from(height));
    let aspect = f64::from(aspect.max(0.01));
    let zoom = f64::from(frame.zoom.clamp(1.0, MAX_ZOOM));
    let view_width = (w.min(h * aspect) / zoom).max(1.0);
    let view_height = (view_width / aspect).clamp(1.0, h);
    let view_width = view_width.min(w);
    let left =
        (f64::from(frame.x.clamp(0.0, 1.0)) * w - view_width / 2.0).clamp(0.0, w - view_width);
    let top =
        (f64::from(frame.y.clamp(0.0, 1.0)) * h - view_height / 2.0).clamp(0.0, h - view_height);
    // In range: every value lies within the picture's size.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let px = |value: f64| value.round() as u32;
    let (left, top) = (px(left), px(top));
    (
        left,
        top,
        px(view_width).clamp(1, width - left),
        px(view_height).clamp(1, height - top),
    )
}

/// The background cropped to `frame`, in its own format. Reads and re-encodes: call off the main thread.
pub fn frame_picture(source: &Picture, frame: Frame) -> Result<Picture, String> {
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(&source.bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_dimensions().ok())
        .ok_or("That picture could not be read.")?;
    let rect = crop_rect(width, height, FRAME_ASPECT, frame);
    let bytes = crate::picture_clean::crop(&source.bytes, rect)?;
    Ok(Picture {
        asset: source.asset.clone(),
        source: source.source.clone(),
        bytes: bytes.into(),
    })
}

/// The figure height the launcher drew a theme's single `art` at, as a share of the area (scale 1).
const LEGACY_ART_HEIGHT: f32 = 0.78;

/// The file name of the `index`th figure inside the theme: `figure-1.png` and so on.
fn figure_asset(index: usize, figure: &PlacedFigure) -> String {
    let extension = figure
        .picture
        .asset
        .rsplit_once('.')
        .map_or("png", |(_, extension)| extension);
    if figure.name.is_empty() {
        format!("figure-{}.{extension}", index + 1)
    } else {
        format!(
            "figure-{}-{}.{extension}",
            index + 1,
            figure.name.replace(' ', "-")
        )
    }
}

impl Draft {
    pub fn slot(&self, slot: Slot) -> Option<&Picture> {
        match slot {
            Slot::Background => self.picture.as_ref(),
            Slot::Figure => self.figures.first().map(|figure| &figure.picture),
            Slot::Logo => self.logo.as_ref(),
            Slot::TopBar | Slot::Sidebar | Slot::PlayButton => {
                self.extras.images[slot.part_index().unwrap_or(0)].as_ref()
            }
        }
    }

    pub fn set_slot(&mut self, slot: Slot, picture: Option<Picture>) {
        match slot {
            Slot::Background => {
                self.background_source.clone_from(&picture);
                self.picture = picture;
            }
            // A new figure joins the others; none removes them all.
            Slot::Figure => match picture {
                Some(picture) if self.figures.len() < MAX_FIGURES => {
                    self.figures.push(PlacedFigure::new(picture));
                }
                Some(_) => {}
                None => self.figures.clear(),
            },
            Slot::Logo => self.logo = picture,
            Slot::TopBar | Slot::Sidebar | Slot::PlayButton => {
                self.extras.images[slot.part_index().unwrap_or(0)] = picture;
            }
        }
    }

    /// Crops the background to `frame`, from the picture as it came in; `None` puts the whole picture back.
    pub fn frame_background(&mut self, frame: Option<Frame>) -> Result<(), String> {
        let source = self
            .background_source
            .as_ref()
            .ok_or("Pick a background picture first.")?;
        self.picture = Some(match frame {
            Some(frame) => frame_picture(source, frame)?,
            None => source.clone(),
        });
        Ok(())
    }

    /// The name the theme is saved under: the typed one, or "My theme".
    pub fn title(&self) -> String {
        let name: String = self.name.trim().chars().take(MAX_NAME_CHARS).collect();
        if name.is_empty() || name.chars().any(char::is_control) {
            ModTheme::DEFAULT_NAME.to_owned()
        } else {
            name
        }
    }

    /// The variant being edited.
    pub fn look(&self) -> VariantLook {
        VariantLook {
            accent: self.accent,
            text: self.text,
            picture: self.picture.clone(),
            background_source: self.background_source.clone(),
            contain: self.contain,
            dim: self.extras.dim,
            gradient: self.extras.gradient,
            colors: self.extras.colors,
        }
    }

    /// This draft with `look` as its own fields and no pair.
    pub fn with_look(&self, look: &VariantLook) -> Self {
        let mut draft = self.clone();
        draft.pair = None;
        draft.accent = look.accent;
        draft.text = look.text;
        draft.picture.clone_from(&look.picture);
        draft.background_source.clone_from(&look.background_source);
        draft.contain = look.contain;
        draft.extras.dim = look.dim;
        draft.extras.gradient = look.gradient;
        // The in-game HUD colours are shared by both variants: they stay as they are.
        for (index, part) in PartColor::ALL.into_iter().enumerate() {
            if !part.is_hud() {
                draft.extras.colors[index] = look.colors[index];
            }
        }
        draft
    }

    /// Edits the light (`false`) or dark (`true`) variant. A draft with one look becomes a pair that starts with
    /// two equal variants; switching between the two keeps both.
    pub fn edit_variant(&mut self, dark: bool) {
        match self.pair.take() {
            None => {
                self.pair = Some(Pair {
                    mode: SchemeMode::System,
                    dark,
                    other: self.look(),
                });
            }
            Some(pair) if pair.dark == dark => self.pair = Some(pair),
            Some(pair) => {
                let current = self.look();
                *self = self.with_look(&pair.other);
                self.pair = Some(Pair {
                    mode: pair.mode,
                    dark,
                    other: current,
                });
            }
        }
    }

    /// Back to one look: the variant being edited stays.
    pub fn end_pair(&mut self) {
        self.pair = None;
    }

    pub fn set_scheme_mode(&mut self, mode: SchemeMode) {
        if let Some(pair) = &mut self.pair {
            pair.mode = mode;
        }
    }

    /// The light variant's background picture when it is not the dark one's: it needs its own file in the theme.
    fn light_picture(&self) -> Option<Picture> {
        let pair = self.pair.as_ref()?;
        let (dark, light) = if pair.dark {
            (self.picture.as_ref(), pair.other.picture.as_ref())
        } else {
            (pair.other.picture.as_ref(), self.picture.as_ref())
        };
        let light = light?;
        if dark.is_some_and(|dark| dark.bytes == light.bytes) {
            return None;
        }
        let extension = light
            .asset
            .rsplit_once('.')
            .map_or("png", |(_, extension)| extension);
        Some(Picture {
            asset: format!("background-light.{extension}"),
            ..light.clone()
        })
    }

    /// The theme the draft makes: with a pair, the dark variant is the base (what older launchers show) and the
    /// light one is written as `launcher.variants`.
    pub fn theme(&self) -> ModTheme {
        let Some(pair) = &self.pair else {
            return self.single_theme();
        };
        let (dark, light) = if pair.dark {
            (self.look(), pair.other.clone())
        } else {
            (pair.other.clone(), self.look())
        };
        let mut light = self.with_look(&light);
        if let Some(own) = self.light_picture() {
            light.picture = Some(own);
        }
        let mut theme = self.with_look(&dark).single_theme();
        let light = light.single_theme();
        if let (Some(base), Some(over)) = (theme.launcher.as_mut(), light.launcher.as_ref()) {
            base.variants = Some(LauncherVariants {
                mode: pair.mode,
                light: LauncherVariant::diff(base, over),
                dark: LauncherVariant::default(),
            });
        }
        theme
    }

    fn single_theme(&self) -> ModTheme {
        let (palette, parts, effects, blur) = self.extras.launcher_parts();
        let radius = STYLES
            .get(self.style)
            .map_or(STYLES[DEFAULT_STYLE].1, |(_, radius)| *radius);
        ModTheme {
            name: self.title(),
            author: None,
            description: None,
            tags: Vec::new(),
            launcher: Some(LauncherTheme {
                palette: LauncherPalette {
                    accent: Some(self.accent),
                    picture_text: self.text,
                    ..palette
                },
                parts,
                effects,
                blur,
                font_family: self
                    .extras
                    .font
                    .and_then(|font| mako_mods::FONT_FAMILIES.get(font))
                    .map(|name| (*name).to_owned()),
                corner_radius: Some(radius),
                background: self.picture.as_ref().map(|picture| LauncherBackground {
                    kind: BackgroundKind::Image,
                    file: Some(picture.asset.clone()),
                }),
                fit: self.picture.as_ref().map(|_| {
                    if self.contain {
                        BackgroundFit::Contain
                    } else {
                        BackgroundFit::Cover
                    }
                }),
                // Older launchers and games show only one figure: the first, on its side.
                art: self.figures.first().map(|figure| LauncherArt {
                    file: figure_asset(0, figure),
                    side: if figure.x < 0.5 {
                        ArtSide::Left
                    } else {
                        ArtSide::Right
                    },
                    scale: (figure.height / LEGACY_ART_HEIGHT)
                        .clamp(mako_mods::MIN_ART_SCALE, mako_mods::MAX_ART_SCALE),
                    opacity: figure.opacity,
                }),
                figures: self
                    .figures
                    .iter()
                    .enumerate()
                    .map(|(index, figure)| LauncherFigure {
                        file: figure_asset(index, figure),
                        x: figure.x,
                        y: figure.y,
                        height: figure.height,
                        opacity: figure.opacity,
                        flip: figure.flip,
                    })
                    .collect(),
                logo: self.logo.as_ref().map(|logo| logo.asset.clone()),
                dim: self.picture.as_ref().and(self.extras.dim),
                panel_opacity: self.extras.panel_opacity,
                gradient: self
                    .extras
                    .gradient
                    .map(|(from, to, angle_deg)| LauncherGradient {
                        from,
                        to,
                        angle_deg,
                    }),
                particles: self.extras.particles,
                hud: self.extras.hud(),
                sounds: LauncherSounds {
                    click: self.extras.sound(SoundSlot::Click).map(|s| s.asset.clone()),
                    hover: self.extras.sound(SoundSlot::Hover).map(|s| s.asset.clone()),
                    launch: self
                        .extras
                        .sound(SoundSlot::Launch)
                        .map(|s| s.asset.clone()),
                },
                ..LauncherTheme::default()
            }),
            menu_theme: None,
            wallpaper: None,
            // The game uses the same accent for its menus.
            accent: Some(self.accent),
            panel_opacity: None,
            crosshair: None,
            hud: None,
        }
    }

    /// A saved `.makotheme` as a draft, to edit it again: its name, accent, button style (the nearest of
    /// `STYLES`), text colour and pictures. Each picture goes through `picture_clean` again, as on import, so a
    /// file from elsewhere keeps no metadata. Reads the file: call off the main thread.
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let bundle = ThemeBundle::load_file(path)
            .map_err(|error| format!("That theme could not be opened: {error}."))?;
        let launcher = bundle
            .theme()
            .launcher()
            .ok_or("That theme has nothing for the launcher.")?;
        let Some(variants) = &launcher.variants else {
            return Self::read(path, &bundle, launcher);
        };
        // Both variants are read in full; the dark one is the draft's own, the light one its pair.
        let dark = Self::read(path, &bundle, &launcher.resolved(true))?;
        let light = Self::read(path, &bundle, &launcher.resolved(false))?;
        let editing_dark = variants.mode != SchemeMode::Light;
        let (mut draft, other) = if editing_dark {
            (dark, light.look())
        } else {
            (light, dark.look())
        };
        draft.pair = Some(Pair {
            mode: variants.mode,
            dark: editing_dark,
            other,
        });
        Ok(draft)
    }

    /// `launcher` (a theme's launcher section with its variant already laid over) as a draft.
    fn read(path: &Path, bundle: &ThemeBundle, launcher: &LauncherTheme) -> Result<Self, String> {
        let theme = bundle.theme();
        let picture = |slot: Slot, name: Option<&str>| -> Result<Option<Picture>, String> {
            let Some(name) = name else {
                return Ok(None);
            };
            let bytes = bundle
                .asset(name)
                .map_err(|error| format!("That theme could not be opened: {error}."))?;
            let bytes = crate::picture_clean::clean(&bytes)?;
            if bytes.len() as u64 > slot.kind().max_bytes() {
                return Err("A picture in that theme is larger than 8 MB.".into());
            }
            let extension = name
                .rsplit_once('.')
                .map_or("png", |(_, extension)| extension);
            Ok(Some(Picture {
                asset: format!("{}.{}", slot.stem(), extension.to_ascii_lowercase()),
                source: name.to_owned(),
                bytes: bytes.into(),
            }))
        };
        let background = launcher
            .background
            .as_ref()
            .filter(|background| background.kind == BackgroundKind::Image)
            .and_then(|background| background.file.as_deref());
        let radius = launcher.corner_radius.unwrap_or(STYLES[DEFAULT_STYLE].1);
        let style = STYLES
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (a.1 - radius).abs().total_cmp(&(b.1 - radius).abs()))
            .map_or(DEFAULT_STYLE, |(index, _)| index);
        let background_picture = picture(Slot::Background, background)?;
        let sound = |slot: SoundSlot, name: &Option<String>| -> Result<Option<Picture>, String> {
            let Some(name) = name.as_deref() else {
                return Ok(None);
            };
            let bytes = bundle
                .asset(name)
                .map_err(|error| format!("That theme could not be opened: {error}."))?;
            let extension = name
                .rsplit_once('.')
                .map_or("ogg", |(_, extension)| extension)
                .to_ascii_lowercase();
            Ok(Some(Picture {
                asset: format!("{}.{extension}", slot.stem()),
                source: name.to_owned(),
                bytes: bytes.into(),
            }))
        };
        let extras = Extras {
            dim: launcher.dim,
            panel_opacity: launcher.panel_opacity,
            gradient: launcher
                .gradient
                .map(|gradient| (gradient.from, gradient.to, gradient.angle_deg)),
            particles: launcher
                .particles
                .filter(|particles| particles.kind != ParticleKind::None),
            sounds: [
                sound(SoundSlot::Click, &launcher.sounds.click)?,
                sound(SoundSlot::Hover, &launcher.sounds.hover)?,
                sound(SoundSlot::Launch, &launcher.sounds.launch)?,
            ],
            images: [
                picture(Slot::TopBar, launcher.parts.top_bar.image.as_deref())?,
                picture(Slot::Sidebar, launcher.parts.sidebar.image.as_deref())?,
                picture(
                    Slot::PlayButton,
                    launcher.parts.play_button.image.as_deref(),
                )?,
            ],
            font: launcher.font_family.as_deref().and_then(|name| {
                mako_mods::FONT_FAMILIES
                    .iter()
                    .position(|known| known.eq_ignore_ascii_case(name))
            }),
            ..Extras::from_launcher(launcher)
        };
        Ok(Self {
            extras,
            name: theme.name.clone(),
            accent: launcher
                .palette
                .accent
                .or(theme.accent)
                .unwrap_or(SWATCHES[0]),
            style,
            background_source: background_picture.clone(),
            picture: background_picture,
            contain: launcher.fit == Some(BackgroundFit::Contain),
            file_id: path
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| mako_mods::active_theme::theme_id_valid(name))
                .map(str::to_owned),
            figures: if launcher.figures.is_empty() {
                // An older theme with one figure: placed where the launcher drew it.
                match (
                    &launcher.art,
                    picture(
                        Slot::Figure,
                        launcher.art.as_ref().map(|art| art.file.as_str()),
                    )?,
                ) {
                    (Some(art), Some(picture)) => {
                        let height = (LEGACY_ART_HEIGHT * art.scale).clamp(MIN_FIGURE_HEIGHT, 1.0);
                        vec![PlacedFigure {
                            picture,
                            x: if art.side == ArtSide::Left {
                                0.15
                            } else {
                                0.85
                            },
                            y: 1.0 - height / 2.0,
                            height,
                            opacity: art.opacity,
                            flip: false,
                            name: String::new(),
                        }]
                    }
                    _ => Vec::new(),
                }
            } else {
                launcher
                    .figures
                    .iter()
                    .map(|figure| {
                        let picture = picture(Slot::Figure, Some(figure.file.as_str()))?
                            .ok_or("A figure in that theme could not be read.")?;
                        Ok(PlacedFigure {
                            picture,
                            x: figure.x,
                            y: figure.y,
                            height: figure.height,
                            opacity: figure.opacity,
                            flip: figure.flip,
                            name: name_in_asset(&figure.file),
                        })
                    })
                    .collect::<Result<_, String>>()?
            },
            logo: picture(Slot::Logo, launcher.logo.as_deref())?,
            text: launcher.palette.picture_text,
            pair: None,
        })
    }

    /// The `.makotheme` file, checked by reading it back the way the launcher and the game do.
    pub fn file(&self) -> Result<(Vec<u8>, ThemeBundle), String> {
        let mut assets: BTreeMap<String, Vec<u8>> = [Slot::Background, Slot::Logo]
            .into_iter()
            .filter_map(|slot| self.slot(slot))
            .chain(self.extras.sounds.iter().flatten())
            .chain(self.extras.images.iter().flatten())
            .map(|asset| (asset.asset.clone(), asset.bytes.to_vec()))
            .collect();
        if let Some(light) = self.light_picture() {
            assets.insert(light.asset, light.bytes.to_vec());
        }
        for (index, figure) in self.figures.iter().enumerate() {
            assets.insert(figure_asset(index, figure), figure.picture.bytes.to_vec());
        }
        let bytes = self
            .theme()
            .to_file_bytes_with_assets(&assets)
            .map_err(|error| format!("Could not make the theme: {error}."))?;
        let bundle = ThemeBundle::from_bytes(bytes.clone())
            .map_err(|error| format!("Could not make the theme: {error}."))?;
        Ok((bytes, bundle))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn undo_and_redo_walk_the_drafts() {
        let mut history = History::default();
        let mut draft = Draft::default();
        for accent in [1, 2, 3] {
            let before = draft.clone();
            draft.accent = accent;
            history.record(before, true);
        }
        draft = history.undo(draft).unwrap();
        assert_eq!(draft.accent, 2);
        draft = history.undo(draft).unwrap();
        assert_eq!(draft.accent, 1);
        draft = history.redo(draft).unwrap();
        assert_eq!(draft.accent, 2);
        // A new edit drops what could be redone.
        let before = draft.clone();
        draft.accent = 9;
        history.record(before, true);
        assert!(!history.can_redo());
        assert_eq!(history.undo(draft).unwrap().accent, 2);
    }

    #[test]
    fn a_run_of_quick_edits_is_one_step() {
        let mut history = History::default();
        let mut draft = Draft::default();
        for (step, accent) in [10, 11, 12].into_iter().enumerate() {
            let before = draft.clone();
            draft.accent = accent;
            history.record(before, step == 2);
        }
        let draft = history.undo(draft).unwrap();
        assert_eq!(draft.accent, Draft::default().accent);
        assert!(!history.can_undo());
    }

    #[test]
    fn reset_puts_one_section_back() {
        let mut draft = Draft {
            accent: 7,
            style: 0,
            text: Some(1),
            ..Draft::default()
        };
        draft.extras.dim = Some(0.5);
        draft.reset(3);
        assert_eq!(draft.accent, Draft::default().accent);
        assert_eq!(draft.text, Some(1));
        draft.reset(0);
        assert_eq!(draft.extras.dim, None);
        draft.reset(4);
        draft.reset(6);
        assert_eq!(draft, Draft::default());
    }

    #[test]
    fn sounds_are_checked_by_content() {
        let dir = tempfile::tempdir().unwrap();
        let ogg = dir.path().join("pop.ogg");
        fs::write(&ogg, b"OggS\0\x02rest").unwrap();
        let sound = load_sound(ogg.to_str().unwrap(), None, SoundSlot::Hover).unwrap();
        assert_eq!(
            (sound.asset.as_str(), sound.source.as_str()),
            ("hover.ogg", "pop.ogg")
        );
        let wav = dir.path().join("go.wav");
        fs::write(&wav, b"RIFF\0\0\0\0WAVEfmt ").unwrap();
        assert_eq!(
            load_sound(wav.to_str().unwrap(), None, SoundSlot::Launch)
                .unwrap()
                .asset,
            "launch.wav"
        );
        let fake = dir.path().join("fake.ogg");
        fs::write(&fake, b"RIFF\0\0\0\0WAVE").unwrap();
        assert!(load_sound(fake.to_str().unwrap(), None, SoundSlot::Click).is_err());
        let mp3 = dir.path().join("a.mp3");
        fs::write(&mp3, b"ID3").unwrap();
        assert!(load_sound(mp3.to_str().unwrap(), None, SoundSlot::Click).is_err());
    }

    #[test]
    fn particle_controls_stay_in_range() {
        assert_eq!(particles(0, None, 50, 1.0), None);
        assert_eq!(particles(99, None, 50, 1.0), None);
        let snow = particles(2, Some(0xffffff), 999, 9.0).unwrap();
        assert_eq!(snow.kind, ParticleKind::Snow);
        assert_eq!(snow.density, Some(MAX_PARTICLE_DENSITY));
        assert_eq!(snow.speed, Some(MAX_PARTICLE_SPEED));
        assert_eq!(snow.color, Some(0xffffff));
    }

    #[test]
    fn the_extras_survive_a_save_and_reopen() {
        let mut draft = Draft {
            name: "Extras".into(),
            picture: Some(Picture {
                asset: "background.png".into(),
                source: "sky.png".into(),
                bytes: png().into(),
            }),
            ..Draft::default()
        };
        draft.extras = Extras {
            dim: Some(0.4),
            panel_opacity: Some(0.7),
            gradient: Some((0x203a5c, 0x07090d, 90.0)),
            particles: particles(1, None, 80, 1.5),
            sounds: [
                Some(Picture {
                    asset: "click.ogg".into(),
                    source: "tick.ogg".into(),
                    bytes: b"OggS-click".to_vec().into(),
                }),
                None,
                None,
            ],
            ..Extras::default()
        };
        draft
            .extras
            .apply(PartEdit::Color(PartColor::Button, Some(0xe0508a)));
        draft
            .extras
            .apply(PartEdit::Color(PartColor::HudCrosshair, Some(0x55ffff)));
        draft
            .extras
            .apply(PartEdit::Color(PartColor::HudHotbarTint, Some(0x331122)));
        draft
            .extras
            .apply(PartEdit::Number(PartNumber::Vignette, Some(0.4)));
        draft
            .extras
            .apply(PartEdit::Number(PartNumber::Blur, Some(99.0)));
        draft.extras.apply(PartEdit::Font(Some(1)));
        let (bytes, _) = draft.file().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("extras.makotheme");
        fs::write(&path, bytes).unwrap();
        let opened = Draft::from_file(&path).unwrap();
        assert_eq!(opened.extras.dim, Some(0.4));
        assert_eq!(opened.extras.panel_opacity, Some(0.7));
        assert_eq!(opened.extras.gradient, Some((0x203a5c, 0x07090d, 90.0)));
        assert_eq!(opened.extras.particles, particles(1, None, 80, 1.5));
        let click = opened.extras.sound(SoundSlot::Click).unwrap();
        assert_eq!(
            (click.asset.as_str(), &click.bytes[..]),
            ("click.ogg", &b"OggS-click"[..])
        );
        assert!(opened.extras.sound(SoundSlot::Hover).is_none());
        assert_eq!(opened.extras.color(PartColor::Button), Some(0xe0508a));
        assert_eq!(opened.extras.number(PartNumber::Vignette), Some(0.4));
        // A value past the format's limit is kept inside it.
        assert_eq!(opened.extras.number(PartNumber::Blur), Some(32.0));
        assert_eq!(opened.extras.font, Some(1));
        assert_eq!(opened.extras.color(PartColor::Card), None);
        let hud = opened.extras.hud();
        assert_eq!(
            (hud.crosshair, hud.hotbar_tint),
            (Some(0x55ffff), Some(0x331122))
        );
        assert_eq!(hud.widget_text, None);
    }

    #[test]
    fn colours_are_read_from_a_picture_and_an_accent_is_suggested() {
        let mut red_and_grey =
            image::RgbaImage::from_pixel(32, 32, image::Rgba([120, 120, 120, 255]));
        for pixel in red_and_grey.pixels_mut().take(300) {
            *pixel = image::Rgba([200, 30, 40, 255]);
        }
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(red_and_grey)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        let colors = picture_colors(&bytes, 5);
        assert!(colors.len() >= 2);
        let accent = suggest_accent(&colors).unwrap();
        assert!(
            (accent >> 16) > 150 && (accent & 0xff) < 100,
            "{accent:06x}"
        );
        assert!(picture_colors(b"not a picture", 5).is_empty());
        assert_eq!(suggest_accent(&[]), None);
    }

    #[test]
    fn the_frame_stays_inside_the_picture_and_keeps_the_window_shape() {
        let centre = Frame {
            zoom: 1.0,
            x: 0.5,
            y: 0.5,
        };
        // A wide picture: full height, the window's shape, in the middle.
        let (left, top, width, height) = crop_rect(3000, 1000, 1.5, centre);
        assert_eq!((top, height), (0, 1000));
        assert_eq!(width, 1500);
        assert_eq!(left, 750);
        // Zoomed twice at the far right corner: half the size, against the edges.
        let corner = Frame {
            zoom: 2.0,
            x: 1.0,
            y: 1.0,
        };
        assert_eq!(crop_rect(3000, 1000, 1.5, corner), (2250, 500, 750, 500));
        // A tall picture at zoom 1: full width.
        let (left, _, width, height) = crop_rect(1000, 3000, 1.5, centre);
        assert_eq!((left, width, height), (0, 1000, 667));
        // Out-of-range input is clamped, never outside the picture.
        let wild = Frame {
            zoom: 99.0,
            x: -5.0,
            y: 7.0,
        };
        let (left, top, width, height) = crop_rect(10, 10, 1.5, wild);
        assert!(left + width <= 10 && top + height <= 10 && width >= 1 && height >= 1);
    }

    #[test]
    fn framing_crops_from_the_picture_as_it_came_in() {
        let mut draft = Draft::default();
        assert!(draft.frame_background(None).is_err());
        let bytes = {
            let mut out = Vec::new();
            image::RgbImage::new(300, 100)
                .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
            out
        };
        draft.set_slot(
            Slot::Background,
            Some(Picture {
                asset: "background.png".into(),
                source: "wide.png".into(),
                bytes: bytes.into(),
            }),
        );
        let frame = Frame {
            zoom: 2.0,
            x: 0.5,
            y: 0.5,
        };
        draft.frame_background(Some(frame)).unwrap();
        let framed = image::load_from_memory(&draft.picture.as_ref().unwrap().bytes).unwrap();
        assert_eq!((framed.width(), framed.height()), (76, 50));
        // Framing again starts from the whole picture, not the cropped one.
        draft.frame_background(None).unwrap();
        let whole = image::load_from_memory(&draft.picture.as_ref().unwrap().bytes).unwrap();
        assert_eq!(whole.width(), 300);
        draft.contain = true;
        assert_eq!(
            draft.theme().launcher.unwrap().fit,
            Some(BackgroundFit::Contain)
        );
    }

    #[test]
    fn a_copied_file_is_found_in_clipboard_text() {
        assert_eq!(
            copied_path("file:///home/jan/My%20Pictures/a.png\n").as_deref(),
            Some("/home/jan/My Pictures/a.png")
        );
        assert_eq!(
            copied_path("# comment\nfile://localhost/tmp/b.jpg").as_deref(),
            Some("/tmp/b.jpg")
        );
        assert_eq!(
            copied_path("file:///C:/Users/a/c.webp").as_deref(),
            Some("C:/Users/a/c.webp")
        );
        assert_eq!(copied_path("  ~/x.png ").as_deref(), Some("~/x.png"));
        assert_eq!(copied_path("C:\\x.png").as_deref(), Some("C:\\x.png"));
        assert_eq!(copied_path("hello there"), None);
        assert_eq!(copied_path("https://example.com/a.png"), None);
        assert_eq!(copied_path(""), None);
        // A multi-byte first character after `file://` must not panic.
        assert_eq!(copied_path("file://é:/x"), None);
        assert!(copied_path("file:///é:/x").is_some());
    }

    #[test]
    fn a_pasted_logo_is_a_png_and_a_background_a_jpeg() {
        let pixels = vec![255u8; 16 * 16 * 4];
        let logo = pasted_picture(16, 16, pixels.clone(), Slot::Logo).unwrap();
        assert_eq!(logo.asset, "logo.png");
        let background = pasted_picture(16, 16, pixels, Slot::Background).unwrap();
        assert_eq!(background.asset, "background.jpg");
        assert_eq!(background.source, "Pasted picture");
    }

    fn png() -> Vec<u8> {
        let mut out = Vec::new();
        image::DynamicImage::new_rgba8(4, 2)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn sized_png(width: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::DynamicImage::new_rgba8(width, 2)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn pair_draft() -> Draft {
        let mut draft = Draft {
            name: "Pair".into(),
            accent: 0xe0508a,
            picture: Some(Picture {
                asset: "background.png".into(),
                source: "night.png".into(),
                bytes: sized_png(4).into(),
            }),
            ..Draft::default()
        };
        draft.extras.colors[PartColor::Window as usize] = Some(0x101018);
        draft.edit_variant(true);
        draft.edit_variant(false);
        // Editing light now: its own window colour, text ink and picture.
        draft.text = Some(TEXT_DARK);
        draft.extras.colors[PartColor::Window as usize] = Some(0xf3efe8);
        let day = Picture {
            asset: "background.png".into(),
            source: "day.png".into(),
            bytes: sized_png(6).into(),
        };
        draft.set_slot(Slot::Background, Some(day));
        draft
    }

    #[test]
    fn switching_between_variants_keeps_both() {
        let mut draft = pair_draft();
        assert!(matches!(&draft.pair, Some(pair) if !pair.dark));
        assert_eq!(draft.text, Some(TEXT_DARK));
        draft.edit_variant(true);
        assert_eq!(draft.text, None);
        assert_eq!(draft.extras.color(PartColor::Window), Some(0x101018));
        assert_eq!(draft.picture.as_ref().unwrap().source, "night.png");
        draft.edit_variant(false);
        assert_eq!(draft.extras.color(PartColor::Window), Some(0xf3efe8));
        assert_eq!(draft.picture.as_ref().unwrap().source, "day.png");
        // Shared fields do not move with the variant.
        assert_eq!(draft.accent, 0xe0508a);
        draft.end_pair();
        assert!(draft.pair.is_none());
    }

    #[test]
    fn a_pair_is_a_dark_base_with_a_light_override_and_opens_again() {
        let mut draft = pair_draft();
        draft.set_scheme_mode(SchemeMode::Light);
        let (bytes, bundle) = draft.file().unwrap();
        let launcher = bundle.theme().launcher().unwrap();
        // Older launchers read the base: the dark variant.
        assert_eq!(launcher.palette.bg, Some(0x101018));
        assert_eq!(launcher.palette.picture_text, None);
        let variants = launcher.variants.as_ref().unwrap();
        assert_eq!(variants.mode, SchemeMode::Light);
        assert_eq!(variants.light.palette.bg, Some(0xf3efe8));
        assert_eq!(variants.light.palette.picture_text, Some(TEXT_DARK));
        // Only what differs is written; the accent is shared.
        assert_eq!(variants.light.palette.accent, None);
        assert_eq!(
            variants.light.background.as_ref().unwrap().file.as_deref(),
            Some("background-light.png")
        );
        assert!(bundle.asset("background-light.png").is_ok());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pair.makotheme");
        fs::write(&path, bytes).unwrap();
        let opened = Draft::from_file(&path).unwrap();
        // Mode "always light": the light variant opens for editing.
        let pair = opened.pair.as_ref().unwrap();
        assert!(!pair.dark);
        assert_eq!(pair.mode, SchemeMode::Light);
        assert_eq!(opened.text, Some(TEXT_DARK));
        assert_eq!(opened.extras.color(PartColor::Window), Some(0xf3efe8));
        assert_eq!(
            pair.other.colors[PartColor::Window as usize],
            Some(0x101018)
        );
        assert_eq!(pair.other.text, None);
        assert_eq!(opened.accent, 0xe0508a);
    }

    #[test]
    fn a_pair_whose_variants_share_a_picture_writes_it_once() {
        let mut draft = pair_draft();
        let night = draft.pair.as_ref().unwrap().other.picture.clone();
        draft.set_slot(Slot::Background, night);
        let (_, bundle) = draft.file().unwrap();
        assert!(bundle.asset("background-light.png").is_err());
        let launcher = bundle.theme().launcher().unwrap();
        assert!(
            launcher
                .variants
                .as_ref()
                .unwrap()
                .light
                .background
                .is_none()
        );
    }

    #[test]
    fn a_saved_theme_opens_again_as_the_same_draft() {
        let draft = Draft {
            name: "Night".into(),
            accent: 0xe0508a,
            style: 2,
            picture: Some(Picture {
                asset: "background.png".into(),
                source: "sky.png".into(),
                bytes: png().into(),
            }),
            figures: vec![PlacedFigure {
                picture: Picture {
                    asset: "figure.png".into(),
                    source: "me.png".into(),
                    bytes: png().into(),
                },
                x: 0.2,
                y: 0.4,
                height: 0.5,
                opacity: 0.8,
                flip: true,
                name: String::new(),
            }],
            logo: None,
            text: Some(TEXT_DARK),
            contain: true,
            background_source: None,
            file_id: None,
            extras: Extras::default(),
            pair: None,
        };
        let (bytes, _) = draft.file().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("night.makotheme");
        fs::write(&path, bytes).unwrap();
        let opened = Draft::from_file(&path).unwrap();
        assert_eq!(opened.name, "Night");
        assert_eq!(opened.accent, 0xe0508a);
        assert_eq!(opened.style, 2);
        assert_eq!(opened.figures.len(), 1);
        let figure = &opened.figures[0];
        assert!(
            figure.flip && (figure.x - 0.2).abs() < 1e-6 && (figure.opacity - 0.8).abs() < 1e-6
        );
        assert_eq!(opened.text, Some(TEXT_DARK));
        assert!(opened.contain);
        assert_eq!(opened.file_id.as_deref(), Some("night.makotheme"));
        assert_eq!(opened.background_source, opened.picture);
        assert_eq!(opened.picture.unwrap().asset, "background.png");
        assert!(opened.logo.is_none());
        assert!(Draft::from_file(&dir.path().join("missing.makotheme")).is_err());
    }

    #[test]
    fn layer_names_are_cleaned_and_survive_saving_and_opening() {
        assert_eq!(clean_name("  Big  Surfer!! #2 "), "big surfer 2");
        assert_eq!(clean_name("Ünï"), "n");
        assert_eq!(clean_name("***"), "");
        assert_eq!(clean_name(&"a".repeat(40)).len(), MAX_FIGURE_NAME);
        assert_eq!(name_in_asset("figure-2-big-surfer.png"), "big surfer");
        assert_eq!(name_in_asset("figure-2.png"), "");
        assert_eq!(name_in_asset("figure-x-big.png"), "");
        assert_eq!(name_in_asset("surfer-1.png"), "");

        let picture = Picture {
            asset: "figure.png".into(),
            source: "me.png".into(),
            bytes: png().into(),
        };
        let mut draft = Draft::default();
        let mut first = PlacedFigure::new(picture.clone());
        let mut second = PlacedFigure::new(picture);
        assert!(second.rename("Big Surfer"));
        assert!(!second.rename("big   surfer"));
        first.x = 0.1;
        draft.figures = vec![first, second];
        let (bytes, bundle) = draft.file().unwrap();
        let launcher = bundle.theme().launcher().unwrap();
        assert_eq!(launcher.figures[0].file, "figure-1.png");
        assert_eq!(launcher.figures[1].file, "figure-2-big-surfer.png");

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("names.makotheme");
        fs::write(&path, bytes).unwrap();
        let opened = Draft::from_file(&path).unwrap();
        let names: Vec<_> = opened.figures.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["", "big surfer"]);
        // The name follows its figure when the order changes, and one without a name stays `figure-n`.
        let mut moved = opened;
        moved.figures.swap(0, 1);
        let (_, bundle) = moved.file().unwrap();
        let files: Vec<_> = bundle
            .theme()
            .launcher()
            .unwrap()
            .figures
            .iter()
            .map(|f| f.file.clone())
            .collect();
        assert_eq!(files, ["figure-1-big-surfer.png", "figure-2.png"]);
    }

    #[test]
    fn an_older_theme_with_one_art_opens_as_one_placed_figure() {
        let theme = ModTheme {
            name: "Old".into(),
            author: None,
            description: None,
            tags: Vec::new(),
            launcher: Some(LauncherTheme {
                art: Some(LauncherArt {
                    file: "girl.png".into(),
                    side: ArtSide::Left,
                    scale: 1.0,
                    opacity: 0.9,
                }),
                ..LauncherTheme::default()
            }),
            menu_theme: None,
            wallpaper: None,
            accent: None,
            panel_opacity: None,
            crosshair: None,
            hud: None,
        };
        let assets = BTreeMap::from([("girl.png".to_owned(), png())]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.makotheme");
        fs::write(&path, theme.to_file_bytes_with_assets(&assets).unwrap()).unwrap();
        let draft = Draft::from_file(&path).unwrap();
        assert_eq!(draft.figures.len(), 1);
        let figure = &draft.figures[0];
        assert!(figure.x < 0.5 && (figure.height - 0.78).abs() < 1e-6);
        assert!(
            (figure.y + figure.height / 2.0 - 1.0).abs() < 1e-6,
            "stands on the bottom"
        );
    }

    #[test]
    fn figures_are_added_up_to_the_limit_and_kept_in_reach() {
        let mut draft = Draft::default();
        let picture = Picture {
            asset: "figure.png".into(),
            source: "a.png".into(),
            bytes: png().into(),
        };
        for _ in 0..MAX_FIGURES + 2 {
            draft.set_slot(Slot::Figure, Some(picture.clone()));
        }
        assert_eq!(draft.figures.len(), MAX_FIGURES);
        let figure = &mut draft.figures[0];
        figure.place(9.0, -9.0);
        assert_eq!((figure.x, figure.y), (1.5, -0.5));
        figure.resize(0.0);
        assert_eq!(figure.height, MIN_FIGURE_HEIGHT);
        draft.file().unwrap();
        draft.set_slot(Slot::Figure, None);
        assert!(draft.figures.is_empty());
    }

    #[test]
    fn hex_colours_with_and_without_hash() {
        assert_eq!(parse_hex("#E0508a"), Some(0xe0508a));
        assert_eq!(parse_hex(" 0772fe "), Some(0x0772fe));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("#zz0000"), None);
        assert_eq!(hex(0x0772fe), "#0772fe");
    }

    #[test]
    fn the_file_reads_back_with_the_choices() {
        let draft = Draft {
            name: "  Sunset  ".into(),
            accent: 0xe0508a,
            style: 2,
            picture: Some(Picture {
                asset: "background.png".into(),
                source: "sunset.png".into(),
                bytes: png().into(),
            }),
            figures: vec![PlacedFigure::new(Picture {
                asset: "figure.png".into(),
                source: "diver.png".into(),
                bytes: png().into(),
            })],
            logo: Some(Picture {
                asset: "logo.png".into(),
                source: "mark.png".into(),
                bytes: png().into(),
            }),
            text: Some(TEXT_DARK),
            contain: false,
            background_source: None,
            file_id: None,
            extras: Extras::default(),
            pair: None,
        };
        let (bytes, bundle) = draft.file().unwrap();
        let theme = ModTheme::from_file_bytes(&bytes).unwrap();
        assert_eq!(theme.name, "Sunset");
        assert_eq!(theme.accent, Some(0xe0508a));
        let launcher = theme.launcher().unwrap();
        assert_eq!(launcher.palette.accent, Some(0xe0508a));
        assert_eq!(launcher.corner_radius, Some(22.0));
        assert_eq!(
            launcher.background,
            Some(LauncherBackground {
                kind: BackgroundKind::Image,
                file: Some("background.png".into()),
            })
        );
        assert_eq!(bundle.asset("background.png").unwrap(), png());
        // The first figure is also the single art older launchers read; it stands right of the middle.
        let art = launcher.art.as_ref().unwrap();
        assert_eq!(
            (art.file.as_str(), art.side),
            ("figure-1.png", ArtSide::Right)
        );
        assert_eq!(launcher.figures.len(), 1);
        assert_eq!(launcher.figures[0].file, "figure-1.png");
        assert_eq!(launcher.logo.as_deref(), Some("logo.png"));
        assert_eq!(launcher.palette.picture_text, Some(TEXT_DARK));
        assert_eq!(bundle.asset("figure-1.png").unwrap(), png());
        assert_eq!(bundle.asset("logo.png").unwrap(), png());
    }

    #[test]
    fn an_empty_draft_is_a_valid_theme_named_my_theme() {
        let (bytes, _) = Draft::default().file().unwrap();
        let theme = ModTheme::from_file_bytes(&bytes).unwrap();
        assert_eq!(theme.name, ModTheme::DEFAULT_NAME);
        assert_eq!(theme.launcher().unwrap().background, None);
        assert_eq!(theme.launcher().unwrap().corner_radius, Some(10.0));
    }

    #[test]
    fn a_phone_photo_reaches_the_theme_upright_and_without_its_gps() {
        use crate::picture_clean::tests::{GPS, contains, halves, jpeg_of, with_exif};
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("IMG_0001.jpg");
        fs::write(&photo, with_exif(&jpeg_of(&halves()), 6)).unwrap();
        let picture = load_picture(photo.to_str().unwrap(), None, Slot::Background).unwrap();
        assert!(!contains(&picture.bytes, GPS));
        let draft = Draft {
            picture: Some(picture),
            ..Draft::default()
        };
        let (bytes, bundle) = draft.file().unwrap();
        assert!(!contains(&bytes, GPS));
        let saved = bundle.asset("background.jpg").unwrap();
        let upright = image::load_from_memory(&saved).unwrap();
        assert_eq!((upright.width(), upright.height()), (20, 40));
    }

    #[test]
    fn pictures_are_checked_before_they_are_used() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("Sky Photo.PNG");
        fs::write(&good, png()).unwrap();
        let picture = load_picture(good.to_str().unwrap(), None, Slot::Background).unwrap();
        assert_eq!(picture.asset, "background.png");
        assert_eq!(picture.source, "Sky Photo.PNG");
        assert_eq!(
            load_picture(good.to_str().unwrap(), None, Slot::Logo)
                .unwrap()
                .asset,
            "logo.png"
        );
        assert_eq!(
            load_picture(good.to_str().unwrap(), None, Slot::Figure)
                .unwrap()
                .asset,
            "figure.png"
        );
        // A logo must be a PNG, and the content must match the name.
        let jpeg = dir.path().join("photo.jpg");
        fs::write(&jpeg, png()).unwrap();
        assert!(load_picture(jpeg.to_str().unwrap(), None, Slot::Background).is_err());
        assert!(load_picture(jpeg.to_str().unwrap(), None, Slot::Logo).is_err());

        let fake = dir.path().join("fake.jpg");
        fs::write(&fake, b"not a picture").unwrap();
        assert!(load_picture(fake.to_str().unwrap(), None, Slot::Background).is_err());
        let text = dir.path().join("notes.txt");
        fs::write(&text, b"hi").unwrap();
        assert!(load_picture(text.to_str().unwrap(), None, Slot::Background).is_err());
        assert!(load_picture("", None, Slot::Background).is_err());
        assert!(
            load_picture(
                dir.path().join("missing.png").to_str().unwrap(),
                None,
                Slot::Background
            )
            .is_err()
        );
    }
}
