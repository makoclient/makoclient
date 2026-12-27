// Options that only the 1.21.11 client has, stored in the shared options.txt
// under their vanilla 1.21.11 keys and with vanilla defaults and ranges.
//
// Options both versions understand (FOV, render distance, max framerate,
// VSync, brightness, chat, skin parts, binds of the 1.8.9 actions, ...) stay
// in their `GameOptions` fields. This file holds everything else: one value
// per `Setting` and one bind per `ModernBind`. Unknown keys still land in the
// `GameOptions` extras, so nothing a player wrote is lost.

pub use mako_protocol::v774::configuration::serverbound::ClientInformation;
use winit::keyboard::KeyCode;

use crate::game_options::{Clouds, GameOptions, Particles, SmoothLighting};
use crate::keybinds::{Action, Bind};

const KEY_PREFIX: &str = "key_";
/// The 1.21.11 render and simulation distance slider maximum.
pub const MAX_DISTANCE: u8 = 32;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Toggle(bool),
    Int {
        min: i32,
        max: i32,
        default: i32,
    },
    Float {
        min: f32,
        max: f32,
        step: f32,
        default: f32,
    },
    /// A slider over whole steps, stored as the step divided by `per_one` (measured: Entity
    /// Distance stores quarters, Chunk Fade twentieths, each with an equal slice of the slider).
    Steps {
        min: i32,
        max: i32,
        per_one: i32,
        default: f32,
    },
    /// A slider over whole powers: the value is `10^(position / 100)`.
    Log {
        min: i32,
        max: i32,
        default: f32,
    },
    /// Stored as one of the tokens; the value is the token index.
    Choice {
        tokens: &'static [&'static str],
        default: u8,
    },
}

impl Kind {
    fn default_value(self) -> f32 {
        match self {
            Self::Toggle(on) => f32::from(u8::from(on)),
            Self::Int { default, .. } => default as f32,
            Self::Float { default, .. }
            | Self::Log { default, .. }
            | Self::Steps { default, .. } => default,
            Self::Choice { default, .. } => f32::from(default),
        }
    }

    /// Clamps and snaps a value into the option's range.
    pub fn clamp(self, value: f32) -> f32 {
        if !value.is_finite() {
            return self.default_value();
        }
        match self {
            Self::Toggle(_) => f32::from(u8::from(value >= 0.5)),
            Self::Int { min, max, .. } => value.round().clamp(min as f32, max as f32),
            Self::Float { min, max, step, .. } => {
                let snapped = if step > 0.0 {
                    min + ((value - min) / step).round() * step
                } else {
                    value
                };
                snapped.clamp(min, max)
            }
            Self::Steps {
                min, max, per_one, ..
            } => {
                let step = (value * per_one as f32).round();
                step.clamp(min as f32, max as f32) / per_one as f32
            }
            Self::Log { min, max, .. } => value.clamp(power(min as f32), power(max as f32)),
            Self::Choice { tokens, .. } => value.round().clamp(0.0, (tokens.len() - 1) as f32),
        }
    }

    /// Slider position (0..1) of a value; toggles and choices are not sliders.
    pub fn normalize(self, value: f32) -> f32 {
        let (min, max) = match self {
            Self::Int { min, max, .. } => return int_position(value, min, max),
            Self::Steps {
                min, max, per_one, ..
            } => return int_position((value * per_one as f32).round(), min, max),
            Self::Float { min, max, .. } => (min, max),
            Self::Log { min, max, .. } => {
                let position = (self.clamp(value).log10() * 100.0).round();
                return (position - min as f32) / (max - min) as f32;
            }
            _ => return 0.0,
        };
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    }

    pub fn denormalize(self, t: f32) -> f32 {
        let (min, max) = match self {
            Self::Int { min, max, .. } => return int_at(t, min, max) as f32,
            Self::Steps {
                min, max, per_one, ..
            } => return int_at(t, min, max) as f32 / per_one as f32,
            Self::Float { min, max, .. } => (min, max),
            Self::Log { min, max, .. } => {
                return power((min as f32 + (max - min) as f32 * t.clamp(0.0, 1.0)).round());
            }
            _ => return self.default_value(),
        };
        self.clamp(min + (max - min) * t.clamp(0.0, 1.0))
    }

    pub fn is_slider(self) -> bool {
        matches!(
            self,
            Self::Int { .. } | Self::Float { .. } | Self::Log { .. } | Self::Steps { .. }
        )
    }
}

/// Where the real client's slider handle stands for a whole value: each value owns an equal
/// slice and the handle sits in its middle, except at the two ends (measured: Sprint Window 7
/// of 0 to 10 stands at 7.5/11).
pub fn int_position(value: f32, min: i32, max: i32) -> f32 {
    let (min, max) = (min as f32, max as f32);
    if value <= min {
        0.0
    } else if value >= max {
        1.0
    } else {
        (value + 0.5 - min) / (max + 1.0 - min)
    }
}

/// The whole value under a slider position.
pub fn int_at(t: f32, min: i32, max: i32) -> i32 {
    let span = (max + 1 - min) as f32;
    (min + (t.clamp(0.0, 1.0) * span).floor() as i32).min(max)
}

fn power(position: f32) -> f32 {
    10_f32.powf(position / 100.0)
}

const fn toggle(on: bool) -> Kind {
    Kind::Toggle(on)
}

const fn int(min: i32, max: i32, default: i32) -> Kind {
    Kind::Int { min, max, default }
}

const fn float(min: f32, max: f32, step: f32, default: f32) -> Kind {
    Kind::Float {
        min,
        max,
        step,
        default,
    }
}

const fn steps(min: i32, max: i32, per_one: i32, default: f32) -> Kind {
    Kind::Steps {
        min,
        max,
        per_one,
        default,
    }
}

/// The real client keeps the exact slider place of these (run 52132202498: 0.4683098... for a
/// volume shown as 46 %).
const fn part(default: f32) -> Kind {
    float(0.0, 1.0, 0.0, default)
}

const PERCENT: Kind = part(1.0);

macro_rules! settings {
    ($($name:ident => $key:literal, $kind:expr;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Setting { $($name),* }

        impl Setting {
            pub const ALL: &'static [Setting] = &[$(Setting::$name),*];
            pub const COUNT: usize = Self::ALL.len();

            pub fn key(self) -> &'static str {
                match self { $(Self::$name => $key),* }
            }

            pub fn kind(self) -> Kind {
                match self { $(Self::$name => $kind),* }
            }
        }
    };
}

settings! {
    // Video Settings
    InactivityFpsLimit => "inactivityFpsLimit", Kind::Choice { tokens: &["minimized", "afk"], default: 1 };
    GraphicsPreset => "graphicsPreset", Kind::Choice { tokens: &["fast", "fancy", "fabulous", "custom"], default: 1 };
    BiomeBlend => "biomeBlendRadius", int(0, 7, 2);
    ChunkBuilder => "prioritizeChunkUpdates", int(0, 2, 1);
    SimulationDistance => "simulationDistance", int(5, 32, 12);
    EntityDistance => "entityDistanceScaling", steps(2, 20, 4, 1.0);
    CloudRange => "cloudRange", int(2, 128, 64);
    CutoutLeaves => "cutoutLeaves", toggle(true);
    WeatherRadius => "weatherRadius", int(3, 10, 10);
    TextureFiltering => "textureFiltering", int(0, 2, 1);
    Anisotropy => "maxAnisotropyBit", int(1, 3, 1);
    ImprovedTransparency => "improvedTransparency", toggle(false);
    AutosaveIndicator => "showAutosaveIndicator", toggle(true);
    Vignette => "vignette", toggle(true);
    AttackIndicator => "attackIndicator", int(0, 2, 1);
    ChunkFade => "chunkSectionFadeInTime", steps(0, 40, 20, 0.75);
    // Controls
    ToggleCrouch => "toggleCrouch", toggle(false);
    ToggleSprint => "toggleSprint", toggle(false);
    ToggleAttack => "toggleAttack", toggle(false);
    ToggleUse => "toggleUse", toggle(false);
    AutoJump => "autoJump", toggle(false);
    SprintWindow => "sprintWindow", int(0, 10, 7);
    OperatorItemsTab => "operatorItemsTab", toggle(false);
    // Mouse Settings
    ScrollSensitivity => "mouseWheelSensitivity", Kind::Log { min: -200, max: 100, default: 1.0 };
    DiscreteScroll => "discrete_mouse_scroll", toggle(false);
    InvertMouseX => "invertXMouse", toggle(false);
    AllowCursorChanges => "allowCursorChanges", toggle(true);
    RawInput => "rawMouseInput", toggle(true);
    Touchscreen => "touchscreen", toggle(false);
    // Music & Sounds
    VolumeMaster => "soundCategory_master", PERCENT;
    VolumeMusic => "soundCategory_music", PERCENT;
    VolumeRecord => "soundCategory_record", PERCENT;
    VolumeWeather => "soundCategory_weather", PERCENT;
    VolumeBlock => "soundCategory_block", PERCENT;
    VolumeHostile => "soundCategory_hostile", PERCENT;
    VolumeNeutral => "soundCategory_neutral", PERCENT;
    VolumePlayer => "soundCategory_player", PERCENT;
    VolumeAmbient => "soundCategory_ambient", PERCENT;
    VolumeVoice => "soundCategory_voice", PERCENT;
    VolumeUi => "soundCategory_ui", PERCENT;
    ShowSubtitles => "showSubtitles", toggle(false);
    DirectionalAudio => "directionalAudio", toggle(false);
    MusicFrequency => "musicFrequency", Kind::Choice { tokens: &["DEFAULT", "FREQUENT", "CONSTANT"], default: 0 };
    MusicToast => "musicToast", Kind::Choice { tokens: &["never", "pause", "pause_and_toast"], default: 0 };
    // Chat Settings
    TextBackgroundOpacity => "textBackgroundOpacity", part(0.5);
    ChatLineSpacing => "chatLineSpacing", part(0.0);
    ChatDelay => "chatDelay", steps(0, 60, 10, 0.0);
    Narrator => "narrator", int(0, 3, 0);
    AutoSuggestions => "autoSuggestions", toggle(true);
    HideMatchedNames => "hideMatchedNames", toggle(true);
    OnlyShowSecureChat => "onlyShowSecureChat", toggle(false);
    SaveChatDrafts => "saveChatDrafts", toggle(false);
    // Skin Customization
    MainHand => "mainHand", Kind::Choice { tokens: &["left", "right"], default: 1 };
    // Online Options
    RealmsNotifications => "realmsNotifications", toggle(true);
    AllowServerListing => "allowServerListing", toggle(true);
    // Font Settings
    JapaneseGlyphVariants => "japaneseGlyphVariants", toggle(false);
    // Accessibility Settings
    HighContrast => "highContrast", toggle(false);
    MenuBlur => "menuBackgroundBlurriness", int(0, 10, 5);
    BackgroundForChatOnly => "backgroundForChatOnly", toggle(true);
    NotificationTime => "notificationDisplayTime", steps(5, 100, 10, 1.0);
    ScreenEffectScale => "screenEffectScale", PERCENT;
    FovEffectScale => "fovEffectScale", PERCENT;
    DarknessEffectScale => "darknessEffectScale", PERCENT;
    DamageTilt => "damageTiltStrength", PERCENT;
    GlintSpeed => "glintSpeed", part(0.5);
    GlintStrength => "glintStrength", part(0.75);
    HideLightningFlashes => "hideLightningFlashes", toggle(false);
    MonochromeLogo => "darkMojangStudiosBackground", toggle(false);
    PanoramaSpeed => "panoramaScrollSpeed", PERCENT;
    HideSplashTexts => "hideSplashTexts", toggle(false);
    NarratorHotkey => "narratorHotkey", toggle(true);
    RotateWithMinecart => "rotateWithMinecart", toggle(false);
    HighContrastBlockOutline => "highContrastBlockOutline", toggle(false);
}

impl Setting {
    fn index(self) -> usize {
        self as usize
    }

    /// Settings a graphics preset owns: changing one makes the preset Custom.
    pub fn in_quality_section(self) -> bool {
        matches!(
            self,
            Self::BiomeBlend
                | Self::MenuBlur
                | Self::ChunkBuilder
                | Self::SimulationDistance
                | Self::EntityDistance
                | Self::CloudRange
                | Self::CutoutLeaves
                | Self::WeatherRadius
                | Self::TextureFiltering
                | Self::Anisotropy
                | Self::ImprovedTransparency
        )
    }
}

/// The volume settings in Music & Sounds order, with the mixer category.
pub const VOLUMES: [(Setting, Option<mako_audio::Category>); 11] = {
    use mako_audio::Category as C;
    [
        (Setting::VolumeMaster, Some(C::Master)),
        (Setting::VolumeMusic, Some(C::Music)),
        (Setting::VolumeRecord, Some(C::Record)),
        (Setting::VolumeWeather, Some(C::Weather)),
        (Setting::VolumeBlock, Some(C::Block)),
        (Setting::VolumeHostile, Some(C::Hostile)),
        (Setting::VolumeNeutral, Some(C::Neutral)),
        (Setting::VolumePlayer, Some(C::Player)),
        (Setting::VolumeAmbient, Some(C::Ambient)),
        (Setting::VolumeVoice, None),
        (Setting::VolumeUi, None),
    ]
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BindCategory {
    Movement,
    Misc,
    Multiplayer,
    Gameplay,
    Inventory,
    Creative,
    Spectator,
    Debug,
}

impl BindCategory {
    /// Key Binds screen order.
    pub const ALL: [Self; 8] = [
        Self::Movement,
        Self::Misc,
        Self::Multiplayer,
        Self::Gameplay,
        Self::Inventory,
        Self::Creative,
        Self::Spectator,
        Self::Debug,
    ];

    pub fn translation(self) -> (&'static str, &'static str) {
        match self {
            Self::Movement => ("key.category.minecraft.movement", "Movement"),
            Self::Misc => ("key.category.minecraft.misc", "Miscellaneous"),
            Self::Multiplayer => ("key.category.minecraft.multiplayer", "Multiplayer"),
            Self::Gameplay => ("key.category.minecraft.gameplay", "Gameplay"),
            Self::Inventory => ("key.category.minecraft.inventory", "Inventory"),
            Self::Creative => ("key.category.minecraft.creative", "Creative Mode"),
            Self::Spectator => ("key.category.minecraft.spectator", "Spectator"),
            Self::Debug => ("key.category.minecraft.debug", "Debug"),
        }
    }
}

/// The 1.21.11 category of a bind both versions share; `None` for the
/// 1.8.9 streaming binds, which 1.21.11 does not have.
pub fn shared_category(action: Action) -> Option<BindCategory> {
    Some(match action {
        Action::Attack | Action::Use | Action::PickBlock => BindCategory::Gameplay,
        Action::Drop | Action::Inventory | Action::Hotbar(_) => BindCategory::Inventory,
        Action::Forward
        | Action::Left
        | Action::Back
        | Action::Right
        | Action::Jump
        | Action::Sneak
        | Action::Sprint => BindCategory::Movement,
        Action::Chat | Action::PlayerList | Action::Command => BindCategory::Multiplayer,
        Action::Screenshot
        | Action::TogglePerspective
        | Action::SmoothCamera
        | Action::Fullscreen => BindCategory::Misc,
        Action::SpectatorOutlines => BindCategory::Spectator,
        Action::StreamStartStop
        | Action::StreamPauseUnpause
        | Action::StreamCommercials
        | Action::StreamToggleMic => return None,
    })
}

/// The 1.21.11 English name of a shared bind (translation key, fallback).
pub fn shared_name(action: Action) -> (String, String) {
    let fallback = match action {
        Action::Forward => "Walk Forward".to_string(),
        Action::Back => "Walk Backward".to_string(),
        Action::Drop => "Drop Selected Item".to_string(),
        Action::Inventory => "Open/Close Inventory".to_string(),
        Action::SpectatorOutlines => "Highlight Players".to_string(),
        other => other.label(),
    };
    (action.id(), fallback)
}

macro_rules! binds {
    ($($name:ident => $id:literal, $label:literal, $category:ident, $default:expr;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ModernBind { $($name),* }

        impl ModernBind {
            pub const ALL: &'static [ModernBind] = &[$(ModernBind::$name),*];
            pub const COUNT: usize = Self::ALL.len();

            pub fn id(self) -> &'static str {
                match self { $(Self::$name => $id),* }
            }

            pub fn fallback(self) -> &'static str {
                match self { $(Self::$name => $label),* }
            }

            pub fn category(self) -> BindCategory {
                match self { $(Self::$name => BindCategory::$category),* }
            }

            pub fn default_bind(self) -> Bind {
                match self { $(Self::$name => $default),* }
            }
        }
    };
}

const fn key(code: KeyCode) -> Bind {
    Bind::Key(code)
}

binds! {
    SwapOffhand => "key.swapOffhand", "Swap Item With Off Hand", Inventory, key(KeyCode::KeyF);
    ToggleGui => "key.toggleGui", "Toggle GUI", Misc, key(KeyCode::F1);
    SpectatorShaders => "key.toggleSpectatorShaderEffects", "Toggle Spectator Shader Effects", Misc, key(KeyCode::F4);
    Advancements => "key.advancements", "Advancements", Misc, key(KeyCode::KeyL);
    QuickActions => "key.quickActions", "Quick Actions", Misc, key(KeyCode::KeyG);
    SocialInteractions => "key.socialInteractions", "Social Interactions Screen", Multiplayer, key(KeyCode::KeyP);
    SaveToolbar => "key.saveToolbarActivator", "Save Hotbar Activator", Creative, key(KeyCode::KeyC);
    LoadToolbar => "key.loadToolbarActivator", "Load Hotbar Activator", Creative, key(KeyCode::KeyX);
    SpectatorHotbar => "key.spectatorHotbar", "Select On Hotbar", Spectator, Bind::Mouse(2);
    DebugOverlay => "key.debug.overlay", "Toggle Overlay", Debug, key(KeyCode::F3);
    DebugModifier => "key.debug.modifier", "Debug Modifier Key", Debug, key(KeyCode::F3);
    DebugReloadChunk => "key.debug.reloadChunk", "Reload Chunks", Debug, key(KeyCode::KeyA);
    DebugShowHitboxes => "key.debug.showHitboxes", "Show Hitboxes", Debug, key(KeyCode::KeyB);
    DebugClearChat => "key.debug.clearChat", "Clear Chat", Debug, key(KeyCode::KeyD);
    DebugCrash => "key.debug.crash", "Debug Crash", Debug, key(KeyCode::KeyC);
    DebugCopyLocation => "key.debug.copyLocation", "Copy Location", Debug, key(KeyCode::KeyC);
    DebugShowChunkBorders => "key.debug.showChunkBorders", "Show Chunk Boundaries", Debug, key(KeyCode::KeyG);
    DebugAdvancedTooltips => "key.debug.showAdvancedTooltips", "Show Advanced Tooltips", Debug, key(KeyCode::KeyH);
    DebugCopyData => "key.debug.copyRecreateCommand", "Copy Data", Debug, key(KeyCode::KeyI);
    DebugSpectate => "key.debug.spectate", "Cycle Spectator", Debug, key(KeyCode::KeyN);
    DebugGameMode => "key.debug.switchGameMode", "Game Mode Switcher", Debug, key(KeyCode::F4);
    DebugOptions => "key.debug.debugOptions", "Debug Options", Debug, key(KeyCode::F6);
    DebugFocusPause => "key.debug.focusPause", "Toggle Lost Focus Pause", Debug, key(KeyCode::KeyP);
    DebugDumpTextures => "key.debug.dumpDynamicTextures", "Dump Dynamic Textures", Debug, key(KeyCode::KeyS);
    DebugDumpVersion => "key.debug.dumpVersion", "Dump Version Info", Debug, key(KeyCode::KeyV);
    DebugReloadPacks => "key.debug.reloadResourcePacks", "Reload Resource Packs", Debug, key(KeyCode::KeyT);
    DebugProfiling => "key.debug.profiling", "Start/Stop Profiling", Debug, key(KeyCode::KeyL);
    DebugProfilingChart => "key.debug.profilingChart", "Profiling Chart", Debug, key(KeyCode::Digit1);
    DebugFpsCharts => "key.debug.fpsCharts", "FPS Charts", Debug, key(KeyCode::Digit2);
    DebugNetworkCharts => "key.debug.networkCharts", "Network Charts", Debug, key(KeyCode::Digit3);
}

impl ModernBind {
    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModernOptions {
    values: [f32; Setting::COUNT],
    binds: [Bind; ModernBind::COUNT],
}

impl Default for ModernOptions {
    fn default() -> Self {
        Self {
            values: std::array::from_fn(|i| Setting::ALL[i].kind().default_value()),
            binds: std::array::from_fn(|i| ModernBind::ALL[i].default_bind()),
        }
    }
}

impl ModernOptions {
    pub fn get(&self, setting: Setting) -> f32 {
        self.values[setting.index()]
    }

    pub fn set(&mut self, setting: Setting, value: f32) {
        self.values[setting.index()] = setting.kind().clamp(value);
    }

    pub fn on(&self, setting: Setting) -> bool {
        self.get(setting) >= 0.5
    }

    pub fn int(&self, setting: Setting) -> i32 {
        self.get(setting).round() as i32
    }

    pub fn toggle(&mut self, setting: Setting) {
        let on = self.on(setting);
        self.set(setting, f32::from(u8::from(!on)));
    }

    /// Next token of a choice or next step of an integer, wrapping around.
    pub fn cycle(&mut self, setting: Setting) {
        match setting.kind() {
            Kind::Toggle(_) => self.toggle(setting),
            Kind::Choice { tokens, .. } => {
                let next = (self.int(setting) + 1) % tokens.len() as i32;
                self.set(setting, next as f32);
            }
            Kind::Int { min, max, .. } => {
                let next = self.int(setting) + 1;
                self.set(setting, if next > max { min } else { next } as f32);
            }
            Kind::Float { .. } | Kind::Log { .. } | Kind::Steps { .. } => {}
        }
    }

    pub fn bind(&self, bind: ModernBind) -> Bind {
        self.binds[bind.index()]
    }

    pub fn set_bind(&mut self, which: ModernBind, bind: Bind) {
        if !bind.is_reserved() {
            self.binds[which.index()] = bind;
        }
    }

    /// Every 1.21.11-only bind is at its default.
    pub fn binds_default(&self) -> bool {
        ModernBind::ALL
            .iter()
            .all(|b| self.bind(*b) == b.default_bind())
    }

    pub fn reset_binds(&mut self) {
        self.binds = std::array::from_fn(|i| ModernBind::ALL[i].default_bind());
    }

    /// Reads one options.txt line; false when the key is not a 1.21.11 one.
    pub fn apply(&mut self, key: &str, value: &str) -> bool {
        if let Some(id) = key.strip_prefix(KEY_PREFIX)
            && let Some(which) = ModernBind::ALL.iter().find(|b| b.id() == id)
        {
            if let Some(bind) = parse_bind(value) {
                self.set_bind(*which, bind);
            }
            return true;
        }
        let Some(setting) = Setting::ALL.iter().copied().find(|s| s.key() == key) else {
            return false;
        };
        // The real client writes choices in quotes.
        let value = value.trim().trim_matches('"');
        let parsed = match setting.kind() {
            Kind::Toggle(_) => match value {
                "true" | "1" | "1.0" => Some(1.0),
                "false" | "0" | "0.0" => Some(0.0),
                _ => None,
            },
            Kind::Choice { tokens, .. } => tokens
                .iter()
                .position(|t| t.eq_ignore_ascii_case(value))
                .map(|i| i as f32),
            Kind::Int { .. } | Kind::Float { .. } | Kind::Log { .. } | Kind::Steps { .. } => {
                value.parse::<f32>().ok().filter(|v| v.is_finite())
            }
        };
        if let Some(v) = parsed {
            self.set(setting, v);
        }
        true
    }

    pub fn write(&self, line: &mut impl FnMut(&str, String)) {
        for setting in Setting::ALL {
            let value = self.get(*setting);
            let text = match setting.kind() {
                Kind::Toggle(_) => (value >= 0.5).to_string(),
                Kind::Int { .. } => (value as i32).to_string(),
                Kind::Float { .. } | Kind::Log { .. } | Kind::Steps { .. } => format!("{value}"),
                Kind::Choice { tokens, .. } => tokens[value as usize].to_string(),
            };
            line(setting.key(), text);
        }
        for which in ModernBind::ALL {
            line(
                &format!("{KEY_PREFIX}{}", which.id()),
                self.bind(*which).code().to_string(),
            );
        }
    }
}

/// What the Preset slider sets (read from the real client's options.txt after each press, run
/// 52131342865).
struct Preset {
    smooth_lighting: SmoothLighting,
    particles: Particles,
    clouds: Clouds,
    mipmap_levels: u8,
    entity_shadows: bool,
    render_distance: u8,
    settings: [(Setting, f32); 11],
}

fn preset(index: u8) -> Preset {
    use Setting as S;
    let fast = index == 0;
    let fabulous = index == 2;
    let pick = |low: f32, mid: f32, high: f32| {
        if fast {
            low
        } else if fabulous {
            high
        } else {
            mid
        }
    };
    Preset {
        smooth_lighting: if fast {
            SmoothLighting::Off
        } else {
            SmoothLighting::Maximum
        },
        particles: if fast {
            Particles::Decreased
        } else {
            Particles::All
        },
        clouds: if fast { Clouds::Fast } else { Clouds::Fancy },
        mipmap_levels: if fast { 2 } else { 4 },
        entity_shadows: !fast,
        render_distance: [8, 16, 32][usize::from(index.min(2))],
        settings: [
            (S::BiomeBlend, pick(1.0, 2.0, 2.0)),
            (S::ChunkBuilder, pick(0.0, 1.0, 1.0)),
            (S::SimulationDistance, pick(6.0, 12.0, 12.0)),
            (S::EntityDistance, pick(0.75, 1.0, 1.25)),
            (S::MenuBlur, pick(2.0, 5.0, 5.0)),
            (S::CloudRange, pick(32.0, 64.0, 128.0)),
            (S::CutoutLeaves, pick(0.0, 1.0, 1.0)),
            (S::ImprovedTransparency, pick(0.0, 0.0, 1.0)),
            (S::WeatherRadius, pick(5.0, 10.0, 10.0)),
            (S::TextureFiltering, pick(0.0, 1.0, 2.0)),
            (S::Anisotropy, pick(1.0, 1.0, 2.0)),
        ],
    }
}

/// Applies a graphics preset (0 Fast, 1 Fancy, 2 Fabulous!). Custom changes nothing but its name.
pub fn apply_graphics_preset(options: &mut GameOptions, index: u8) {
    options
        .modern
        .set(Setting::GraphicsPreset, f32::from(index));
    if index > 2 {
        return;
    }
    let preset = preset(index);
    options.smooth_lighting = preset.smooth_lighting;
    options.particles = preset.particles;
    options.clouds = preset.clouds;
    options.mipmap_levels = preset.mipmap_levels;
    options.entity_shadows = preset.entity_shadows;
    options.render_distance = preset.render_distance;
    for (setting, value) in preset.settings {
        options.modern.set(setting, value);
    }
}

/// A bind value from options.txt: the numeric code the shared file uses, or
/// a vanilla 1.21.11 name such as `key.keyboard.w` or `key.mouse.left`.
pub fn parse_bind(value: &str) -> Option<Bind> {
    let value = value.trim();
    if let Ok(code) = value.parse::<i32>() {
        return Bind::from_code(code);
    }
    if let Some(name) = value.strip_prefix("key.mouse.") {
        let index = match name {
            "left" => 0,
            "right" => 1,
            "middle" => 2,
            number => number.parse::<u8>().ok()?.checked_sub(1)?,
        };
        return (index < 16).then_some(Bind::Mouse(index));
    }
    let name = value.strip_prefix("key.keyboard.")?;
    if name == "unknown" {
        return Some(Bind::None);
    }
    Bind::key(vanilla_key(name)?)
}

fn vanilla_key(name: &str) -> Option<KeyCode> {
    use KeyCode as K;
    const LETTERS: [KeyCode; 26] = [
        K::KeyA,
        K::KeyB,
        K::KeyC,
        K::KeyD,
        K::KeyE,
        K::KeyF,
        K::KeyG,
        K::KeyH,
        K::KeyI,
        K::KeyJ,
        K::KeyK,
        K::KeyL,
        K::KeyM,
        K::KeyN,
        K::KeyO,
        K::KeyP,
        K::KeyQ,
        K::KeyR,
        K::KeyS,
        K::KeyT,
        K::KeyU,
        K::KeyV,
        K::KeyW,
        K::KeyX,
        K::KeyY,
        K::KeyZ,
    ];
    const DIGITS: [KeyCode; 10] = [
        K::Digit0,
        K::Digit1,
        K::Digit2,
        K::Digit3,
        K::Digit4,
        K::Digit5,
        K::Digit6,
        K::Digit7,
        K::Digit8,
        K::Digit9,
    ];
    const PAD: [KeyCode; 10] = [
        K::Numpad0,
        K::Numpad1,
        K::Numpad2,
        K::Numpad3,
        K::Numpad4,
        K::Numpad5,
        K::Numpad6,
        K::Numpad7,
        K::Numpad8,
        K::Numpad9,
    ];
    const F: [KeyCode; 15] = [
        K::F1,
        K::F2,
        K::F3,
        K::F4,
        K::F5,
        K::F6,
        K::F7,
        K::F8,
        K::F9,
        K::F10,
        K::F11,
        K::F12,
        K::F13,
        K::F14,
        K::F15,
    ];
    let bytes = name.as_bytes();
    if bytes.len() == 1 {
        let b = bytes[0];
        return match b {
            b'a'..=b'z' => Some(LETTERS[usize::from(b - b'a')]),
            b'0'..=b'9' => Some(DIGITS[usize::from(b - b'0')]),
            _ => None,
        };
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()) {
        return F.get(n.checked_sub(1)?).copied();
    }
    if let Some(n) = name
        .strip_prefix("keypad.")
        .and_then(|n| n.parse::<usize>().ok())
    {
        return PAD.get(n).copied();
    }
    Some(match name {
        "space" => K::Space,
        "left.shift" => K::ShiftLeft,
        "right.shift" => K::ShiftRight,
        "left.control" => K::ControlLeft,
        "right.control" => K::ControlRight,
        "left.alt" => K::AltLeft,
        "right.alt" => K::AltRight,
        "left.win" => K::SuperLeft,
        "right.win" => K::SuperRight,
        "tab" => K::Tab,
        "enter" => K::Enter,
        "escape" => K::Escape,
        "backspace" => K::Backspace,
        "grave.accent" => K::Backquote,
        "minus" => K::Minus,
        "equal" => K::Equal,
        "left.bracket" => K::BracketLeft,
        "right.bracket" => K::BracketRight,
        "backslash" => K::Backslash,
        "semicolon" => K::Semicolon,
        "apostrophe" => K::Quote,
        "comma" => K::Comma,
        "period" => K::Period,
        "slash" => K::Slash,
        "caps.lock" => K::CapsLock,
        "up" => K::ArrowUp,
        "down" => K::ArrowDown,
        "left" => K::ArrowLeft,
        "right" => K::ArrowRight,
        "insert" => K::Insert,
        "delete" => K::Delete,
        "home" => K::Home,
        "end" => K::End,
        "page.up" => K::PageUp,
        "page.down" => K::PageDown,
        "keypad.add" => K::NumpadAdd,
        "keypad.subtract" => K::NumpadSubtract,
        "keypad.multiply" => K::NumpadMultiply,
        "keypad.divide" => K::NumpadDivide,
        "keypad.decimal" => K::NumpadDecimal,
        "keypad.enter" => K::NumpadEnter,
        "keypad.equal" => K::NumpadEqual,
        _ => return None,
    })
}

/// The 1.21.11 locale code (`de_de`) of a shared `lang` value (`de_DE`).
pub fn locale(options: &GameOptions) -> String {
    options.lang.to_ascii_lowercase()
}

/// The shared `lang` value for a 1.21.11 locale code: the 1.8.9 client
/// reads `de_DE`, the 1.21.11 client either form.
pub fn shared_lang(code: &str) -> String {
    match code.split_once('_') {
        Some((language, region)) => {
            format!(
                "{}_{}",
                language.to_ascii_lowercase(),
                region.to_ascii_uppercase()
            )
        }
        None => code.to_string(),
    }
}

/// The 1.21.11 render distance, clamped to the vanilla
/// 1.21.11 slider range.
pub fn render_distance(options: &GameOptions) -> u8 {
    options.render_distance.clamp(2, MAX_DISTANCE)
}

/// Client Information as vanilla 1.21.11 sends it, from the options.
pub fn client_information(options: &GameOptions) -> ClientInformation {
    ClientInformation {
        locale: locale(options),
        view_distance: render_distance(options) as i8,
        chat_mode: i32::from(options.chat_mode()),
        chat_colors: options.chat_colors,
        skin_parts: options.skin_parts_byte(),
        main_hand: options.modern.int(Setting::MainHand),
        text_filtering: false,
        server_listings: options.modern.on(Setting::AllowServerListing),
        particle_status: options.particles as i32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_options::{ChatVisibility, Particles, SkinPart};

    #[test]
    fn defaults_match_vanilla_1_21_11() {
        let m = ModernOptions::default();
        assert_eq!(m.int(Setting::SimulationDistance), 12);
        assert_eq!(m.int(Setting::BiomeBlend), 2);
        assert_eq!(m.get(Setting::EntityDistance), 1.0);
        assert_eq!(m.int(Setting::CloudRange), 64);
        assert_eq!(m.int(Setting::ChunkBuilder), 1);
        assert_eq!(m.get(Setting::ChunkFade), 0.75);
        assert_eq!(m.int(Setting::SprintWindow), 7);
        assert_eq!(m.int(Setting::AttackIndicator), 1);
        assert_eq!(m.int(Setting::MainHand), 1);
        assert_eq!(m.get(Setting::TextBackgroundOpacity), 0.5);
        assert!(m.on(Setting::AllowServerListing));
        assert!(!m.on(Setting::InvertMouseX));
        assert_eq!(m.bind(ModernBind::SwapOffhand), Bind::Key(KeyCode::KeyF));
        assert_eq!(m.bind(ModernBind::ToggleGui), Bind::Key(KeyCode::F1));
    }

    #[test]
    fn keys_are_unique_and_do_not_clash_with_shared_ones() {
        let shared = GameOptions::default().to_text();
        let mut seen = std::collections::HashSet::new();
        for setting in Setting::ALL {
            assert!(seen.insert(setting.key()), "{} twice", setting.key());
        }
        for which in ModernBind::ALL {
            assert!(seen.insert(which.id()), "{} twice", which.id());
            assert!(Action::ALL.iter().all(|a| a.id() != which.id()));
        }
        // GameOptions writes the 1.21.11 keys too, each exactly once.
        for setting in Setting::ALL {
            let prefix = format!("{}:", setting.key());
            assert_eq!(
                shared.lines().filter(|l| l.starts_with(&prefix)).count(),
                1,
                "{}",
                setting.key()
            );
        }
    }

    #[test]
    fn options_txt_round_trip_keeps_every_1_21_11_value() {
        let mut options = GameOptions::default();
        let m = &mut options.modern;
        m.set(Setting::SimulationDistance, 20.0);
        m.set(Setting::GraphicsPreset, 2.0);
        m.set(Setting::EntityDistance, 2.5);
        m.set(Setting::ChunkFade, 0.0);
        m.set(Setting::VolumeMusic, 0.25);
        m.set(Setting::VolumeUi, 0.0);
        m.set(Setting::MusicToast, 2.0);
        m.set(Setting::MainHand, 0.0);
        m.toggle(Setting::InvertMouseX);
        m.toggle(Setting::ToggleCrouch);
        m.set(Setting::SprintWindow, 3.0);
        m.set(Setting::ScrollSensitivity, 2.5);
        m.set_bind(ModernBind::SwapOffhand, Bind::Key(KeyCode::KeyR));
        m.set_bind(ModernBind::DebugOverlay, Bind::None);
        let text = options.to_text();
        assert!(text.contains("\nsimulationDistance:20\n"));
        assert!(text.contains("\ngraphicsPreset:fabulous\n"));
        assert!(text.contains("\nsoundCategory_music:0.25\n"));
        assert!(text.contains("\nmusicToast:pause_and_toast\n"));
        assert!(text.contains("\nmainHand:left\n"));
        assert!(text.contains("\ninvertXMouse:true\n"));
        assert_eq!(GameOptions::parse(&text), options);
    }

    #[test]
    fn bad_values_keep_the_default_and_ranges_clamp() {
        let text = "simulationDistance:99\nentityDistanceScaling:NaN\ngraphicsPreset:ultra\n\
                    invertXMouse:maybe\nsoundCategory_master:-3\nkey_key.swapOffhand:junk\n";
        let options = GameOptions::parse(text);
        let m = &options.modern;
        assert_eq!(m.int(Setting::SimulationDistance), 32);
        assert_eq!(m.get(Setting::EntityDistance), 1.0);
        assert_eq!(m.int(Setting::GraphicsPreset), 1);
        assert!(!m.on(Setting::InvertMouseX));
        assert_eq!(m.get(Setting::VolumeMaster), 0.0);
        assert_eq!(m.bind(ModernBind::SwapOffhand), Bind::Key(KeyCode::KeyF));
    }

    #[test]
    fn vanilla_key_names_are_read() {
        assert_eq!(parse_bind("key.keyboard.w"), Some(Bind::Key(KeyCode::KeyW)));
        assert_eq!(
            parse_bind("key.keyboard.left.shift"),
            Some(Bind::Key(KeyCode::ShiftLeft))
        );
        assert_eq!(
            parse_bind("key.keyboard.f11"),
            Some(Bind::Key(KeyCode::F11))
        );
        assert_eq!(parse_bind("key.keyboard.unknown"), Some(Bind::None));
        assert_eq!(parse_bind("key.mouse.left"), Some(Bind::Mouse(0)));
        assert_eq!(parse_bind("key.mouse.4"), Some(Bind::Mouse(3)));
        assert_eq!(parse_bind("17"), Some(Bind::Key(KeyCode::KeyW)));
        assert_eq!(parse_bind("key.keyboard.nope"), None);
        let options = GameOptions::parse("key_key.jump:key.keyboard.j\n");
        assert_eq!(options.keys.get(Action::Jump), Bind::Key(KeyCode::KeyJ));
    }

    #[test]
    fn client_information_follows_the_options() {
        let mut options = GameOptions::default();
        options.render_distance = 48;
        options.lang = "de_DE".into();
        options.chat_visibility = ChatVisibility::CommandsOnly;
        options.chat_colors = false;
        options.particles = Particles::Minimal;
        options.set_skin_part(SkinPart::Hat, false);
        options.modern.set(Setting::MainHand, 0.0);
        options.modern.toggle(Setting::AllowServerListing);
        let info = client_information(&options);
        assert_eq!(info.locale, "de_de");
        assert_eq!(info.view_distance, 32);
        assert_eq!(info.chat_mode, 1);
        assert!(!info.chat_colors);
        assert_eq!(info.skin_parts, 0x7f & !0x40);
        assert_eq!(info.main_hand, 0);
        assert!(!info.server_listings);
        assert_eq!(info.particle_status, 2);
        assert_eq!(shared_lang("de_de"), "de_DE");
    }

    #[test]
    fn presets_set_what_the_real_client_sets() {
        let mut options = GameOptions::default();
        apply_graphics_preset(&mut options, 0);
        assert_eq!(options.render_distance, 8);
        assert_eq!(options.particles, Particles::Decreased);
        assert_eq!(options.mipmap_levels, 2);
        assert!(!options.entity_shadows);
        assert!(!options.modern.on(Setting::CutoutLeaves));
        assert_eq!(options.modern.get(Setting::EntityDistance), 0.75);
        apply_graphics_preset(&mut options, 2);
        assert_eq!(options.render_distance, 32);
        assert_eq!(options.clouds, Clouds::Fancy);
        assert!(options.modern.on(Setting::ImprovedTransparency));
        assert_eq!(options.modern.int(Setting::CloudRange), 128);
        let before = options.clone();
        apply_graphics_preset(&mut options, 3);
        assert_eq!(options.modern.int(Setting::GraphicsPreset), 3);
        assert_eq!(options.render_distance, before.render_distance);
        assert_eq!(options.modern.int(Setting::CloudRange), 128);
    }

    #[test]
    fn cycling_wraps() {
        let mut m = ModernOptions::default();
        m.set(Setting::AttackIndicator, 2.0);
        m.cycle(Setting::AttackIndicator);
        assert_eq!(m.int(Setting::AttackIndicator), 0);
        m.cycle(Setting::MusicFrequency);
        assert_eq!(m.int(Setting::MusicFrequency), 1);
    }

    /// Presses along the two sliders of the real client and what options.txt held afterwards
    /// (run 52131342865): the distance from the middle of the window, the value.
    #[test]
    fn sliders_over_steps_store_what_the_real_client_stores() {
        let at = |x: f32| (x - 5.0 - 4.0 + 0.5) / 142.0;
        let distance = Setting::EntityDistance.kind();
        for (x, want) in [
            (9.0, 0.5),
            (20.0, 0.75),
            (30.0, 1.0),
            (45.0, 1.5),
            (60.0, 2.0),
            (80.0, 2.75),
            (100.0, 3.5),
            (130.0, 4.5),
            (151.0, 5.0),
        ] {
            assert_eq!(distance.denormalize(at(x)), want, "entity distance at {x}");
        }
        let fade = Setting::ChunkFade.kind();
        for (x, want) in [
            (9.0, 0.0),
            (30.0, 0.3),
            (50.0, 0.55),
            (80.0, 1.0),
            (120.0, 1.6),
            (151.0, 2.0),
        ] {
            assert_eq!(fade.denormalize(at(x)), want, "chunk fade at {x}");
        }
        let left = |x: f32| (x + 155.0 - 4.0 + 0.5) / 142.0;
        let delay = Setting::ChatDelay.kind();
        let notification = Setting::NotificationTime.kind();
        for (x, seconds, times) in [
            (-142.0, 0.4, 1.1),
            (-113.0, 1.6, 3.1),
            (-85.0, 2.8, 4.9),
            (-60.0, 3.9, 6.6),
            (-33.0, 5.0, 8.5),
        ] {
            assert_eq!(delay.denormalize(left(x)), seconds, "chat delay at {x}");
            assert_eq!(notification.denormalize(left(x)), times, "times at {x}");
        }
    }

    #[test]
    fn choices_are_read_with_the_quotes_of_the_real_client() {
        let options = GameOptions::parse(
            "mainHand:\"left\"\ngraphicsPreset:\"fabulous\"\nrenderClouds:\"fast\"\n",
        );
        assert_eq!(options.modern.int(Setting::MainHand), 0);
        assert_eq!(options.modern.int(Setting::GraphicsPreset), 2);
        assert_eq!(options.clouds, Clouds::Fast);
    }
}
