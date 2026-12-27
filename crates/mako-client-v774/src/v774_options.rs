// The 1.21.11 Options screens: Options, Video Settings, Controls with Mouse
// Settings and Key Binds, Music & Sounds, Chat Settings, Language with Font
// Settings, Skin Customization, Online Options and Accessibility Settings.
//
// Option names, value texts and order follow vanilla 1.21.11; every visible
// string is looked up in the player's 1.21.11 language file at runtime (with an
// English fallback when the file is missing). Screens are a header with the
// title, a scrolling list of rows (two 150-wide widgets or one 310-wide one,
// 25 units apart) and a footer with Done, like the vanilla options lists.
//
// Drawing does not allocate: labels are written into buffers the screen owns.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::LazyLock;
use std::time::Instant;

use mako_assets::MinecraftDir;
use mako_render::{Ui, Weight, rgb, rgba};
use winit::event::MouseButton;
use winit::keyboard::KeyCode;

use crate::game_options::{
    ChatVisibility, Clouds, GameOptions, Particles, SkinPart, Slider, SmoothLighting, UNLIMITED_FPS,
};
use crate::keybinds::{Action, Bind, write_key_label};
use crate::v774_edit::{Field, Mods};
use crate::v774_focus::{Way, step};
use crate::v774_settings::{self, BindCategory, Kind, MAX_DISTANCE, ModernBind, Setting};
use crate::widgets::Rect;

pub type Lang = HashMap<String, String>;

const TEXT_SIZE: f32 = 8.0;
/// The most characters the Language page's search box takes.
const SEARCH_MAX: usize = 32;
const HEADER: f32 = 33.0;
const FOOTER: f32 = 33.0;
const ROW: f32 = 25.0;
const LANGUAGE_ROW: f32 = 18.0;
/// The frame round the name of a group of key binds.
const HEADING_H: f32 = 17.0;
const LIST_PAD: f32 = 4.0;
/// The Language page's header holds a search box below the title and its footer a note over the
/// buttons (measured on the real frame: separators at GUI rows 34 and 187).
const LANGUAGE_HEADER: f32 = 36.0;
const LANGUAGE_FOOTER: f32 = 53.0;
/// Key bind rows are 20 apart and start 2 below the header separator; the key button is 75 wide at
/// 38 right of the centre, Reset 50 wide at 118, the name starts 168 left, the scroll bar sits at 178.
const BIND_ROW: f32 = 20.0;
const BIND_TOP: f32 = 2.0;
/// Row tops of the Options page (real frame: buttons at GUI rows 29, 87, 111 ... 183; the row
/// between FOV and Skin holds Online, which a hosted game does not show).
const MAIN_ROWS: [f32; 7] = [29.0, 53.0, 87.0, 111.0, 135.0, 159.0, 183.0];
const BUTTON_H: f32 = 20.0;
const HALF_W: f32 = 150.0;
const WIDE_W: f32 = 310.0;
const DONE_W: f32 = 200.0;
const KNOB_W: f32 = 8.0;
/// The space a button keeps free left and right of its label.
const LABEL_MARGIN: f32 = 2.0;

/// Alpha of the list background texture (112 of 255) and of the separator lines (51 and 191).
const LIST_SHADE: f32 = 112.0 / 255.0;
/// The Statistics list is shaded less (real frame: 0.73 of the sky above the tab bar).
const STATS_SHADE: f32 = 64.0 / 255.0;
const SEPARATOR_LIGHT: f32 = 51.0 / 255.0;
const SEPARATOR_DARK: f32 = 191.0 / 255.0;

const WHITE: u32 = 0xffffff;
/// The Language page's accuracy note (the brightest pixel of the real frame's text).
const LANGUAGE_NOTE: u32 = 0xb8b8b8;
const TEXT: u32 = 0xe0e0e0;
const HOVER: u32 = 0xffffa0;
const DISABLED: u32 = 0xa0a0a0;
/// The bar before a key that something else uses too.
const CONFLICT: u32 = 0xffff00;
const CAPTURE: u32 = 0xffff55;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Options,
    Online,
    Skin,
    Sounds,
    Video,
    Controls,
    Mouse,
    KeyBinds,
    Language,
    Font,
    Chat,
    Accessibility,
    /// Credits & Attribution: three buttons (real frame `credits_screen`).
    Credits,
    /// The credits roll behind the Credits button (no widgets; Esc goes back).
    Roll,
}

impl Page {
    fn title(self) -> (&'static str, &'static str) {
        match self {
            Self::Options => ("options.title", "Options"),
            Self::Online => ("options.online.title", "Online Options"),
            Self::Skin => ("options.skinCustomisation.title", "Skin Customization"),
            Self::Sounds => ("options.sounds.title", "Music & Sound Options"),
            Self::Video => ("options.videoTitle", "Video Settings"),
            Self::Controls => ("controls.title", "Controls"),
            Self::Mouse => ("options.mouse_settings.title", "Mouse Settings"),
            Self::KeyBinds => ("controls.keybinds.title", "Key Binds"),
            Self::Language => ("options.language.title", "Language"),
            Self::Font => ("options.font.title", "Font Settings"),
            Self::Chat => ("options.chat.title", "Chat Settings"),
            Self::Accessibility => ("options.accessibility.title", "Accessibility Settings"),
            Self::Credits | Self::Roll => (
                "credits_and_attribution.screen.title",
                "Credits and Attribution",
            ),
        }
    }

    /// The button text that opens this page.
    fn link(self) -> (&'static str, &'static str) {
        match self {
            Self::Options => ("menu.options", "Options..."),
            Self::Online => ("options.online", "Online..."),
            Self::Skin => ("options.skinCustomisation", "Skin Customization..."),
            Self::Sounds => ("options.sounds", "Music & Sounds..."),
            Self::Video => ("options.video", "Video Settings..."),
            Self::Controls => ("options.controls", "Controls..."),
            Self::Mouse => ("options.mouse_settings", "Mouse Settings..."),
            Self::KeyBinds => ("controls.keybinds", "Key Binds..."),
            Self::Language => ("options.language", "Language..."),
            Self::Font => ("options.font", "Font Settings..."),
            Self::Chat => ("options.chat", "Chat Settings..."),
            Self::Accessibility => ("options.accessibility", "Accessibility Settings..."),
            Self::Credits | Self::Roll => (
                "options.credits_and_attribution",
                "Credits & Attribution...",
            ),
        }
    }

    fn parent(self) -> Option<Self> {
        match self {
            Self::Options => None,
            Self::Mouse | Self::KeyBinds => Some(Self::Controls),
            Self::Font => Some(Self::Language),
            Self::Roll => Some(Self::Credits),
            _ => Some(Self::Options),
        }
    }

    fn rows(self) -> &'static [Row] {
        match self {
            Self::Options => MAIN,
            Self::Online => ONLINE,
            Self::Skin => SKIN,
            Self::Sounds => SOUNDS,
            Self::Video => VIDEO,
            Self::Controls => CONTROLS,
            Self::Mouse => MOUSE,
            Self::Font => FONT,
            Self::Chat => CHAT,
            Self::Accessibility => ACCESSIBILITY,
            Self::Credits => CREDITS,
            Self::KeyBinds | Self::Language | Self::Roll => &[],
        }
    }
}

/// One option on a screen: a shared `GameOptions` field or a 1.21.11 setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opt {
    Fov,
    RenderDistance,
    MaxFps,
    Vsync,
    GuiScale,
    Fullscreen,
    FullscreenResolution,
    Gamma,
    SmoothLighting,
    Clouds,
    Particles,
    Mipmap,
    EntityShadows,
    ViewBobbing,
    Sensitivity,
    InvertY,
    ChatVisibility,
    ChatColors,
    ChatLinks,
    ChatLinksPrompt,
    ChatOpacity,
    ChatScale,
    ChatWidth,
    ChatHeightFocused,
    ChatHeightUnfocused,
    ReducedDebugInfo,
    ForceUnicode,
    Skin(SkinPart),
    M(Setting),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Opt(Opt),
    Link(Page),
    /// An enabled button that does nothing yet (the text screens behind Credits & Attribution).
    Plain(&'static str, &'static str),
    /// A button for a screen this client does not have yet.
    Off(&'static str, &'static str),
    /// Resource Packs...: asks the game to open the pack list.
    Packs,
    /// Music & Sounds "Device": the output the sound plays on.
    Device,
    /// "Narrator: Not Available": this client has no narrator.
    Narrator,
    /// The Options page's Difficulty button with its lock; changing it is not wired.
    Difficulty,
}

impl Item {
    /// Rotate with Minecarts needs a world with the experiment Minecart Improvements, whose carts
    /// we do not have; without it the real button is grey (`1.21.11-screens-tips`, `access`).
    fn usable(self) -> bool {
        !matches!(self, Self::Off(..) | Self::Narrator)
            && self != Self::Opt(Opt::M(Setting::RotateWithMinecart))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Pair(Item, Item),
    Left(Item),
    Wide(Item),
    Header(&'static str, &'static str),
}

const fn o(opt: Opt) -> Item {
    Item::Opt(opt)
}

const fn m(setting: Setting) -> Item {
    Item::Opt(Opt::M(setting))
}

const fn pair(left: Item, right: Item) -> Row {
    Row::Pair(left, right)
}

const MAIN: &[Row] = &[
    pair(o(Opt::Fov), Item::Difficulty),
    Row::Left(Item::Link(Page::Online)),
    pair(Item::Link(Page::Skin), Item::Link(Page::Sounds)),
    pair(Item::Link(Page::Video), Item::Link(Page::Controls)),
    pair(Item::Link(Page::Language), Item::Link(Page::Chat)),
    pair(Item::Packs, Item::Link(Page::Accessibility)),
    pair(
        Item::Off("options.telemetry", "Telemetry Data..."),
        Item::Link(Page::Credits),
    ),
];

/// What the real client's Attribution and Licenses buttons ask to open (oracle run 50590948443).
const ATTRIBUTION_URL: &str = "https://aka.ms/MinecraftJavaAttribution";
const LICENSES_URL: &str = "https://aka.ms/MinecraftJavaLicenses";
const ACCESSIBILITY_URL: &str = "https://aka.ms/MinecraftJavaAccessibility";

const CREDITS: &[Row] = &[
    Row::Wide(Item::Plain(
        "credits_and_attribution.button.credits",
        "Credits",
    )),
    Row::Wide(Item::Plain(
        "credits_and_attribution.button.attribution",
        "Attribution",
    )),
    Row::Wide(Item::Plain(
        "credits_and_attribution.button.licenses",
        "Licenses",
    )),
];

const ONLINE: &[Row] = &[pair(
    m(Setting::RealmsNotifications),
    m(Setting::AllowServerListing),
)];

const SKIN: &[Row] = &[
    pair(o(Opt::Skin(SkinPart::Cape)), o(Opt::Skin(SkinPart::Jacket))),
    pair(
        o(Opt::Skin(SkinPart::LeftSleeve)),
        o(Opt::Skin(SkinPart::RightSleeve)),
    ),
    pair(
        o(Opt::Skin(SkinPart::LeftPantsLeg)),
        o(Opt::Skin(SkinPart::RightPantsLeg)),
    ),
    pair(o(Opt::Skin(SkinPart::Hat)), m(Setting::MainHand)),
];

const SOUNDS: &[Row] = &[
    Row::Wide(m(Setting::VolumeMaster)),
    pair(m(Setting::VolumeMusic), m(Setting::VolumeRecord)),
    pair(m(Setting::VolumeWeather), m(Setting::VolumeBlock)),
    pair(m(Setting::VolumeHostile), m(Setting::VolumeNeutral)),
    pair(m(Setting::VolumePlayer), m(Setting::VolumeAmbient)),
    pair(m(Setting::VolumeVoice), m(Setting::VolumeUi)),
    Row::Wide(Item::Device),
    pair(m(Setting::ShowSubtitles), m(Setting::DirectionalAudio)),
    pair(m(Setting::MusicFrequency), m(Setting::MusicToast)),
];

/// Video settings that change something in this client. The vanilla entries Chunk Builder,
/// Texture Filtering, Anisotropic Filtering, Improved Transparency and Autosave Indicator are left
/// out until the renderer has them; the saved values stay in options.txt.
const VIDEO: &[Row] = &[
    Row::Header("options.video.display.header", "Display"),
    Row::Wide(o(Opt::FullscreenResolution)),
    pair(o(Opt::MaxFps), o(Opt::Vsync)),
    pair(m(Setting::InactivityFpsLimit), o(Opt::GuiScale)),
    pair(o(Opt::Fullscreen), o(Opt::Gamma)),
    Row::Header("options.video.quality.header", "Quality & Performance"),
    Row::Wide(m(Setting::GraphicsPreset)),
    pair(m(Setting::BiomeBlend), o(Opt::RenderDistance)),
    Row::Left(m(Setting::SimulationDistance)),
    pair(o(Opt::SmoothLighting), o(Opt::Clouds)),
    pair(o(Opt::Particles), o(Opt::Mipmap)),
    pair(o(Opt::EntityShadows), m(Setting::EntityDistance)),
    pair(m(Setting::MenuBlur), m(Setting::CloudRange)),
    pair(m(Setting::CutoutLeaves), m(Setting::WeatherRadius)),
    Row::Header("options.video.preferences.header", "Preferences"),
    Row::Left(m(Setting::Vignette)),
    pair(m(Setting::AttackIndicator), m(Setting::ChunkFade)),
];

const CONTROLS: &[Row] = &[
    pair(Item::Link(Page::Mouse), Item::Link(Page::KeyBinds)),
    pair(m(Setting::ToggleCrouch), m(Setting::ToggleSprint)),
    pair(m(Setting::ToggleAttack), m(Setting::ToggleUse)),
    pair(m(Setting::AutoJump), m(Setting::SprintWindow)),
    Row::Left(m(Setting::OperatorItemsTab)),
];

const MOUSE: &[Row] = &[
    pair(o(Opt::Sensitivity), m(Setting::Touchscreen)),
    pair(m(Setting::ScrollSensitivity), m(Setting::DiscreteScroll)),
    pair(m(Setting::InvertMouseX), o(Opt::InvertY)),
    pair(m(Setting::AllowCursorChanges), m(Setting::RawInput)),
];

const FONT: &[Row] = &[pair(
    o(Opt::ForceUnicode),
    m(Setting::JapaneseGlyphVariants),
)];

const CHAT: &[Row] = &[
    pair(o(Opt::ChatVisibility), o(Opt::ChatColors)),
    pair(o(Opt::ChatLinks), o(Opt::ChatLinksPrompt)),
    pair(o(Opt::ChatOpacity), m(Setting::TextBackgroundOpacity)),
    pair(o(Opt::ChatScale), m(Setting::ChatLineSpacing)),
    pair(m(Setting::ChatDelay), o(Opt::ChatWidth)),
    pair(o(Opt::ChatHeightFocused), o(Opt::ChatHeightUnfocused)),
    pair(Item::Narrator, m(Setting::AutoSuggestions)),
    pair(m(Setting::HideMatchedNames), o(Opt::ReducedDebugInfo)),
    pair(m(Setting::OnlyShowSecureChat), m(Setting::SaveChatDrafts)),
];

const ACCESSIBILITY: &[Row] = &[
    pair(Item::Narrator, Item::Link(Page::Controls)),
    pair(m(Setting::ShowSubtitles), m(Setting::HighContrast)),
    pair(m(Setting::MenuBlur), m(Setting::TextBackgroundOpacity)),
    pair(m(Setting::BackgroundForChatOnly), o(Opt::ChatOpacity)),
    pair(m(Setting::ChatLineSpacing), m(Setting::ChatDelay)),
    pair(m(Setting::NotificationTime), o(Opt::ViewBobbing)),
    pair(m(Setting::ScreenEffectScale), m(Setting::FovEffectScale)),
    pair(m(Setting::DarknessEffectScale), m(Setting::DamageTilt)),
    pair(m(Setting::GlintSpeed), m(Setting::GlintStrength)),
    pair(m(Setting::HideLightningFlashes), m(Setting::MonochromeLogo)),
    pair(m(Setting::PanoramaSpeed), m(Setting::HideSplashTexts)),
    pair(m(Setting::NarratorHotkey), m(Setting::RotateWithMinecart)),
    Row::Left(m(Setting::HighContrastBlockOutline)),
];

/// Integer settings that vanilla shows as a button cycling its values.
fn cycles(setting: Setting) -> bool {
    matches!(
        setting,
        Setting::ChunkBuilder
            | Setting::TextureFiltering
            | Setting::AttackIndicator
            | Setting::Anisotropy
    )
}

impl Opt {
    fn name(self) -> (&'static str, &'static str) {
        match self {
            Self::Fov => ("options.fov", "FOV"),
            Self::RenderDistance => ("options.renderDistance", "Render Distance"),
            Self::MaxFps => ("options.framerateLimit", "Max Framerate"),
            Self::Vsync => ("options.vsync", "VSync"),
            Self::GuiScale => ("options.guiScale", "GUI Scale"),
            Self::Fullscreen => ("options.fullscreen", "Fullscreen"),
            Self::FullscreenResolution => {
                ("options.fullscreen.resolution", "Fullscreen Resolution")
            }
            Self::Gamma => ("options.gamma", "Brightness"),
            Self::SmoothLighting => ("options.ao", "Smooth Lighting"),
            Self::Clouds => ("options.renderClouds", "Clouds"),
            Self::Particles => ("options.particles", "Particles"),
            Self::Mipmap => ("options.mipmapLevels", "Mipmap Levels"),
            Self::EntityShadows => ("options.entityShadows", "Entity Shadows"),
            Self::ViewBobbing => ("options.viewBobbing", "View Bobbing"),
            Self::Sensitivity => ("options.sensitivity", "Sensitivity"),
            Self::InvertY => ("options.invertMouseY", "Invert Mouse Y"),
            Self::ChatVisibility => ("options.chat.visibility", "Chat"),
            Self::ChatColors => ("options.chat.color", "Colors"),
            Self::ChatLinks => ("options.chat.links", "Web Links"),
            Self::ChatLinksPrompt => ("options.chat.links.prompt", "Prompt on Links"),
            Self::ChatOpacity => ("options.chat.opacity", "Chat Text Opacity"),
            Self::ChatScale => ("options.chat.scale", "Chat Text Size"),
            Self::ChatWidth => ("options.chat.width", "Width"),
            Self::ChatHeightFocused => ("options.chat.height.focused", "Focused Height"),
            Self::ChatHeightUnfocused => ("options.chat.height.unfocused", "Unfocused Height"),
            Self::ReducedDebugInfo => ("options.reducedDebugInfo", "Reduced Debug Info"),
            Self::ForceUnicode => ("options.forceUnicodeFont", "Force Unicode Font"),
            Self::Skin(part) => match part {
                SkinPart::Cape => ("options.modelPart.cape", "Cape"),
                SkinPart::Jacket => ("options.modelPart.jacket", "Jacket"),
                SkinPart::LeftSleeve => ("options.modelPart.left_sleeve", "Left Sleeve"),
                SkinPart::RightSleeve => ("options.modelPart.right_sleeve", "Right Sleeve"),
                SkinPart::LeftPantsLeg => ("options.modelPart.left_pants_leg", "Left Pant Leg"),
                SkinPart::RightPantsLeg => ("options.modelPart.right_pants_leg", "Right Pant Leg"),
                SkinPart::Hat => ("options.modelPart.hat", "Hat"),
            },
            Self::M(setting) => setting_name(setting),
        }
    }

    /// Slider position, or `None` for a button.
    fn slider(self, options: &GameOptions) -> Option<f32> {
        let shared = |slider: Slider, value: f32| Some(slider.normalize(value));
        match self {
            Self::Fov => shared(Slider::Fov, options.fov),
            Self::RenderDistance => {
                let chunks = f32::from(v774_settings::render_distance(options));
                Some(mako_client_base::v774_settings::int_position(
                    chunks,
                    2,
                    i32::from(MAX_DISTANCE),
                ))
            }
            Self::MaxFps => shared(Slider::MaxFps, options.max_fps as f32),
            Self::FullscreenResolution => VIDEO_MODES.with(|modes| {
                let modes = modes.borrow();
                let at = modes
                    .iter()
                    .position(|mode| Some(mode) == options.fullscreen_resolution.as_ref())
                    .map_or(0, |index| index + 1);
                Some(at as f32 / modes.len().max(1) as f32)
            }),
            Self::Gamma => shared(Slider::Gamma, options.gamma),
            Self::Mipmap => Some(mako_client_base::v774_settings::int_position(
                f32::from(options.mipmap_levels),
                0,
                4,
            )),
            Self::M(Setting::GraphicsPreset) => {
                Some(options.modern.int(Setting::GraphicsPreset).min(3) as f32 / 3.0)
            }
            Self::Sensitivity => shared(Slider::Sensitivity, options.sensitivity),
            Self::ChatOpacity => shared(Slider::ChatOpacity, options.chat_opacity),
            Self::ChatScale => shared(Slider::ChatScale, options.chat_scale),
            Self::ChatWidth => shared(Slider::ChatWidth, options.chat_width),
            Self::ChatHeightFocused => {
                shared(Slider::ChatHeightFocused, options.chat_height_focused)
            }
            Self::ChatHeightUnfocused => {
                shared(Slider::ChatHeightUnfocused, options.chat_height_unfocused)
            }
            Self::M(setting) if setting.kind().is_slider() && !cycles(setting) => {
                Some(setting.kind().normalize(options.modern.get(setting)))
            }
            _ => None,
        }
    }

    fn set_slider(self, options: &mut GameOptions, t: f32) {
        let shared = |options: &mut GameOptions, slider: Slider| {
            options.set(slider, slider.denormalize(t));
        };
        match self {
            Self::Fov => shared(options, Slider::Fov),
            Self::RenderDistance => {
                options.render_distance =
                    mako_client_base::v774_settings::int_at(t, 2, i32::from(MAX_DISTANCE)) as u8;
            }
            Self::MaxFps => shared(options, Slider::MaxFps),
            Self::FullscreenResolution => VIDEO_MODES.with(|modes| {
                let modes = modes.borrow();
                let at = (t.clamp(0.0, 1.0) * modes.len() as f32).round() as usize;
                options.fullscreen_resolution = at
                    .checked_sub(1)
                    .and_then(|index| modes.get(index).cloned());
            }),
            Self::Gamma => shared(options, Slider::Gamma),
            Self::Mipmap => {
                options.mipmap_levels = mako_client_base::v774_settings::int_at(t, 0, 4) as u8;
            }
            Self::M(Setting::GraphicsPreset) => {
                let next = (t.clamp(0.0, 1.0) * 3.0).round() as u8;
                if i64::from(next) != i64::from(options.modern.int(Setting::GraphicsPreset)) {
                    v774_settings::apply_graphics_preset(options, next);
                }
            }
            Self::Sensitivity => shared(options, Slider::Sensitivity),
            Self::ChatOpacity => shared(options, Slider::ChatOpacity),
            Self::ChatScale => shared(options, Slider::ChatScale),
            Self::ChatWidth => shared(options, Slider::ChatWidth),
            Self::ChatHeightFocused => shared(options, Slider::ChatHeightFocused),
            Self::ChatHeightUnfocused => shared(options, Slider::ChatHeightUnfocused),
            Self::M(setting) => {
                let value = setting.kind().denormalize(t);
                options.modern.set(setting, value);
            }
            _ => {}
        }
    }

    /// A click on a button option.
    fn press(self, options: &mut GameOptions) {
        match self {
            Self::Vsync => options.vsync = !options.vsync,
            Self::GuiScale => options.cycle_gui_scale(),
            Self::Fullscreen => options.fullscreen = !options.fullscreen,
            Self::SmoothLighting => {
                options.smooth_lighting = match options.smooth_lighting {
                    SmoothLighting::Off => SmoothLighting::Maximum,
                    _ => SmoothLighting::Off,
                };
            }
            Self::Clouds => {
                options.clouds = match options.clouds {
                    Clouds::Off => Clouds::Fast,
                    Clouds::Fast => Clouds::Fancy,
                    Clouds::Fancy => Clouds::Off,
                };
            }
            Self::Particles => options.cycle_particles(),
            Self::EntityShadows => options.toggle_entity_shadows(),
            Self::ViewBobbing => options.toggle_view_bobbing(),
            Self::InvertY => options.invert_mouse = !options.invert_mouse,
            Self::ChatVisibility => options.cycle_chat_visibility(),
            Self::ChatColors => options.toggle_chat_colors(),
            Self::ChatLinks => options.toggle_chat_links(),
            Self::ChatLinksPrompt => options.toggle_chat_links_prompt(),
            Self::ReducedDebugInfo => options.toggle_reduced_debug_info(),
            Self::ForceUnicode => options.toggle_force_unicode_font(),
            Self::Skin(part) => options.toggle_skin_part(part),
            Self::M(setting) => options.modern.cycle(setting),
            _ => {}
        }
    }

    /// Options of the Quality & Performance section: changing one makes the
    /// graphics preset Custom.
    fn in_quality_section(self) -> bool {
        match self {
            Self::RenderDistance
            | Self::SmoothLighting
            | Self::Clouds
            | Self::Particles
            | Self::Mipmap
            | Self::EntityShadows => true,
            Self::M(setting) => setting.in_quality_section(),
            _ => false,
        }
    }
}

fn setting_name(setting: Setting) -> (&'static str, &'static str) {
    use Setting as S;
    match setting {
        S::InactivityFpsLimit => ("options.inactivityFpsLimit", "Reduce FPS when"),
        S::GraphicsPreset => ("options.graphics.preset", "Preset"),
        S::BiomeBlend => ("options.biomeBlendRadius", "Biome Blend"),
        S::ChunkBuilder => ("options.prioritizeChunkUpdates", "Chunk Builder"),
        S::SimulationDistance => ("options.simulationDistance", "Simulation Distance"),
        S::EntityDistance => ("options.entityDistanceScaling", "Entity Distance"),
        S::CloudRange => ("options.renderCloudsDistance", "Cloud Distance"),
        S::CutoutLeaves => ("options.cutoutLeaves", "See-Through Leaves"),
        S::WeatherRadius => ("options.weatherRadius", "Weather Effect Radius"),
        S::TextureFiltering => ("options.textureFiltering", "Texture Filtering"),
        S::Anisotropy => ("options.maxAnisotropy", "Anisotropic Filtering"),
        S::ImprovedTransparency => ("options.improvedTransparency", "Improved Transparency"),
        S::AutosaveIndicator => ("options.autosaveIndicator", "Autosave Indicator"),
        S::Vignette => ("options.vignette", "Show Vignette"),
        S::AttackIndicator => ("options.attackIndicator", "Attack Indicator"),
        S::ChunkFade => ("options.chunkFade", "Chunk Fade Time"),
        S::ToggleCrouch => ("key.sneak", "Sneak"),
        S::ToggleSprint => ("key.sprint", "Sprint"),
        S::ToggleAttack => ("key.attack", "Attack/Destroy"),
        S::ToggleUse => ("key.use", "Use Item/Place Block"),
        S::AutoJump => ("options.autoJump", "Auto-Jump"),
        S::SprintWindow => ("options.sprintWindow", "Sprint Window"),
        S::OperatorItemsTab => ("options.operatorItemsTab", "Operator Items Tab"),
        S::ScrollSensitivity => ("options.mouseWheelSensitivity", "Scroll Sensitivity"),
        S::DiscreteScroll => ("options.discrete_mouse_scroll", "Discrete Scrolling"),
        S::InvertMouseX => ("options.invertMouseX", "Invert Mouse X"),
        S::AllowCursorChanges => ("options.allowCursorChanges", "Allow Cursor Changes"),
        S::RawInput => ("options.rawMouseInput", "Raw Input"),
        S::Touchscreen => ("options.touchscreen", "Touchscreen Mode"),
        S::VolumeMaster => ("soundCategory.master", "Master Volume"),
        S::VolumeMusic => ("soundCategory.music", "Music"),
        S::VolumeRecord => ("soundCategory.record", "Jukebox/Note Blocks"),
        S::VolumeWeather => ("soundCategory.weather", "Weather"),
        S::VolumeBlock => ("soundCategory.block", "Blocks"),
        S::VolumeHostile => ("soundCategory.hostile", "Hostile Mobs"),
        S::VolumeNeutral => ("soundCategory.neutral", "Friendly Mobs"),
        S::VolumePlayer => ("soundCategory.player", "Players"),
        S::VolumeAmbient => ("soundCategory.ambient", "Ambient/Environment"),
        S::VolumeVoice => ("soundCategory.voice", "Narrator/Voice"),
        S::VolumeUi => ("soundCategory.ui", "UI"),
        S::ShowSubtitles => ("options.showSubtitles", "Closed Captions"),
        S::DirectionalAudio => ("options.directionalAudio", "Directional Audio"),
        S::MusicFrequency => ("options.music_frequency", "Music Frequency"),
        S::MusicToast => ("options.musicToast", "Music Toast"),
        S::TextBackgroundOpacity => (
            "options.accessibility.text_background_opacity",
            "Text Background Opacity",
        ),
        S::ChatLineSpacing => ("options.chat.line_spacing", "Line Spacing"),
        S::ChatDelay => ("options.chat.delay_none", "Chat Delay"),
        S::Narrator => ("options.narrator", "Narrator"),
        S::AutoSuggestions => ("options.autoSuggestCommands", "Command Suggestions"),
        S::HideMatchedNames => ("options.hideMatchedNames", "Hide Matched Names"),
        S::OnlyShowSecureChat => ("options.onlyShowSecureChat", "Only Show Secure Chat"),
        S::SaveChatDrafts => ("options.chat.drafts", "Save Unsent Chats"),
        S::MainHand => ("options.mainHand", "Main Hand"),
        S::RealmsNotifications => ("options.realmsNotifications", "Realms News & Invites"),
        S::AllowServerListing => ("options.allowServerListing", "Allow Server Listings"),
        S::JapaneseGlyphVariants => ("options.japaneseGlyphVariants", "Japanese Glyph Variants"),
        S::HighContrast => ("options.accessibility.high_contrast", "High Contrast"),
        S::MenuBlur => (
            "options.accessibility.menu_background_blurriness",
            "Menu Background Blur",
        ),
        S::BackgroundForChatOnly => ("options.accessibility.text_background", "Text Background"),
        S::NotificationTime => ("options.notifications.display_time", "Notification Time"),
        S::ScreenEffectScale => ("options.screenEffectScale", "Distortion Effects"),
        S::FovEffectScale => ("options.fovEffectScale", "FOV Effects"),
        S::DarknessEffectScale => ("options.darknessEffectScale", "Darkness Pulsing"),
        S::DamageTilt => ("options.damageTiltStrength", "Damage Tilt"),
        S::GlintSpeed => ("options.glintSpeed", "Glint Speed"),
        S::GlintStrength => ("options.glintStrength", "Glint Strength"),
        S::HideLightningFlashes => ("options.hideLightningFlashes", "Hide Sky Flashes"),
        S::MonochromeLogo => (
            "options.darkMojangStudiosBackgroundColor",
            "Monochrome Logo",
        ),
        S::PanoramaSpeed => (
            "options.accessibility.panorama_speed",
            "Panorama Scroll Speed",
        ),
        S::HideSplashTexts => ("options.hideSplashTexts", "Hide Splash Texts"),
        S::NarratorHotkey => ("options.accessibility.narrator_hotkey", "Narrator Hotkey"),
        S::RotateWithMinecart => ("options.rotateWithMinecart", "Rotate with Minecarts"),
        S::HighContrastBlockOutline => (
            "options.accessibility.high_contrast_block_outline",
            "High Contrast Block Outlines",
        ),
    }
}

/// Translation keys and English texts of a choice setting's values.
fn choice_values(setting: Setting) -> &'static [(&'static str, &'static str)] {
    use Setting as S;
    match setting {
        S::InactivityFpsLimit => &[
            ("options.inactivityFpsLimit.minimized", "Minimized"),
            ("options.inactivityFpsLimit.afk", "AFK"),
        ],
        S::GraphicsPreset => &[
            ("options.graphics.fast", "Fast"),
            ("options.graphics.fancy", "Fancy"),
            ("options.graphics.fabulous", "Fabulous!"),
            ("options.graphics.custom", "Custom"),
        ],
        S::BiomeBlend => &[
            ("options.biomeBlendRadius.1", "OFF (Fastest)"),
            ("options.biomeBlendRadius.3", "3x3 (Fast)"),
            ("options.biomeBlendRadius.5", "5x5 (Normal)"),
            ("options.biomeBlendRadius.7", "7x7 (High)"),
            ("options.biomeBlendRadius.9", "9x9 (Very High)"),
            ("options.biomeBlendRadius.11", "11x11 (Extreme)"),
            ("options.biomeBlendRadius.13", "13x13 (Showoff)"),
            ("options.biomeBlendRadius.15", "15x15 (Maximum)"),
        ],
        S::ChunkBuilder => &[
            ("options.prioritizeChunkUpdates.none", "Threaded"),
            ("options.prioritizeChunkUpdates.byPlayer", "Semi Blocking"),
            ("options.prioritizeChunkUpdates.nearby", "Fully Blocking"),
        ],
        S::TextureFiltering => &[
            ("options.textureFiltering.none", "None"),
            ("options.textureFiltering.rgss", "RGSS"),
            ("options.textureFiltering.anisotropic", "Anisotropic"),
        ],
        S::AttackIndicator => &[
            ("options.off", "OFF"),
            ("options.attack.crosshair", "Crosshair"),
            ("options.attack.hotbar", "Hotbar"),
        ],
        S::MusicFrequency => &[
            ("options.music_frequency.default", "Default"),
            ("options.music_frequency.frequent", "Frequent"),
            ("options.music_frequency.constant", "Constant"),
        ],
        S::MusicToast => &[
            ("options.musicToast.never", "Never"),
            ("options.musicToast.pauseMenu", "Pause Menu"),
            (
                "options.musicToast.pauseMenuAndToast",
                "Pause Menu and Toast",
            ),
        ],
        S::Narrator => &[
            ("options.narrator.off", "OFF"),
            ("options.narrator.all", "Narrates All"),
            ("options.narrator.chat", "Narrates Chat"),
            ("options.narrator.system", "Narrates System"),
        ],
        S::MainHand => &[
            ("options.mainHand.left", "Left"),
            ("options.mainHand.right", "Right"),
        ],
        S::BackgroundForChatOnly => &[
            (
                "options.accessibility.text_background.everywhere",
                "Everywhere",
            ),
            ("options.accessibility.text_background.chat", "Chat"),
        ],
        S::ToggleCrouch | S::ToggleSprint | S::ToggleAttack | S::ToggleUse => &[
            ("options.key.hold", "Hold"),
            ("options.key.toggle", "Toggle"),
        ],
        _ => &[],
    }
}

fn tr<'a>(lang: &'a Lang, key: &str, fallback: &'a str) -> &'a str {
    lang.get(key).map_or(fallback, String::as_str)
}

/// Fills a vanilla format string: `%s` and `%1$s` take the arguments,
/// `%%` is a percent sign.
pub(crate) fn compose(out: &mut String, pattern: &str, args: &[&str]) {
    let mut next = 0;
    let mut chars = pattern.char_indices().peekable();
    while let Some((_, c)) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.peek().map(|(_, c)| *c) {
            Some('%') => {
                chars.next();
                out.push('%');
            }
            Some('s') => {
                chars.next();
                out.push_str(args.get(next).copied().unwrap_or(""));
                next += 1;
            }
            Some(d) if d.is_ascii_digit() => {
                let index = d.to_digit(10).unwrap_or(1) as usize;
                chars.next();
                if chars.peek().map(|(_, c)| *c) == Some('$') {
                    chars.next();
                }
                if chars.peek().map(|(_, c)| *c) == Some('s') {
                    chars.next();
                }
                out.push_str(args.get(index.saturating_sub(1)).copied().unwrap_or(""));
            }
            _ => out.push('%'),
        }
    }
}

#[derive(Debug, Default)]
struct Texts {
    out: String,
    a: String,
    b: String,
}

fn generic(out: &mut String, lang: &Lang, name: &str, value: &str) {
    compose(
        out,
        tr(lang, "options.generic_value", "%s: %s"),
        &[name, value],
    );
}

fn on_off(out: &mut String, lang: &Lang, name: &str, on: bool) {
    let pattern = if on {
        tr(lang, "options.on.composed", "%s: ON")
    } else {
        tr(lang, "options.off.composed", "%s: OFF")
    };
    compose(out, pattern, &[name]);
}

/// The real client cuts a percentage off (0.4683 is 46 %, run 52132202498). The small addition
/// keeps 0.29, which a 32 bit number holds as a little less, at 29.
fn cut_percent(value: f32) -> i32 {
    (value * 100.0 + 0.001).floor() as i32
}

fn percent(out: &mut String, number: &mut String, lang: &Lang, name: &str, value: f32) {
    number.clear();
    let _ = write!(number, "{}", cut_percent(value));
    compose(
        out,
        tr(lang, "options.percent_value", "%s: %s%%"),
        &[name, number],
    );
}

/// Percent, or "Name: OFF" at zero (volumes, chat text size).
fn percent_or_off(out: &mut String, number: &mut String, lang: &Lang, name: &str, value: f32) {
    if value <= 0.0 {
        on_off(out, lang, name, false);
    } else {
        percent(out, number, lang, name, value);
    }
}

fn number_with(
    out: &mut String,
    texts: (&mut String, &mut String),
    lang: &Lang,
    name: &str,
    unit: (&str, &str),
    value: impl std::fmt::Display,
) {
    let (number, composed) = texts;
    number.clear();
    let _ = write!(number, "{value}");
    composed.clear();
    compose(composed, tr(lang, unit.0, unit.1), &[number]);
    generic(out, lang, name, composed);
}

/// Writes the widget text of an option into `texts.out`.
/// The device after `current` in the list, the system default (empty) before the first and
/// after the last; a saved device that is gone goes back to the default.
fn next_device(current: &str, devices: &[String]) -> String {
    let next = if current.is_empty() {
        devices.first()
    } else {
        devices
            .iter()
            .position(|name| name == current)
            .and_then(|at| devices.get(at + 1))
    };
    next.cloned().unwrap_or_default()
}

fn write_label(opt: Opt, options: &GameOptions, lang: &Lang, texts: &mut Texts) {
    let Texts { out, a, b } = texts;
    out.clear();
    let (key, fallback) = opt.name();
    let name = tr(lang, key, fallback);
    let chunks = ("options.chunks", "%s Chunks");
    match opt {
        Opt::Fov => {
            let fov = options.fov.round() as i32;
            let value = match fov {
                70 => tr(lang, "options.fov.min", "Normal"),
                110 => tr(lang, "options.fov.max", "Quake Pro"),
                _ => {
                    a.clear();
                    let _ = write!(a, "{fov}");
                    a.as_str()
                }
            };
            generic(out, lang, name, value);
        }
        Opt::RenderDistance => number_with(
            out,
            (a, b),
            lang,
            name,
            chunks,
            v774_settings::render_distance(options),
        ),
        Opt::MaxFps if options.max_fps >= UNLIMITED_FPS => {
            generic(
                out,
                lang,
                name,
                tr(lang, "options.framerateLimit.max", "Unlimited"),
            );
        }
        Opt::MaxFps => number_with(
            out,
            (a, b),
            lang,
            name,
            ("options.framerate", "%s fps"),
            options.max_fps,
        ),
        Opt::Vsync => on_off(out, lang, name, options.vsync),
        Opt::GuiScale => {
            let value = match options.gui_scale {
                0 => tr(lang, "options.guiScale.auto", "Auto"),
                scale => {
                    a.clear();
                    let _ = write!(a, "{scale}");
                    a.as_str()
                }
            };
            generic(out, lang, name, value);
        }
        Opt::Fullscreen => on_off(out, lang, name, options.fullscreen),
        Opt::FullscreenResolution => {
            // With no list of modes the real client still says "Current" (its video screen
            // under Xvfb, run 50933868321).
            let value = match options
                .fullscreen_resolution
                .as_deref()
                .and_then(mode_parts)
                .filter(|_| VIDEO_MODES.with(|modes| !modes.borrow().is_empty()))
            {
                Some([width, height, hz, bits]) => {
                    let template = tr(lang, "options.fullscreen.entry", "%sx%s@%s (%sbit)");
                    [width, height, hz, bits]
                        .iter()
                        .fold(template.to_string(), |text, part| {
                            text.replacen("%s", part, 1)
                        })
                }
                None => tr(lang, "options.fullscreen.current", "Current").to_string(),
            };
            generic(out, lang, name, &value);
        }
        Opt::Gamma => {
            let value = cut_percent(options.gamma);
            match value {
                0 => generic(out, lang, name, tr(lang, "options.gamma.min", "Moody")),
                50 => generic(
                    out,
                    lang,
                    name,
                    tr(lang, "options.gamma.default", "Default"),
                ),
                100 => generic(out, lang, name, tr(lang, "options.gamma.max", "Bright")),
                _ => {
                    a.clear();
                    let _ = write!(a, "{value}");
                    generic(out, lang, name, a);
                }
            }
        }
        Opt::SmoothLighting => on_off(
            out,
            lang,
            name,
            options.smooth_lighting != SmoothLighting::Off,
        ),
        Opt::Clouds => {
            let value = match options.clouds {
                Clouds::Off => tr(lang, "options.off", "OFF"),
                Clouds::Fast => tr(lang, "options.clouds.fast", "Fast"),
                Clouds::Fancy => tr(lang, "options.clouds.fancy", "Fancy"),
            };
            generic(out, lang, name, value);
        }
        Opt::Particles => {
            let value = match options.particles {
                Particles::All => tr(lang, "options.particles.all", "All"),
                Particles::Decreased => tr(lang, "options.particles.decreased", "Decreased"),
                Particles::Minimal => tr(lang, "options.particles.minimal", "Minimal"),
            };
            generic(out, lang, name, value);
        }
        Opt::Mipmap if options.mipmap_levels == 0 => on_off(out, lang, name, false),
        Opt::Mipmap => {
            a.clear();
            let _ = write!(a, "{}", options.mipmap_levels);
            generic(out, lang, name, a);
        }
        Opt::EntityShadows => on_off(out, lang, name, options.entity_shadows),
        Opt::ViewBobbing => on_off(out, lang, name, options.view_bobbing),
        // Cut off, not rounded, and "*yawn*" only at the very end (run 52131342865: 0.0035 is 0 %,
        // 0.0176 is 3 %, 0.9965 is 199 %).
        Opt::Sensitivity => match options.sensitivity {
            0.0 => generic(
                out,
                lang,
                name,
                tr(lang, "options.sensitivity.min", "*yawn*"),
            ),
            1.0 => generic(
                out,
                lang,
                name,
                tr(lang, "options.sensitivity.max", "HYPERSPEED!!!"),
            ),
            value => percent(out, a, lang, name, value * 2.0),
        },
        Opt::InvertY => on_off(out, lang, name, options.invert_mouse),
        Opt::ChatVisibility => {
            let value = match options.chat_visibility {
                ChatVisibility::Shown => tr(lang, "options.chat.visibility.full", "Shown"),
                ChatVisibility::CommandsOnly => {
                    tr(lang, "options.chat.visibility.system", "Commands Only")
                }
                ChatVisibility::Hidden => tr(lang, "options.chat.visibility.hidden", "Hidden"),
            };
            generic(out, lang, name, value);
        }
        Opt::ChatColors => on_off(out, lang, name, options.chat_colors),
        Opt::ChatLinks => on_off(out, lang, name, options.chat_links),
        Opt::ChatLinksPrompt => on_off(out, lang, name, options.chat_links_prompt),
        Opt::ChatOpacity => percent(out, a, lang, name, options.chat_opacity * 0.9 + 0.1),
        Opt::ChatScale => percent_or_off(out, a, lang, name, options.chat_scale),
        Opt::ChatWidth | Opt::ChatHeightFocused | Opt::ChatHeightUnfocused => {
            let pixels = match opt {
                Opt::ChatWidth => options.chat_width * 280.0 + 40.0,
                Opt::ChatHeightFocused => options.chat_height_focused * 160.0 + 20.0,
                _ => options.chat_height_unfocused * 160.0 + 20.0,
            };
            a.clear();
            let _ = write!(a, "{}", pixels.floor() as i32);
            compose(out, tr(lang, "options.pixel_value", "%s: %spx"), &[name, a]);
        }
        Opt::ReducedDebugInfo => on_off(out, lang, name, options.reduced_debug_info),
        Opt::ForceUnicode => on_off(out, lang, name, options.force_unicode_font),
        Opt::Skin(part) => on_off(out, lang, name, options.skin_part_enabled(part)),
        Opt::M(setting) => write_setting(setting, name, options, lang, (out, a, b)),
    }
}

fn write_setting(
    setting: Setting,
    name: &str,
    options: &GameOptions,
    lang: &Lang,
    (out, a, b): (&mut String, &mut String, &mut String),
) {
    use Setting as S;
    let value = options.modern.get(setting);
    let values = choice_values(setting);
    if !values.is_empty() {
        let index = value.round() as i32;
        let (key, fallback) = values[(index.max(0) as usize).min(values.len() - 1)];
        generic(out, lang, name, tr(lang, key, fallback));
        return;
    }
    match setting {
        S::SimulationDistance | S::CloudRange => number_with(
            out,
            (a, b),
            lang,
            name,
            ("options.chunks", "%s Chunks"),
            value as i32,
        ),
        S::WeatherRadius => number_with(
            out,
            (a, b),
            lang,
            name,
            ("options.blocks", "%s Blocks"),
            value as i32,
        ),
        S::Anisotropy => number_with(
            out,
            (a, b),
            lang,
            name,
            ("options.multiplier", "%sx"),
            1 << options.modern.int(setting).clamp(1, 3),
        ),
        S::ScrollSensitivity => {
            a.clear();
            let _ = write!(a, "{value:.2}");
            generic(out, lang, name, a);
        }
        S::NotificationTime => number_with(
            out,
            (a, b),
            lang,
            name,
            ("options.multiplier", "%sx"),
            format_args!("{value:.1}"),
        ),
        S::ChunkFade if value <= 0.0 => {
            out.push_str(tr(lang, "options.chunkFade.none", "Chunk Fade: None"));
        }
        S::ChunkFade => {
            a.clear();
            let _ = write!(a, "{value:.2}");
            compose(
                out,
                tr(
                    lang,
                    "options.chunkFade.seconds",
                    "Chunk Fade: %s second(s)",
                ),
                &[a],
            );
        }
        S::ChatDelay if value <= 0.0 => {
            out.push_str(tr(lang, "options.chat.delay_none", "Chat Delay: None"));
        }
        S::ChatDelay => {
            a.clear();
            let _ = write!(a, "{value:.1}");
            compose(
                out,
                tr(lang, "options.chat.delay", "Chat Delay: %s second(s)"),
                &[a],
            );
        }
        S::SprintWindow => {
            a.clear();
            let _ = write!(a, "{}", value as i32);
            generic(out, lang, name, a);
        }
        S::MenuBlur => {
            a.clear();
            let _ = write!(a, "{}", value as i32);
            generic(out, lang, name, a);
        }
        S::EntityDistance
        | S::TextBackgroundOpacity
        | S::ChatLineSpacing
        | S::ScreenEffectScale
        | S::FovEffectScale
        | S::DarknessEffectScale
        | S::DamageTilt
        | S::GlintSpeed
        | S::GlintStrength
        | S::PanoramaSpeed => percent(out, a, lang, name, value),
        S::VolumeMaster
        | S::VolumeMusic
        | S::VolumeRecord
        | S::VolumeWeather
        | S::VolumeBlock
        | S::VolumeHostile
        | S::VolumeNeutral
        | S::VolumePlayer
        | S::VolumeAmbient
        | S::VolumeVoice
        | S::VolumeUi => percent_or_off(out, a, lang, name, value),
        _ => match setting.kind() {
            Kind::Toggle(_) => on_off(out, lang, name, value >= 0.5),
            _ => {
                a.clear();
                let _ = write!(a, "{value}");
                generic(out, lang, name, a);
            }
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindRef {
    Shared(Action),
    Modern(ModernBind),
}

impl BindRef {
    fn get(self, options: &GameOptions) -> Bind {
        match self {
            Self::Shared(action) => options.keys.get(action),
            Self::Modern(which) => options.modern.bind(which),
        }
    }

    fn set(self, options: &mut GameOptions, bind: Bind) {
        match self {
            Self::Shared(action) => {
                let _ = options.keys.set(action, bind);
            }
            Self::Modern(which) => options.modern.set_bind(which, bind),
        }
    }

    fn default_bind(self) -> Bind {
        match self {
            Self::Shared(action) => action.default_bind(),
            Self::Modern(which) => which.default_bind(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum BindRow {
    Header(BindCategory),
    Bind {
        which: BindRef,
        key: String,
        fallback: String,
    },
}

/// The Debug category's own order (real frames `keybinds_rows`): the overlay and its modifier
/// first, the charts last, the rest by name.
fn debug_place(which: BindRef) -> u8 {
    match which {
        BindRef::Modern(ModernBind::DebugOverlay) => 0,
        BindRef::Modern(ModernBind::DebugModifier) => 1,
        BindRef::Modern(ModernBind::DebugProfilingChart) => 3,
        BindRef::Modern(ModernBind::DebugFpsCharts) => 4,
        BindRef::Modern(ModernBind::DebugNetworkCharts) => 5,
        _ => 2,
    }
}

/// Every 1.21.11 bind: category order of the Key Binds screen, names sorted
/// within a category by their translated text.
fn bind_rows(lang: &Lang) -> Vec<BindRow> {
    let mut entries: Vec<(BindCategory, String, BindRow)> = Vec::new();
    for action in Action::ALL {
        let Some(category) = v774_settings::shared_category(action) else {
            continue;
        };
        let (key, fallback) = v774_settings::shared_name(action);
        let shown = tr(lang, &key, &fallback).to_string();
        let which = BindRef::Shared(action);
        entries.push((
            category,
            shown,
            BindRow::Bind {
                which,
                key,
                fallback,
            },
        ));
    }
    for which in ModernBind::ALL {
        let shown = tr(lang, which.id(), which.fallback()).to_string();
        entries.push((
            which.category(),
            shown,
            BindRow::Bind {
                which: BindRef::Modern(*which),
                key: which.id().to_string(),
                fallback: which.fallback().to_string(),
            },
        ));
    }
    let order = |c: BindCategory| BindCategory::ALL.iter().position(|x| *x == c);
    let place = |row: &BindRow| match row {
        BindRow::Bind { which, .. } => debug_place(*which),
        BindRow::Header(_) => 0,
    };
    entries.sort_by(|x, y| {
        order(x.0)
            .cmp(&order(y.0))
            .then_with(|| place(&x.2).cmp(&place(&y.2)))
            .then_with(|| x.1.cmp(&y.1))
    });
    let mut rows = Vec::with_capacity(entries.len() + BindCategory::ALL.len());
    let mut last = None;
    for (category, _, row) in entries {
        if last != Some(category) {
            rows.push(BindRow::Header(category));
            last = Some(category);
        }
        rows.push(row);
    }
    rows
}

/// Whether two binds have the same key. Two that share it from the start do not count, like Quick
/// Actions and Show Chunk Boundaries (`1.21.11-screens-keys2/binds`, run 52151668630).
fn clash(which: BindRef, other: BindRef, options: &GameOptions) -> bool {
    let bind = which.get(options);
    let changed = |which: BindRef| which.get(options) != which.default_bind();
    which != other
        && bind != Bind::None
        && other.get(options) == bind
        && (changed(which) || changed(other))
}

fn write_bind(bind: Bind, lang: &Lang, out: &mut String, number: &mut String) {
    match bind {
        Bind::None => out.push_str(tr(lang, "key.keyboard.unknown", "Not Bound")),
        Bind::Mouse(0) => out.push_str(tr(lang, "key.mouse.left", "Left Button")),
        Bind::Mouse(1) => out.push_str(tr(lang, "key.mouse.right", "Right Button")),
        Bind::Mouse(2) => out.push_str(tr(lang, "key.mouse.middle", "Middle Button")),
        Bind::Mouse(index) => {
            number.clear();
            let _ = write!(number, "{}", u32::from(index) + 1);
            compose(out, tr(lang, "key.mouse", "Button %1$s"), &[number]);
        }
        Bind::Key(code) => {
            // The real client names the modifiers in full ("Left Control"); the shared label
            // (also the 1.8.9 one) shortens it.
            let named = match code {
                KeyCode::ControlLeft => Some(("key.keyboard.left.control", "Left Control")),
                KeyCode::ControlRight => Some(("key.keyboard.right.control", "Right Control")),
                KeyCode::SuperLeft => Some(("key.keyboard.left.win", "Left Win")),
                KeyCode::SuperRight => Some(("key.keyboard.right.win", "Right Win")),
                _ => None,
            };
            match named {
                Some((key, fallback)) => out.push_str(tr(lang, key, fallback)),
                None => write_key_label(out, code),
            }
        }
    }
}

/// What a click or key did, for the pause menu to apply and save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    None,
    /// An option changed; apply it.
    Changed,
    /// A page closed; apply and save.
    Saved,
    /// The Options page closed: back to the game menu, apply and save.
    Exit,
    /// Resource Packs... was pressed.
    Packs,
    /// The Difficulty button was pressed in a world: the next difficulty.
    Difficulty(u8),
    /// A button that asks to open this link (Attribution, Licenses).
    OpenUrl(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
    /// The Accessibility screen's guide link.
    Guide,
    Item(Item, Rect),
    BindKey(BindRef),
    BindReset(BindRef),
    /// The name of a group of key binds, which only the keyboard stops at.
    Heading(usize),
    Language(usize),
    /// The search box and the list of the languages, as the keyboard sees them.
    Search,
    Languages,
    Done,
    ResetKeys,
    FontSettings,
}

/// What the keyboard can be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Item(Item),
    BindKey(BindRef),
    BindReset(BindRef),
    Heading(usize),
    Search,
    Languages,
    Below(Below),
}

/// The buttons under the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Below {
    Guide,
    Done,
    ResetKeys,
    FontSettings,
}

impl Hit {
    fn spot(self) -> Option<Spot> {
        Some(match self {
            Self::Item(item, _) => Spot::Item(item),
            Self::BindKey(which) => Spot::BindKey(which),
            Self::BindReset(which) => Spot::BindReset(which),
            Self::Heading(index) => Spot::Heading(index),
            Self::Language(_) => return None,
            Self::Search => Spot::Search,
            Self::Languages => Spot::Languages,
            Self::Guide => Spot::Below(Below::Guide),
            Self::Done => Spot::Below(Below::Done),
            Self::ResetKeys => Spot::Below(Below::ResetKeys),
            Self::FontSettings => Spot::Below(Below::FontSettings),
        })
    }
}

#[derive(Debug)]
pub struct OptionsScreen {
    /// Controls was opened from Accessibility, so Done leads back there.
    from_accessibility: bool,
    page: Page,
    scroll: f32,
    dragging: Option<Opt>,
    /// The widget the keyboard is on, or the last one the mouse pressed: it has the white frame
    /// (`1.21.11-screens-video/e_press`, `1.21.11-screens-keys`).
    focus: Option<Spot>,
    /// The arrow keys move the slider in focus; its handle is lit instead of the frame.
    sliding: bool,
    /// The last input came from the keyboard, so the widget in focus shows its explanation.
    keyboard: bool,
    /// The pages this one was opened from, with how they were left.
    left: Vec<(Page, f32, Option<Spot>)>,
    /// The window's size as of the last frame.
    size: (f32, f32),
    /// A key pressed a button: it clicks like under the mouse.
    clicked: bool,
    capture: Option<BindRef>,
    binds: Vec<BindRow>,
    /// The languages the search box leaves, and all of them.
    languages: Vec<(String, String)>,
    every_language: Vec<(String, String)>,
    search: Field,
    selected_language: Option<String>,
    lang: Lang,
    texts: Texts,
    /// A hosted (single player) game: the Options page leaves out Online.
    singleplayer: bool,
    /// The Language page was just opened: put the chosen language in the middle of the list on
    /// the next draw.
    center_language: bool,
    /// 0 peaceful to 3 hard, from the server's Change Difficulty.
    difficulty: u8,
    /// The credits roll while the Roll page is open.
    roll: Option<crate::v774_credits::CreditsRoll>,
}

impl Default for OptionsScreen {
    fn default() -> Self {
        Self {
            page: Page::Options,
            scroll: 0.0,
            dragging: None,
            focus: None,
            sliding: false,
            keyboard: false,
            left: Vec::new(),
            size: (0.0, 0.0),
            clicked: false,
            capture: None,
            binds: Vec::new(),
            languages: Vec::new(),
            every_language: Vec::new(),
            search: Field::new(SEARCH_MAX),
            selected_language: None,
            lang: Lang::new(),
            texts: Texts::default(),
            singleplayer: false,
            center_language: false,
            difficulty: 2,
            from_accessibility: false,
            roll: None,
        }
    }
}

fn list_bounds(page: Page, height: f32) -> (f32, f32) {
    let (header, footer) = if page == Page::Language {
        (LANGUAGE_HEADER, LANGUAGE_FOOTER)
    } else {
        (HEADER, FOOTER)
    };
    (header, (height - footer).max(header))
}

/// A category header's line, and the space above every header but the first.
const HEADER_ROW: f32 = 13.0;
const HEADER_GAP: f32 = 18.0;

/// Where a row's buttons go. The Options page is a grid of two 150 wide columns 8 apart (measured
/// on the real frame: left edge 59, right column 217), the list pages use 10 apart.
/// In a world the list sits on a black 44 % panel between the header and footer separators (the
/// jar's `inworld_menu_list_background`, `inworld_header_separator` and
/// `inworld_footer_separator`: 2 px lines of white at 20 % and black at 75 %); header and footer
/// show the blurred world as it is. Measured on the real Controls frame.
pub fn draw_list_chrome(ui: &mut Ui, w: f32, top: f32, bottom: f32) {
    ui.rect(0.0, top, w, bottom - top, rgba(0, LIST_SHADE), 0.0);
    draw_separators(ui, w, top, bottom);
}

/// The header and footer lines of a page whose middle has no shade (the create world screen).
pub fn draw_separators(ui: &mut Ui, w: f32, top: f32, bottom: f32) {
    ui.rect(0.0, top - 2.0, w, 1.0, rgba(0xffffff, SEPARATOR_LIGHT), 0.0);
    ui.rect(0.0, top - 1.0, w, 1.0, rgba(0, SEPARATOR_DARK), 0.0);
    ui.rect(0.0, bottom, w, 1.0, rgba(0, SEPARATOR_DARK), 0.0);
    ui.rect(
        0.0,
        bottom + 1.0,
        w,
        1.0,
        rgba(0xffffff, SEPARATOR_LIGHT),
        0.0,
    );
}

/// The shade behind the Statistics list, without separators.
pub fn draw_list_shade(ui: &mut Ui, top: f32, bottom: f32) {
    let w = ui.size().0;
    ui.rect(0.0, top, w, bottom - top, rgba(0, STATS_SHADE), 0.0);
}

/// The list pages' top and bottom for a window `height` high.
pub fn plain_list_bounds(height: f32) -> (f32, f32) {
    list_bounds(Page::Controls, height)
}

/// The centred, shadowed menu text used for titles.
pub fn draw_title(ui: &mut Ui, text: &str) {
    let w = ui.size().0;
    centred(ui, w, ((HEADER - 9.0) / 2.0).floor(), text, WHITE);
}

/// Shadowed centred menu text at `y` in `color` (screens outside this module).
pub fn draw_text_at(ui: &mut Ui, y: f32, text: &str, color: u32) {
    let w = ui.size().0;
    centred(ui, w, y, text, color);
}

fn column(page: Page, row: Row, which: usize, x: f32, y: f32) -> Option<(Item, Rect)> {
    let (left_x, right_x) = if page == Page::Options {
        (x - 154.0, x + 4.0)
    } else {
        (x - 155.0, x + 5.0)
    };
    let left = |item| Some((item, Rect::new(left_x, y, HALF_W, BUTTON_H)));
    let right = |item| match item {
        // Difficulty: a 130 wide button and the 20 wide lock beside it.
        Item::Difficulty => Some((item, Rect::new(right_x, y, HALF_W - 20.0, BUTTON_H))),
        item => Some((item, Rect::new(right_x, y, HALF_W, BUTTON_H))),
    };
    match (row, which) {
        (Row::Pair(item, _), 0) | (Row::Left(item), 0) => left(item),
        (Row::Pair(_, item), 1) => right(item),
        (Row::Wide(item), 0) if page == Page::Credits => {
            Some((item, Rect::new(x - 105.0, y, 210.0, BUTTON_H)))
        }
        (Row::Wide(item), 0) => Some((item, Rect::new(x - 155.0, y, WIDE_W, BUTTON_H))),
        _ => None,
    }
}

impl OptionsScreen {
    pub fn capturing(&self) -> bool {
        self.capture.is_some()
    }

    pub fn set_language(&mut self, lang: Lang) {
        self.lang = lang;
    }

    pub fn set_singleplayer(&mut self, singleplayer: bool) {
        self.singleplayer = singleplayer;
    }

    pub fn set_difficulty(&mut self, difficulty: u8) {
        self.difficulty = difficulty.min(3);
    }

    pub fn tr<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        tr(&self.lang, key, fallback)
    }

    /// Opens a page from the start of its list.
    pub fn open(&mut self, page: Page, options: &GameOptions) {
        self.page = page;
        self.scroll = 0.0;
        self.dragging = None;
        self.focus = None;
        self.sliding = false;
        self.capture = None;
        match page {
            Page::KeyBinds => self.binds = bind_rows(&self.lang),
            Page::Language => {
                self.every_language = available_languages();
                self.languages.clone_from(&self.every_language);
                self.search.clear();
                let current = v774_settings::locale(options);
                self.selected_language = self
                    .languages
                    .iter()
                    .map(|(code, _)| code)
                    .find(|code| code.eq_ignore_ascii_case(&current))
                    .cloned();
                self.center_language = true;
                self.focus = Some(Spot::Search);
            }
            Page::Roll => self.roll = Some(crate::v774_credits::CreditsRoll::open()),
            _ => self.roll = None,
        }
    }

    /// [`Self::open`] by a key: the first widget is in focus.
    pub fn open_by_key(&mut self, page: Page, size: (f32, f32), options: &GameOptions) {
        self.size = size;
        self.open(page, options);
        self.keyboard = true;
        self.walk(Way::Next, options);
    }

    /// The roll's logo pieces get their icon slots (called once a frame while the roll is open).
    pub fn resolve_roll_icons(
        &mut self,
        resolve: &mut dyn FnMut(&str, &mako_assets::Image) -> Option<u16>,
    ) {
        if let Some(roll) = &mut self.roll {
            roll.resolve_icons(resolve);
        }
    }

    /// The credits roll is the open page.
    pub fn rolling(&self) -> bool {
        self.page == Page::Roll
    }

    /// The shot harness: where the roll is, in GUI pixels.
    pub fn set_roll_scroll(&mut self, scroll: f32) {
        if let Some(roll) = &mut self.roll {
            roll.set_scroll(scroll);
        }
    }

    fn row_height(&self) -> f32 {
        match self.page {
            Page::Language => LANGUAGE_ROW,
            Page::KeyBinds => BIND_ROW,
            _ => ROW,
        }
    }

    /// What the Options page shows in a grid cell. In a world (singleplayer) the top row holds
    /// FOV and Difficulty and Online is left out; joined to a server it holds FOV and Online and
    /// the Difficulty button is gone (real frame `options_online`, oracle run 50579217365).
    fn shown(&self, item: Item, rect: Rect) -> Option<(Item, Rect)> {
        if self.page != Page::Options {
            return Some((item, rect));
        }
        match item {
            Item::Difficulty if !self.singleplayer => Some((
                Item::Link(Page::Online),
                Rect::new(rect.x, rect.y, rect.w + 20.0, rect.h),
            )),
            Item::Link(Page::Online) => None,
            _ => Some((item, rect)),
        }
    }

    fn row_count(&self) -> usize {
        match self.page {
            Page::KeyBinds => self.binds.len(),
            Page::Language => self.languages.len(),
            page => page.rows().len(),
        }
    }

    fn max_scroll(&self, height: f32) -> f32 {
        // The Options page is a fixed grid on the blurred world, it never scrolls (real frame).
        if matches!(self.page, Page::Options | Page::Credits) {
            return 0.0;
        }
        let (top, bottom) = list_bounds(self.page, height);
        // The real list is its rows and 4 px (scroll bar measured on the chat settings frame).
        let content = self.rows_height(self.row_count()) + LIST_PAD;
        (content - (bottom - top)).max(0.0)
    }

    fn list_pad(&self) -> f32 {
        if self.page == Page::KeyBinds {
            BIND_TOP
        } else {
            LIST_PAD
        }
    }

    fn row_y(&self, index: usize) -> f32 {
        if self.page == Page::Options {
            return MAIN_ROWS.get(index).copied().unwrap_or(0.0);
        }
        if self.page == Page::Credits {
            return 63.0 + index as f32 * 28.0;
        }
        list_bounds(self.page, 0.0).0 + self.list_pad() + self.rows_height(index)
            - self.scroll.floor()
    }

    /// The height of the first `count` rows of the list.
    fn rows_height(&self, count: usize) -> f32 {
        let rows = self.page.rows();
        if !rows.iter().any(|row| matches!(row, Row::Header(..))) {
            return count as f32 * self.row_height();
        }
        rows.iter()
            .take(count)
            .enumerate()
            .map(|(index, row)| match row {
                Row::Header(..) if index == 0 => HEADER_ROW,
                Row::Header(..) => HEADER_GAP + HEADER_ROW,
                _ => self.row_height(),
            })
            .sum()
    }

    pub fn scroll(&mut self, notches: f32, size: (f32, f32)) {
        let max = self.max_scroll(size.1);
        // A wheel notch moves a list half a row (measured on Key Binds, rows of 20, run
        // 51050914126, and on the world list), and Scroll Sensitivity makes parts of notches
        // (`1.21.11-screens-wheel`, run 52136469157).
        self.scroll = (self.scroll - notches * self.row_height() / 2.0).clamp(0.0, max);
    }

    fn footer(&self, (w, h): (f32, f32)) -> [Option<(Hit, Rect)>; 2] {
        let x = (w / 2.0).floor();
        let y = if self.page == Page::Language {
            h - 28.0
        } else {
            h - FOOTER + ((FOOTER - BUTTON_H) / 2.0).ceil()
        };
        let left = Rect::new(x - 154.0, y, HALF_W, BUTTON_H);
        let right = Rect::new(x + 4.0, y, HALF_W, BUTTON_H);
        match self.page {
            Page::Roll => [None, None],
            Page::KeyBinds => [Some((Hit::ResetKeys, left)), Some((Hit::Done, right))],
            Page::Accessibility => [Some((Hit::Guide, left)), Some((Hit::Done, right))],
            Page::Language => [Some((Hit::FontSettings, left)), Some((Hit::Done, right))],
            _ => [
                Some((Hit::Done, Rect::new(x - DONE_W / 2.0, y, DONE_W, BUTTON_H))),
                None,
            ],
        }
    }

    fn hit(&self, cursor: (f32, f32), size: (f32, f32)) -> Option<Hit> {
        for (hit, rect) in self.footer(size).into_iter().flatten() {
            if rect.contains(cursor) {
                return Some(hit);
            }
        }
        let x = (size.0 / 2.0).floor();
        if self.page == Page::Language && search_rect(x).contains(cursor) {
            return Some(Hit::Search);
        }
        let (top, bottom) = list_bounds(self.page, size.1);
        if cursor.1 < top || cursor.1 >= bottom {
            return None;
        }
        for index in 0..self.row_count() {
            let y = self.row_y(index);
            match self.page {
                Page::KeyBinds => {
                    let BindRow::Bind { which, .. } = &self.binds[index] else {
                        continue;
                    };
                    let (key, reset) = bind_rects(x, y);
                    if key.contains(cursor) {
                        return Some(Hit::BindKey(*which));
                    }
                    if reset.contains(cursor) {
                        return Some(Hit::BindReset(*which));
                    }
                }
                Page::Language => {
                    if language_rect(x, y).contains(cursor) {
                        return Some(Hit::Language(index));
                    }
                }
                page => {
                    let row = page.rows()[index];
                    for which in 0..2 {
                        if let Some((item, rect)) = column(self.page, row, which, x, y)
                            && let Some((item, rect)) = self.shown(item, rect)
                            && rect.contains(cursor)
                        {
                            return Some(Hit::Item(item, rect));
                        }
                    }
                }
            }
        }
        None
    }

    fn after_change(opt: Opt, options: &mut GameOptions) {
        if opt.in_quality_section() {
            options.modern.set(Setting::GraphicsPreset, 3.0);
        }
    }

    /// Left (or other) mouse button press at `cursor` (GUI units).
    pub fn press(
        &mut self,
        button: MouseButton,
        cursor: (f32, f32),
        size: (f32, f32),
        options: &mut GameOptions,
    ) -> Outcome {
        if let Some(which) = self.capture.take() {
            if let Some(bind) = Bind::mouse(button) {
                which.set(options, bind);
            }
            return Outcome::Changed;
        }
        if button != MouseButton::Left {
            return Outcome::None;
        }
        let Some(hit) = self.hit(cursor, size) else {
            return Outcome::None;
        };
        if let Hit::Item(item, _) = hit
            && !item.usable()
        {
            return Outcome::None;
        }
        self.keyboard = false;
        self.sliding = false;
        self.focus = hit.spot().or(self.focus);
        if let Hit::Item(Item::Opt(opt), rect) = hit
            && opt.slider(options).is_some()
        {
            self.dragging = Some(opt);
            opt.set_slider(options, slider_t(rect, cursor.0));
            Self::after_change(opt, options);
            return Outcome::Changed;
        }
        self.activate(hit, options)
    }

    /// What a click on a widget, or Enter on it, does.
    fn activate(&mut self, hit: Hit, options: &mut GameOptions) -> Outcome {
        match hit {
            Hit::Done => self.back(options),
            Hit::Guide => Outcome::OpenUrl(ACCESSIBILITY_URL),
            Hit::Heading(_) | Hit::Search | Hit::Languages => Outcome::None,
            // The real button is greyed out while every bind is at its default (measured frame
            // `screen_keybinds-keybinds`).
            Hit::ResetKeys if options.keys.all_default() && options.modern.binds_default() => {
                Outcome::None
            }
            Hit::ResetKeys => {
                options.keys.reset_all();
                options.modern.reset_binds();
                Outcome::Changed
            }
            Hit::FontSettings => {
                let outcome = self.apply_language(options);
                self.go(Page::Font, options);
                outcome
            }
            Hit::BindKey(which) => {
                self.capture = Some(which);
                Outcome::None
            }
            Hit::BindReset(which) => {
                which.set(options, which.default_bind());
                Outcome::Changed
            }
            Hit::Language(index) => {
                self.selected_language = self.languages.get(index).map(|(code, _)| code.clone());
                Outcome::None
            }
            Hit::Item(Item::Link(page), _) => {
                if page == Page::Controls {
                    self.from_accessibility = self.page == Page::Accessibility;
                }
                self.go(page, options);
                Outcome::None
            }
            Hit::Item(Item::Packs, _) => Outcome::Packs,
            Hit::Item(Item::Plain(key, _), _) if key.ends_with(".credits") => {
                self.go(Page::Roll, options);
                Outcome::None
            }
            Hit::Item(Item::Difficulty, _) if self.singleplayer => {
                // The real client cycles peaceful, easy, normal, hard and asks the server.
                Outcome::Difficulty((self.difficulty + 1) % 4)
            }
            Hit::Item(Item::Plain(key, _), _) if key.ends_with(".attribution") => {
                Outcome::OpenUrl(ATTRIBUTION_URL)
            }
            Hit::Item(Item::Plain(key, _), _) if key.ends_with(".licenses") => {
                Outcome::OpenUrl(LICENSES_URL)
            }
            Hit::Item(Item::Device, _) => {
                options.sound_device =
                    next_device(&options.sound_device, &mako_audio::output_devices());
                Outcome::Changed
            }
            Hit::Item(Item::Off(..) | Item::Plain(..) | Item::Narrator | Item::Difficulty, _) => {
                Outcome::None
            }
            Hit::Item(Item::Opt(opt), _) => {
                opt.press(options);
                Self::after_change(opt, options);
                Outcome::Changed
            }
        }
    }

    pub fn drag(
        &mut self,
        cursor: (f32, f32),
        size: (f32, f32),
        options: &mut GameOptions,
    ) -> Outcome {
        let Some(opt) = self.dragging else {
            return Outcome::None;
        };
        let x = (size.0 / 2.0).floor();
        let rows = self.page.rows();
        for (index, row) in rows.iter().enumerate() {
            for which in 0..2 {
                if let Some((Item::Opt(found), rect)) =
                    column(self.page, *row, which, x, self.row_y(index))
                    && found == opt
                {
                    let before = opt.slider(options);
                    opt.set_slider(options, slider_t(rect, cursor.0));
                    if opt.slider(options) == before {
                        return Outcome::None;
                    }
                    Self::after_change(opt, options);
                    return Outcome::Changed;
                }
            }
        }
        Outcome::None
    }

    pub fn release(&mut self) {
        self.dragging = None;
    }

    /// A key press while the screen is open. Esc goes back a page (or, while
    /// a bind waits for a key, clears that bind).
    pub fn key(&mut self, code: KeyCode, mods: Mods, options: &mut GameOptions) -> Outcome {
        if let Some(which) = self.capture.take() {
            let bind = if code == KeyCode::Escape {
                Some(Bind::None)
            } else {
                Bind::key(code)
            };
            if let Some(bind) = bind {
                which.set(options, bind);
            }
            return Outcome::Changed;
        }
        if code == KeyCode::Escape {
            return self.back(options);
        }
        self.keyboard = true;
        if let Some(way) = Way::of(code, mods.shift) {
            if let Some(Spot::Item(Item::Opt(opt))) = self.focus
                && self.sliding
                && matches!(way, Way::Left | Way::Right)
                && let Some(t) = opt.slider(options)
            {
                let spots = self.spots(self.size, options);
                let width = spots
                    .iter()
                    .find(|(hit, _)| hit.spot() == self.focus)
                    .map_or(150.0, |(_, rect)| rect.w);
                // An arrow key is one pixel of the handle's way.
                let pixel = 1.0 / (width - KNOB_W);
                let by = if way == Way::Left { -pixel } else { pixel };
                opt.set_slider(options, (t + by).clamp(0.0, 1.0));
                Self::after_change(opt, options);
                return Outcome::Changed;
            }
            self.walk(way, options);
            return Outcome::None;
        }
        if !matches!(code, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space) {
            return Outcome::None;
        }
        let spots = self.spots(self.size, options);
        let Some((hit, _)) = spots.iter().find(|(hit, _)| hit.spot() == self.focus) else {
            return Outcome::None;
        };
        if let Hit::Item(Item::Opt(opt), _) = hit
            && opt.slider(options).is_some()
        {
            self.sliding = !self.sliding;
            return Outcome::None;
        }
        if matches!(hit, Hit::Heading(_) | Hit::Search | Hit::Languages) {
            return Outcome::None;
        }
        self.clicked = true;
        let page = self.page;
        let outcome = self.activate(*hit, options);
        if self.page != page && self.focus.is_none() {
            // A page the keyboard opened has its first widget in focus.
            self.walk(Way::Next, options);
        }
        outcome
    }

    /// A page opened from this one; going back finds this one as it was.
    fn go(&mut self, page: Page, options: &GameOptions) {
        let here = (self.page, self.scroll, self.focus);
        self.open(page, options);
        self.left.push(here);
    }

    /// Whether a key pressed a button since the last call.
    pub fn take_click(&mut self) -> bool {
        std::mem::take(&mut self.clicked)
    }

    /// Everything the keyboard can be on, in Tab's order: the list, then the buttons below.
    fn spots(&self, size: (f32, f32), options: &GameOptions) -> Vec<(Hit, Rect)> {
        let mut out = Vec::new();
        let x = (size.0 / 2.0).floor();
        if self.page == Page::Language {
            let (top, bottom) = list_bounds(self.page, size.1);
            out.push((Hit::Search, search_rect(x)));
            let list = Rect::new(x - 135.0, top, 270.0, bottom - top);
            if !self.languages.is_empty() {
                out.push((Hit::Languages, list));
            }
        }
        for index in 0..self.row_count() {
            let y = self.row_y(index);
            match self.page {
                Page::KeyBinds => {
                    let BindRow::Bind { which, .. } = &self.binds[index] else {
                        let middle = Rect::new(x - 10.0, y + 1.0, 20.0, HEADING_H);
                        out.push((Hit::Heading(index), middle));
                        continue;
                    };
                    let (key, reset) = bind_rects(x, y);
                    out.push((Hit::BindKey(*which), key));
                    if which.get(options) != which.default_bind() {
                        out.push((Hit::BindReset(*which), reset));
                    }
                }
                Page::Language | Page::Roll => {}
                page => {
                    let row = page.rows()[index];
                    let shown = (0..2)
                        .filter_map(|which| column(self.page, row, which, x, y))
                        .filter_map(|(item, rect)| self.shown(item, rect))
                        .filter(|(item, _)| item.usable());
                    out.extend(shown.map(|(item, rect)| (Hit::Item(item, rect), rect)));
                }
            }
        }
        let defaults = options.keys.all_default() && options.modern.binds_default();
        let footer = self.footer(size).into_iter().flatten();
        out.extend(footer.filter(|(hit, _)| *hit != Hit::ResetKeys || !defaults));
        out
    }

    /// The arrow keys pick another language while the list has the keyboard; false at its ends.
    fn next_language(&mut self, way: Way) -> bool {
        if self.focus != Some(Spot::Languages) {
            return false;
        }
        let chosen = self.selected_language.as_ref();
        let at = self
            .languages
            .iter()
            .position(|(code, _)| Some(code) == chosen);
        let next = match (way, at) {
            (Way::Down, Some(at)) => at + 1,
            (Way::Up, Some(at)) if at > 0 => at - 1,
            (Way::Down, None) => 0,
            _ => return false,
        };
        let Some((code, _)) = self.languages.get(next) else {
            return false;
        };
        self.selected_language = Some(code.clone());
        self.reveal_language();
        true
    }

    fn reveal_language(&mut self) {
        let chosen = self.selected_language.as_ref();
        if let Some(index) = self
            .languages
            .iter()
            .position(|(code, _)| Some(code) == chosen)
        {
            self.reveal(language_rect(0.0, self.row_y(index)));
        }
    }

    fn walk(&mut self, way: Way, options: &GameOptions) {
        if self.next_language(way) {
            return;
        }
        let hits = self.spots(self.size, options);
        let spots: Vec<(Spot, Rect)> = hits
            .iter()
            .filter_map(|(hit, rect)| Some((hit.spot()?, *rect)))
            .collect();
        let in_list = |spot: Spot| !matches!(spot, Spot::Below(_));
        let list = spots.iter().filter(|(spot, _)| in_list(*spot)).count();
        // The list comes first for the arrow keys: the buttons below are only reached from its
        // end.
        let next = match self.focus {
            Some(focus) if !way.is_tab() && in_list(focus) => {
                step(&spots[..list], Some(focus), way).or_else(|| step(&spots, Some(focus), way))
            }
            focus => step(&spots, focus, way),
        };
        let Some(next) = next else {
            return;
        };
        self.focus = Some(next);
        self.sliding = way.is_tab();
        if self.page == Page::Language {
            if next == Spot::Languages {
                self.reveal_language();
            }
        } else if in_list(next)
            && let Some((_, rect)) = spots.iter().find(|(spot, _)| *spot == next)
        {
            self.reveal(*rect);
        }
    }

    /// Scrolls until the whole row of a widget is in the list.
    fn reveal(&mut self, widget: Rect) {
        let (top, bottom) = list_bounds(self.page, self.size.1);
        let end = widget.y + self.row_height();
        if widget.y < top + self.list_pad() {
            self.scroll -= top + self.list_pad() - widget.y;
        } else if end > bottom {
            self.scroll += end - bottom;
        }
        self.scroll = self.scroll.clamp(0.0, self.max_scroll(self.size.1));
    }

    /// Typing on the Language page goes into its search box: the list keeps the languages whose
    /// shown name has the text in it (`1.21.11-screens-tips/language`). True when it took the key.
    pub fn typed(&mut self, code: KeyCode, text: Option<&str>, mods: Mods) -> bool {
        let elsewhere = !matches!(self.focus, None | Some(Spot::Search));
        let walks = matches!(
            code,
            KeyCode::Escape
                | KeyCode::Tab
                | KeyCode::ArrowUp
                | KeyCode::ArrowDown
                | KeyCode::Enter
                | KeyCode::NumpadEnter
        );
        if self.page != Page::Language || elsewhere || walks {
            return false;
        }
        if self.search.key(code, text, mods) {
            let wanted = self.search.text().to_lowercase();
            self.languages = self
                .every_language
                .iter()
                .filter(|(_, name)| language_matches(name, &wanted))
                .cloned()
                .collect();
            self.scroll = 0.0;
        }
        true
    }

    /// The explanation of what the mouse is on, with that widget's place.
    fn tooltip(
        &self,
        cursor: (f32, f32),
        size: (f32, f32),
        options: &GameOptions,
    ) -> Option<(String, Rect)> {
        match self.hit(cursor, size)? {
            Hit::Item(item, rect) => Some((self.explanation(item, options)?, rect)),
            Hit::BindKey(which) => {
                let text = self.shared_key(which, options)?;
                let spots = self.spots(size, options);
                let (_, rect) = spots.iter().find(|(hit, _)| *hit == Hit::BindKey(which))?;
                Some((text, *rect))
            }
            _ => None,
        }
    }

    /// The same for the widget the keyboard went to.
    fn focused_tooltip(&self, size: (f32, f32), options: &GameOptions) -> Option<(String, Rect)> {
        let text = match self.focus.filter(|_| self.keyboard)? {
            Spot::Item(item) => self.explanation(item, options)?,
            Spot::BindKey(which) => self.shared_key(which, options)?,
            _ => return None,
        };
        let spots = self.spots(size, options);
        let (_, rect) = spots.iter().find(|(hit, _)| hit.spot() == self.focus)?;
        Some((text, *rect))
    }

    /// "This key is also used for:" and the names of the others, in the order of the list.
    fn shared_key(&self, which: BindRef, options: &GameOptions) -> Option<String> {
        if self.capture == Some(which) {
            return None;
        }
        let names: Vec<&str> = self
            .binds
            .iter()
            .filter_map(|row| match row {
                BindRow::Bind {
                    which: other,
                    key,
                    fallback,
                } if clash(which, *other, options) => Some(tr(&self.lang, key, fallback)),
                _ => None,
            })
            .collect();
        if names.is_empty() {
            return None;
        }
        let line = tr(
            &self.lang,
            "controls.keybinds.duplicateKeybinds",
            "This key is also used for:\n%s",
        );
        Some(line.replacen("%s", &names.join(", "), 1))
    }

    fn explanation(&self, item: Item, options: &GameOptions) -> Option<String> {
        Some(match item {
            Item::Opt(Opt::M(setting)) => {
                crate::v774_option_tips::text(setting, options, &self.lang)?
            }
            Item::Off("options.telemetry", _) => tr(
                &self.lang,
                "options.telemetry.disabled",
                "Telemetry is disabled.",
            )
            .to_owned(),
            _ => return None,
        })
    }

    fn apply_language(&mut self, options: &mut GameOptions) -> Outcome {
        let Some(code) = &self.selected_language else {
            return Outcome::None;
        };
        if code.eq_ignore_ascii_case(&options.lang) {
            return Outcome::None;
        }
        options.lang = v774_settings::shared_lang(code);
        Outcome::Saved
    }

    fn back(&mut self, options: &mut GameOptions) -> Outcome {
        self.dragging = None;
        self.capture = None;
        if self.page == Page::Language {
            self.apply_language(options);
        }
        match self.page.parent() {
            Some(parent) => {
                let parent = if self.page == Page::Controls && self.from_accessibility {
                    Page::Accessibility
                } else {
                    parent
                };
                let left = self.left.pop().filter(|(page, ..)| *page == parent);
                self.open(parent, options);
                if let Some((_, scroll, focus)) = left {
                    (self.scroll, self.focus) = (scroll, focus);
                }
                Outcome::Saved
            }
            None => Outcome::Exit,
        }
    }

    pub fn draw(&mut self, ui: &mut Ui, cursor: (f32, f32), options: &GameOptions) {
        let (w, h) = ui.size();
        self.size = (w, h);
        if self.page == Page::Roll {
            if let Some(roll) = &mut self.roll {
                roll.draw(ui, std::time::Instant::now());
            }
            return;
        }
        let x = (w / 2.0).floor();
        let (top, bottom) = list_bounds(self.page, h);
        let max = self.max_scroll(h);
        if std::mem::take(&mut self.center_language)
            && let Some(index) = self
                .languages
                .iter()
                .position(|(code, _)| Some(code) == self.selected_language.as_ref())
        {
            // The real list shows the chosen language with its row top 3.5 below the middle
            // (row 106 of a list from 36 to 187).
            let row_top = LANGUAGE_HEADER + self.list_pad() + index as f32 * LANGUAGE_ROW;
            self.scroll = row_top - (top + (bottom - top - LANGUAGE_ROW) / 2.0 + 3.5);
        }
        self.scroll = self.scroll.clamp(0.0, max);
        let in_list = cursor.1 >= top && cursor.1 < bottom;
        let (key, fallback) = self.page.title();
        let title = tr(&self.lang, key, fallback);
        let title_y = if self.page == Page::Language {
            4.0
        } else {
            ((HEADER - 9.0) / 2.0).floor()
        };
        centred(ui, w, title_y, title, WHITE);
        if self.page == Page::Language {
            // The search box: a 1 px frame round black, 200 by 15, below the title. It is white
            // while the box has the keyboard, and the hint shows while it has not.
            let typing = matches!(self.focus, None | Some(Spot::Search));
            let frame = if typing { WHITE } else { 0xa0a0a0 };
            let Rect { x: left, y, w, h } = search_rect(x);
            ui.rect(left, y, w, h, rgb(frame), 0.0);
            ui.rect(left + 1.0, y + 1.0, w - 2.0, h - 2.0, rgba(0, 1.0), 0.0);
            if !typing && self.search.text().is_empty() {
                let hint = tr(&self.lang, "gui.language.search", "Search...");
                // The hint stands 6 below the top of its box, the text here only 4.
                crate::v774_worlds::draw_hint(ui, Rect::new(left, y - 2.0, w, h), hint);
            } else {
                self.search
                    .draw(ui, (x - 96.0, 21.0, 192.0, 11.0), TEXT, 0, typing);
            }
        }
        // The Options page itself is a plain grid on the blurred world: no list, no separators.
        if !matches!(self.page, Page::Options | Page::Credits) {
            draw_list_chrome(ui, w, top, bottom);
        }
        if self.page == Page::Language {
            let Texts { out, .. } = &mut self.texts;
            out.clear();
            compose(
                out,
                tr(
                    &self.lang,
                    "options.languageAccuracyWarning",
                    "(Language translations may not be 100%% accurate)",
                ),
                &[],
            );
            centred(ui, w, 195.0, out, LANGUAGE_NOTE);
        }
        if matches!(self.page, Page::Options | Page::Credits) {
            ui.set_clip(Some((0.0, 0.0, w, h)));
        } else {
            ui.set_clip(Some((0.0, top, w, bottom - top)));
        }
        let row_h = self.row_height();
        for index in 0..self.row_count() {
            let y = self.row_y(index);
            if y + row_h < top || y > bottom {
                continue;
            }
            match self.page {
                Page::KeyBinds => self.draw_bind_row(ui, index, x, y, cursor, in_list, options),
                Page::Language => self.draw_language_row(ui, index, x, y, cursor, in_list),
                page => self.draw_row(ui, page.rows()[index], x, y, cursor, in_list, options),
            }
        }
        ui.set_clip(None);
        if max > 0.0 {
            let track = bottom - top;
            let thumb = (track * track / (track + max))
                .floor()
                .clamp(32.0, track - 8.0);
            let thumb_y = top + (track - thumb) * self.scroll / max;
            // 8 right of the row's right edge: 155 (buttons), 135 (languages), 168 (key binds).
            let bar_x = x + match self.page {
                Page::Language => 143.0,
                Page::KeyBinds => 178.0,
                _ => 163.0,
            };
            ui.rect(bar_x, top, 6.0, track, rgba(0x000000, 1.0), 0.0);
            ui.rect(bar_x, thumb_y, 6.0, thumb, rgba(0x808080, 1.0), 0.0);
            ui.rect(bar_x, thumb_y, 5.0, thumb - 1.0, rgba(0xc0c0c0, 1.0), 0.0);
        }
        for (hit, rect) in self.footer((w, h)).into_iter().flatten() {
            let (key, fallback) = match hit {
                Hit::ResetKeys => ("controls.resetAll", "Reset Keys"),
                Hit::FontSettings => Page::Font.link(),
                Hit::Guide => ("options.accessibility.link", "Accessibility Guide"),
                _ => ("gui.done", "Done"),
            };
            let label = tr(&self.lang, key, fallback);
            let enabled = hit != Hit::ResetKeys
                || !(options.keys.all_default() && options.modern.binds_default());
            let color = if enabled { TEXT } else { 0xa0a0a0 };
            draw_button(
                ui,
                rect,
                label,
                enabled,
                enabled && (rect.contains(cursor) || hit.spot() == self.focus),
                color,
            );
        }
        if let Some((text, widget)) = self.tooltip(cursor, (w, h), options) {
            crate::v774_option_tips::draw(ui, &text, cursor, widget);
        } else if let Some((text, widget)) = self.focused_tooltip((w, h), options) {
            crate::v774_option_tips::draw_focused(ui, &text, widget);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &mut self,
        ui: &mut Ui,
        row: Row,
        x: f32,
        y: f32,
        cursor: (f32, f32),
        in_list: bool,
        options: &GameOptions,
    ) {
        if let Row::Header(key, fallback) = row {
            let text = tr(&self.lang, key, fallback);
            let first = self.page.rows().first() == Some(&row);
            let y = if first { y } else { y + HEADER_GAP };
            shadowed(ui, x - 155.0, y, text, WHITE);
            return;
        }
        for which in 0..2 {
            let Some((item, rect)) = column(self.page, row, which, x, y) else {
                continue;
            };
            let Some((item, rect)) = self.shown(item, rect) else {
                continue;
            };
            let focused = self.focus == Some(Spot::Item(item));
            let over = in_list && rect.contains(cursor);
            let hover = over || focused;
            match item {
                Item::Difficulty => {
                    const NAMES: [(&str, &str); 4] = [
                        ("options.difficulty.peaceful", "Peaceful"),
                        ("options.difficulty.easy", "Easy"),
                        ("options.difficulty.normal", "Normal"),
                        ("options.difficulty.hard", "Hard"),
                    ];
                    let (key, fallback) = NAMES[usize::from(self.difficulty.min(3))];
                    let Texts { out, .. } = &mut self.texts;
                    out.clear();
                    generic(
                        out,
                        &self.lang,
                        tr(&self.lang, "options.difficulty", "Difficulty"),
                        tr(&self.lang, key, fallback),
                    );
                    draw_button(ui, rect, out, true, hover, TEXT);
                    // The lock beside it; a hosted game's difficulty is not locked.
                    let lock = Rect::new(rect.x + rect.w, rect.y, 20.0, BUTTON_H);
                    let lit = in_list && lock.contains(cursor);
                    match BUTTON_SPRITES
                        .with(std::cell::Cell::get)
                        .and_then(|sprites| sprites.unlocked)
                    {
                        Some(pair) => ui.sprite(
                            lock.x,
                            lock.y,
                            lock.w,
                            lock.h,
                            pair[usize::from(lit)],
                            rgb(WHITE),
                        ),
                        None => draw_frame(ui, lock, false, true),
                    }
                }
                Item::Link(page) => {
                    let (key, fallback) = page.link();
                    draw_button(ui, rect, tr(&self.lang, key, fallback), true, hover, TEXT);
                }
                Item::Off(key, fallback) => {
                    draw_button(ui, rect, tr(&self.lang, key, fallback), false, false, TEXT);
                }
                Item::Plain(key, fallback) => {
                    draw_button(ui, rect, tr(&self.lang, key, fallback), true, hover, TEXT);
                }
                Item::Packs => {
                    let label = tr(&self.lang, "options.resourcepack", "Resource Packs...");
                    draw_button(ui, rect, label, true, hover, TEXT);
                }
                Item::Narrator => {
                    let Texts { out, .. } = &mut self.texts;
                    out.clear();
                    generic(
                        out,
                        &self.lang,
                        tr(&self.lang, "options.narrator", "Narrator"),
                        tr(&self.lang, "options.narrator.notavailable", "Not Available"),
                    );
                    draw_button(ui, rect, out, false, false, TEXT);
                }
                Item::Device => {
                    let Texts { out, .. } = &mut self.texts;
                    out.clear();
                    let name = if options.sound_device.is_empty() {
                        tr(&self.lang, "options.audioDevice.default", "System Default")
                    } else {
                        &options.sound_device
                    };
                    generic(
                        out,
                        &self.lang,
                        tr(&self.lang, "options.audioDevice", "Device"),
                        name,
                    );
                    draw_button(ui, rect, out, true, hover, TEXT);
                }
                Item::Opt(opt) => {
                    write_label(opt, options, &self.lang, &mut self.texts);
                    let label = self.texts.out.as_str();
                    match opt.slider(options) {
                        Some(t) => {
                            let sliding = focused && self.sliding;
                            let lit = over || sliding || self.dragging == Some(opt);
                            if !draw_slider_widget(ui, rect, t, lit, focused && !sliding) {
                                draw_frame(ui, rect, false, true);
                                let knob = Rect::new(
                                    rect.x + t * (rect.w - KNOB_W),
                                    rect.y,
                                    KNOB_W,
                                    rect.h,
                                );
                                draw_frame(ui, knob, lit, true);
                            }
                            draw_label(ui, rect, label, lit, true, TEXT);
                        }
                        None => {
                            let usable = item.usable();
                            draw_button(ui, rect, label, usable, usable && hover, TEXT);
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_bind_row(
        &mut self,
        ui: &mut Ui,
        index: usize,
        x: f32,
        y: f32,
        cursor: (f32, f32),
        in_list: bool,
        options: &GameOptions,
    ) {
        match &self.binds[index] {
            BindRow::Header(category) => {
                let (key, fallback) = category.translation();
                let text = tr(&self.lang, key, fallback);
                if self.focus == Some(Spot::Heading(index)) {
                    // 4 around the text (`1.21.11-screens-keys2/binds`).
                    let width = ui.text_width(text, TEXT_SIZE, Weight::Regular);
                    let left = ((ui.size().0 - width) / 2.0).floor() - 4.0;
                    ui.rect(left, y + 1.0, width + 8.0, HEADING_H, rgb(WHITE), 0.0);
                    let (w, h) = (width + 6.0, HEADING_H - 2.0);
                    ui.rect(left + 1.0, y + 2.0, w, h, rgba(0, 1.0), 0.0);
                }
                centred(ui, ui.size().0, y + 5.0, text, WHITE);
            }
            BindRow::Bind {
                which,
                key,
                fallback,
            } => {
                let which = *which;
                let name = tr(&self.lang, key, fallback);
                let text_y = y + ((BUTTON_H - ui.line_height(TEXT_SIZE)) / 2.0).floor();
                shadowed(ui, x - 168.0, text_y, name, WHITE);
                let (key_rect, reset_rect) = bind_rects(x, y);
                let Texts { out, a, .. } = &mut self.texts;
                out.clear();
                let capturing = self.capture == Some(which);
                if capturing {
                    out.push_str("> ");
                }
                write_bind(which.get(options), &self.lang, out, a);
                if capturing {
                    out.push_str(" <");
                }
                let shared = !capturing
                    && self.binds.iter().any(|row| match row {
                        BindRow::Bind { which: other, .. } => clash(which, *other, options),
                        BindRow::Header(_) => false,
                    });
                if shared {
                    ui.rect(key_rect.x - 6.0, y + 1.0, 3.0, 17.0, rgb(CONFLICT), 0.0);
                    a.clone_from(out);
                    out.clear();
                    let _ = write!(out, "[ {a} ]");
                }
                let color = if capturing || shared { CAPTURE } else { TEXT };
                let focused = |spot| self.focus == Some(spot);
                let hover = in_list && key_rect.contains(cursor) || focused(Spot::BindKey(which));
                draw_button(ui, key_rect, out, true, hover, color);
                let width = ui.text_width(out, TEXT_SIZE, Weight::Regular);
                if shared && width <= key_rect.w - 2.0 * LABEL_MARGIN {
                    // Only the brackets are yellow.
                    let inner = ui.text_width("[ ", TEXT_SIZE, Weight::Regular);
                    let left = key_rect.x + (key_rect.w / 2.0).floor() - (width / 2.0).floor();
                    shadowed(ui, left + inner, text_y, a, WHITE);
                }
                let changed = which.get(options) != which.default_bind();
                let reset = tr(&self.lang, "controls.reset", "Reset");
                let hover =
                    in_list && reset_rect.contains(cursor) || focused(Spot::BindReset(which));
                draw_button(ui, reset_rect, reset, changed, hover && changed, TEXT);
            }
        }
    }

    fn draw_language_row(
        &mut self,
        ui: &mut Ui,
        index: usize,
        x: f32,
        y: f32,
        cursor: (f32, f32),
        in_list: bool,
    ) {
        let rect = language_rect(x, y);
        if self.selected_language.as_ref() == Some(&self.languages[index].0) {
            let frame = if self.focus == Some(Spot::Languages) {
                WHITE
            } else {
                0x808080
            };
            ui.rect(rect.x, rect.y, rect.w, rect.h, rgb(frame), 0.0);
            ui.rect(
                rect.x + 1.0,
                rect.y + 1.0,
                rect.w - 2.0,
                rect.h - 2.0,
                rgba(0x000000, 1.0),
                0.0,
            );
        } else if in_list && rect.contains(cursor) {
            ui.stroke(rect.x, rect.y, rect.w, rect.h, rgb(0x808080), 0.0, 1.0);
        }
        let name = &self.languages[index].1;
        centred(ui, ui.size().0, y + 5.0, name, WHITE);
    }
}

fn bind_rects(x: f32, y: f32) -> (Rect, Rect) {
    (
        Rect::new(x + 38.0, y, 75.0, BUTTON_H),
        Rect::new(x + 118.0, y, 50.0, BUTTON_H),
    )
}

/// The search box of the Language page.
fn search_rect(x: f32) -> Rect {
    Rect::new(x - 100.0, 17.0, 200.0, 15.0)
}

fn language_rect(x: f32, y: f32) -> Rect {
    Rect::new(x - 135.0, y, 270.0, LANGUAGE_ROW)
}

fn slider_t(rect: Rect, x: f32) -> f32 {
    ((x - rect.x - KNOB_W / 2.0) / (rect.w - KNOB_W)).clamp(0.0, 1.0)
}

fn centred(ui: &mut Ui, width: f32, y: f32, text: &str, color: u32) {
    let w = ui.text_width(text, TEXT_SIZE, Weight::Regular);
    shadowed(
        ui,
        (width / 2.0).floor() - (w / 2.0).floor(),
        y,
        text,
        color,
    );
}

/// Menu text the way the real client draws it: the colour over a copy one GUI pixel right and
/// down in a quarter of the brightness (`(c & 0xfcfcfc) >> 2`, measured on the real frames).
pub fn shadowed(ui: &mut Ui, x: f32, y: f32, text: &str, color: u32) {
    let shadow = (color & 0xfcfcfc) >> 2;
    ui.text(
        x + 1.0,
        y + 1.0,
        text,
        TEXT_SIZE,
        Weight::Regular,
        rgb(shadow),
    );
    ui.text(x, y, text, TEXT_SIZE, Weight::Regular, rgb(color));
}

thread_local! {
    /// Where the jar's `widget/button`, `widget/button_highlighted` and `widget/button_disabled`
    /// sprites sit in the GUI atlas, set by the game every frame; without them buttons are flat.
    static BUTTON_SPRITES: std::cell::Cell<Option<ButtonSprites>> = const { std::cell::Cell::new(None) };
}

thread_local! {
    /// The video modes of the monitor, as `GameOptions::fullscreen_resolution` writes them.
    static VIDEO_MODES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn set_video_modes(modes: Vec<String>) {
    VIDEO_MODES.with(|cell| *cell.borrow_mut() = modes);
}

/// The names the game gives the monitor's modes `(width, height, millihertz, bits)`,
/// smallest first and each once.
pub fn video_mode_names(modes: impl IntoIterator<Item = (u32, u32, u32, u16)>) -> Vec<String> {
    let mut modes: Vec<_> = modes
        .into_iter()
        .map(|(width, height, millihertz, bits)| (width, height, (millihertz + 500) / 1000, bits))
        .collect();
    modes.sort_unstable();
    modes.dedup();
    modes
        .into_iter()
        .map(|(width, height, hz, bits)| format!("{width}x{height}@{hz}:{bits}"))
        .collect()
}

fn mode_parts(mode: &str) -> Option<[&str; 4]> {
    let (size, rest) = mode.split_once('@')?;
    let (width, height) = size.split_once('x')?;
    let (hz, bits) = rest.split_once(':')?;
    Some([width, height, hz, bits])
}

thread_local! {
    /// The enabled buttons of the last drawn frame: what a left click sounds on.
    static BUTTONS: std::cell::RefCell<Vec<Rect>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Forgets the buttons of the last frame; the game calls it before it draws one.
pub fn begin_buttons() {
    BUTTONS.with(|buttons| buttons.borrow_mut().clear());
}

/// Whether an enabled button was drawn under `point`.
pub fn button_at(point: (f32, f32)) -> bool {
    BUTTONS.with(|buttons| buttons.borrow().iter().any(|rect| rect.contains(point)))
}

fn note_button(rect: Rect, enabled: bool) {
    if enabled {
        BUTTONS.with(|buttons| buttons.borrow_mut().push(rect));
    }
}

/// Atlas places of the widget sprites of the jar.
#[derive(Debug, Clone, Copy)]
pub struct ButtonSprites {
    /// `widget/button`, `button_highlighted`, `button_disabled`.
    pub button: [[f32; 4]; 3],
    /// `widget/slider`, `slider_highlighted`.
    pub slider: [[f32; 4]; 2],
    /// `widget/slider_handle`, `slider_handle_highlighted`.
    pub handle: [[f32; 4]; 2],
    /// `dialog/warning_button`, `warning_button_highlighted`.
    pub warning: Option<[[f32; 4]; 2]>,
    /// `widget/unlocked_button`, `unlocked_button_highlighted`: the difficulty lock.
    pub unlocked: Option<[[f32; 4]; 2]>,
    /// `widget/checkbox`, `checkbox_highlighted`, `checkbox_selected`,
    /// `checkbox_selected_highlighted`.
    pub checkbox: Option<[[f32; 4]; 4]>,
    /// The Statistics screen's `statistics/header`, `block_mined`, `item_broken`, `item_crafted`,
    /// `item_used`, `item_picked_up`, `item_dropped` and the item frame `container/slot`.
    pub stats: Option<[[f32; 4]; 8]>,
}

/// The Statistics sprites, when the jar has them.
pub fn stat_sprites() -> Option<[[f32; 4]; 8]> {
    BUTTON_SPRITES
        .with(std::cell::Cell::get)
        .and_then(|sprites| sprites.stats)
}

/// Tells the menu drawing where the real widget sprites are.
pub fn set_button_sprites(sprites: Option<ButtonSprites>) {
    BUTTON_SPRITES.with(|cell| cell.set(sprites));
}

/// The 17 square check box of the jar, when the sprites are known.
pub fn checkbox_sprite(checked: bool, hover: bool) -> Option<[f32; 4]> {
    BUTTON_SPRITES
        .with(std::cell::Cell::get)
        .and_then(|sprites| sprites.checkbox)
        .map(|four| four[usize::from(checked) * 2 + usize::from(hover)])
}

/// The 20 square yellow warning button of the jar (`dialog/warning_button`), when the sprites are known.
pub fn warning_button_sprite(hover: bool) -> Option<[f32; 4]> {
    BUTTON_SPRITES
        .with(std::cell::Cell::get)
        .and_then(|sprites| sprites.warning)
        .map(|pair| pair[usize::from(hover)])
}

fn sprites_for(rect: Rect) -> Option<ButtonSprites> {
    BUTTON_SPRITES
        .with(std::cell::Cell::get)
        .filter(|_| (rect.h - BUTTON_H).abs() < 0.5)
}

fn button_sprites(rect: Rect) -> Option<[[f32; 4]; 3]> {
    sprites_for(rect).map(|sprites| sprites.button)
}

/// A slider of the real client: the dark track and the 8 wide handle at `t` (0 to 1).
/// The pointer over a slider lights only its handle; the track lights while it is held (real
/// frame `slider_hover`).
fn draw_slider_widget(ui: &mut Ui, rect: Rect, t: f32, lit: bool, held: bool) -> bool {
    let Some(sprites) = sprites_for(rect) else {
        return false;
    };
    let track = sprites.slider[usize::from(held)];
    crate::v774_containers::draw_button(ui, track, rect.x, rect.y, rect.w);
    let [u, v, _, _] = sprites.handle[usize::from(lit)];
    ui.sprite(
        rect.x + (t * (rect.w - KNOB_W)).floor(),
        rect.y,
        KNOB_W,
        BUTTON_H,
        [u, v, KNOB_W, BUTTON_H],
        rgb(WHITE),
    );
    true
}

/// A slider with its label, for screens outside the options.
pub(crate) fn draw_slider(ui: &mut Ui, rect: Rect, t: f32, lit: bool, label: &str) {
    if !draw_slider_widget(ui, rect, t, lit, false) {
        draw_frame(ui, rect, false, true);
        let knob = Rect::new(rect.x + t * (rect.w - KNOB_W), rect.y, KNOB_W, rect.h);
        draw_frame(ui, knob, lit, true);
    }
    draw_label(ui, rect, label, lit, true, WHITE);
}

pub fn draw_frame(ui: &mut Ui, rect: Rect, hover: bool, enabled: bool) {
    if let Some(sprites) = button_sprites(rect) {
        let src = sprites[if !enabled {
            2
        } else if hover {
            1
        } else {
            0
        }];
        crate::v774_containers::draw_button(ui, src, rect.x, rect.y, rect.w);
        return;
    }
    ui.stroke(
        rect.x - 1.0,
        rect.y - 1.0,
        rect.w + 2.0,
        rect.h + 2.0,
        rgba(0, 0.5),
        0.0,
        1.0,
    );
    let fill = match (enabled, hover) {
        (false, _) => rgba(0x2a2a2a, 0.6),
        (true, false) => rgba(0x3a3a3a, 0.8),
        (true, true) => rgba(0x4a4a4a, 0.9),
    };
    ui.rect(rect.x, rect.y, rect.w, rect.h, fill, 0.0);
}

/// Where a label too wide for its button stands: it swings between its two ends, resting at each,
/// and stands on whole pixels, cut and not rounded. Measured on the real client for labels that
/// overflow by 6, 36 and 101 px (run 51050970892, 240 timed frames): one swing takes half the
/// overflow in seconds, at least 3 s. The curve is three odd cosines fitted to those frames.
fn label_offset(seconds: f32, overflow: f32) -> f32 {
    let period = (overflow * 0.5).max(3.0);
    let turn = std::f32::consts::TAU * seconds / period;
    let along = 0.5 - 0.566 * turn.cos() + 0.069 * (3.0 * turn).cos() - 0.003 * (5.0 * turn).cos();
    (overflow * along).clamp(0.0, overflow).floor()
}

pub fn draw_label(ui: &mut Ui, rect: Rect, label: &str, hover: bool, enabled: bool, color: u32) {
    let width = ui.text_width(label, TEXT_SIZE, Weight::Regular);
    // Whole pixels like the real widget: half the width minus half the text, each rounded down.
    let room = rect.w - 2.0 * LABEL_MARGIN;
    let scrolled = (width > room).then(|| {
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);
        let offset = label_offset(START.elapsed().as_secs_f32(), width - room);
        let clip = ui.narrow_clip((rect.x + LABEL_MARGIN, rect.y, room, rect.h));
        (rect.x + LABEL_MARGIN - offset, clip)
    });
    let x = scrolled.map_or(
        rect.x + (rect.w / 2.0).floor() - (width / 2.0).floor(),
        |(x, _)| x,
    );
    let y = rect.y + ((rect.h - ui.line_height(TEXT_SIZE)) / 2.0).floor();
    if button_sprites(rect).is_some() {
        // Real buttons: white text with a shadow, grey when disabled; hover changes the sprite.
        let color = match (enabled, color) {
            (false, _) => DISABLED,
            (true, TEXT) => WHITE,
            (true, other) => other,
        };
        let shadow = (color & 0xfcfcfc) >> 2;
        ui.text(
            x + 1.0,
            y + 1.0,
            label,
            TEXT_SIZE,
            Weight::Regular,
            rgb(shadow),
        );
        ui.text(x, y, label, TEXT_SIZE, Weight::Regular, rgb(color));
    } else {
        let color = match (enabled, hover) {
            (false, _) => DISABLED,
            (true, true) if color == TEXT => HOVER,
            _ => color,
        };
        ui.text(x, y, label, TEXT_SIZE, Weight::Regular, rgb(color));
    }
    if let Some((_, clip)) = scrolled {
        ui.restore_clip(clip);
    }
}

pub fn draw_button(ui: &mut Ui, rect: Rect, label: &str, enabled: bool, hover: bool, color: u32) {
    note_button(rect, enabled);
    draw_frame(ui, rect, hover, enabled);
    draw_label(ui, rect, label, hover, enabled, color);
}

/// The languages of the player's 1.21.11 assets as (locale code, shown name),
/// sorted by code; English only when the assets cannot be read.
fn available_languages() -> Vec<(String, String)> {
    let load = || -> mako_assets::Result<Vec<mako_assets::LanguageInfo>> {
        let dir = MinecraftDir::locate()?;
        let mut jar = dir.version(crate::v774_game::VERSION_ID)?;
        let index = dir.asset_index_for_version(crate::v774_game::VERSION_ID)?;
        let store = dir.asset_store(&index)?;
        mako_assets::languages(&mut jar, &store)
    };
    let infos = match load() {
        Ok(list) => list,
        Err(error) => {
            log::warn!("cannot list the 1.21.11 languages, only English is offered: {error}");
            vec![mako_assets::LanguageInfo::english()]
        }
    };
    let mut list: Vec<(String, String)> = Vec::with_capacity(infos.len());
    for info in infos {
        let code = info.code.to_ascii_lowercase();
        if list.iter().any(|(c, _)| *c == code) {
            continue;
        }
        list.push((code, info.display()));
    }
    list.sort_by(|a, b| a.0.cmp(&b.0));
    list
}

/// Whether the name or the region of "Português (Brasil)" has the lower case text. The real client
/// finds nothing by the code, the English name or "(brasil" (`1.21.11-screens-language`).
fn language_matches(shown: &str, wanted: &str) -> bool {
    let (name, region) = shown.split_once(" (").unwrap_or((shown, ""));
    let region = region.strip_suffix(')').unwrap_or(region);
    [name, region]
        .iter()
        .any(|part| part.to_lowercase().contains(wanted))
}

/// The 1.21.11 translations for a locale: English with the locale on top.
pub fn load_translations(code: &str) -> Lang {
    let code = code.to_ascii_lowercase();
    let load = || -> mako_assets::Result<Lang> {
        let dir = MinecraftDir::locate()?;
        let options = GameOptions::load(crate::wheel::options_path().as_deref());
        let packs = crate::v774_packs::full_stack(&dir, &options);
        let mut jar = dir
            .version(crate::v774_game::VERSION_ID)?
            .with_packs(packs.clone());
        let index = dir.asset_index_for_version(crate::v774_game::VERSION_ID)?;
        let store = dir.asset_store(&index)?.with_packs(packs);
        let mut lang = mako_assets::read_language_json(&mut jar, &store, "en_us")?;
        if code != "en_us" {
            match mako_assets::read_language_json(&mut jar, &store, &code) {
                Ok(overlay) => lang.extend(overlay),
                Err(error) => log::warn!("cannot load language {code}, using English: {error}"),
            }
        }
        Ok(lang)
    };
    load().unwrap_or_else(|error| {
        log::warn!("1.21.11 translations unavailable: {error}");
        Lang::new()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_button_goes_round_the_devices_and_the_default() {
        let devices = ["a".to_string(), "b".to_string()];
        assert_eq!(next_device("", &devices), "a");
        assert_eq!(next_device("a", &devices), "b");
        assert_eq!(next_device("b", &devices), "");
        assert_eq!(next_device("gone", &devices), "");
        assert_eq!(next_device("", &[]), "");
    }

    const SIZE: (f32, f32) = (427.0, 240.0);

    fn screen(page: Page) -> OptionsScreen {
        let mut screen = OptionsScreen {
            page,
            ..OptionsScreen::default()
        };
        if page == Page::KeyBinds {
            screen.binds = bind_rows(&screen.lang);
        }
        screen
    }

    fn rect_of(screen: &OptionsScreen, wanted: Item) -> Rect {
        let x = (SIZE.0 / 2.0).floor();
        for (index, row) in screen.page.rows().iter().enumerate() {
            for which in 0..2 {
                if let Some((item, rect)) = column(screen.page, *row, which, x, screen.row_y(index))
                    && item == wanted
                {
                    return rect;
                }
            }
        }
        panic!("{wanted:?} is not on {:?}", screen.page);
    }

    #[test]
    fn fullscreen_resolution_slides_from_current_through_the_monitor_modes() {
        set_video_modes(video_mode_names([
            (1920, 1080, 59_940, 24),
            (1280, 720, 60_000, 24),
            (1920, 1080, 60_000, 24),
        ]));
        let opt = Opt::FullscreenResolution;
        let mut options = GameOptions::default();
        assert_eq!(opt.slider(&options), Some(0.0));
        opt.set_slider(&mut options, 1.0);
        assert_eq!(
            options.fullscreen_resolution.as_deref(),
            Some("1920x1080@60:24")
        );
        assert_eq!(opt.slider(&options), Some(1.0));
        opt.set_slider(&mut options, 0.0);
        assert_eq!(options.fullscreen_resolution, None);
        set_video_modes(Vec::new());
        assert_eq!(opt.slider(&options), Some(0.0));
    }

    #[test]
    fn only_enabled_buttons_of_the_last_frame_click() {
        let rect = Rect::new(10.0, 10.0, 100.0, 20.0);
        begin_buttons();
        note_button(rect, false);
        assert!(!button_at((20.0, 20.0)));
        note_button(rect, true);
        assert!(button_at((20.0, 20.0)));
        assert!(!button_at((200.0, 20.0)));
        begin_buttons();
        assert!(!button_at((20.0, 20.0)));
    }

    #[test]
    fn key_bind_buttons_sit_where_the_real_list_puts_them() {
        let (key, reset) = bind_rects(213.0, 50.0);
        assert_eq!((key.x, key.w), (251.0, 75.0));
        assert_eq!((reset.x, reset.w), (331.0, 50.0));
        assert_eq!(screen(Page::KeyBinds).row_height(), BIND_ROW);
    }

    /// The three buttons of Credits and Attribution: Credits opens the roll (Esc leads back here),
    /// Attribution and Licenses ask the real client's links (measured: oracle run 50607491669).
    #[test]
    fn the_credits_page_buttons_open_the_roll_and_the_two_links() {
        let mut options = GameOptions::default();
        let press = |screen: &mut OptionsScreen, options: &mut GameOptions, which: usize| {
            let (_, button) = column(
                Page::Credits,
                CREDITS[which],
                0,
                (SIZE.0 / 2.0).floor(),
                screen.row_y(which),
            )
            .unwrap();
            screen.press(
                MouseButton::Left,
                (button.x + 5.0, button.y + 5.0),
                SIZE,
                options,
            )
        };
        let mut screen = screen(Page::Credits);
        assert_eq!(
            press(&mut screen, &mut options, 1),
            Outcome::OpenUrl("https://aka.ms/MinecraftJavaAttribution")
        );
        assert_eq!(
            press(&mut screen, &mut options, 2),
            Outcome::OpenUrl("https://aka.ms/MinecraftJavaLicenses")
        );
        assert_eq!(press(&mut screen, &mut options, 0), Outcome::None);
        assert!(screen.rolling());
        assert_eq!(
            screen.key(KeyCode::Escape, Mods::default(), &mut options),
            Outcome::Saved
        );
        assert_eq!(screen.page, Page::Credits);
    }

    #[test]
    fn joined_to_a_server_online_replaces_difficulty() {
        let mut screen = screen(Page::Options);
        let rect = Rect::new(217.0, 29.0, 130.0, BUTTON_H);
        let (item, shown) = screen.shown(Item::Difficulty, rect).unwrap();
        assert_eq!(item, Item::Link(Page::Online));
        assert_eq!(shown.w, 150.0);
        assert!(screen.shown(Item::Link(Page::Online), rect).is_none());
        screen.set_singleplayer(true);
        assert_eq!(
            screen.shown(Item::Difficulty, rect).unwrap().0,
            Item::Difficulty
        );
    }

    #[test]
    fn the_online_button_is_left_out_in_singleplayer() {
        let mut screen = screen(Page::Options);
        let find = |screen: &OptionsScreen| {
            let x = (SIZE.0 / 2.0).floor();
            screen.page.rows().iter().enumerate().any(|(index, row)| {
                (0..2).any(|which| {
                    column(screen.page, *row, which, x, screen.row_y(index))
                        .is_some_and(|(item, _)| item == Item::Link(Page::Online))
                })
            })
        };
        assert!(find(&screen), "the row is part of the page");
        screen.set_singleplayer(true);
        assert!(screen.singleplayer);
        screen.set_difficulty(9);
        assert_eq!(screen.difficulty, 3, "a wild difficulty is clamped");
    }

    fn click(screen: &mut OptionsScreen, item: Item, options: &mut GameOptions) -> Outcome {
        // Scroll the row into view first, as a player would.
        let rect = rect_of(screen, item);
        let max = screen.max_scroll(SIZE.1);
        screen.scroll = (screen.scroll + rect.y - HEADER - screen.list_pad()).clamp(0.0, max);
        let rect = rect_of(screen, item);
        let at = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        screen.press(MouseButton::Left, at, SIZE, options)
    }

    #[test]
    fn the_difficulty_button_cycles_in_a_world_and_does_nothing_on_a_server() {
        let mut options = GameOptions::default();
        let mut screen = screen(Page::Options);
        screen.set_singleplayer(true);
        screen.set_difficulty(2);
        assert_eq!(
            click(&mut screen, Item::Difficulty, &mut options),
            Outcome::Difficulty(3)
        );
        screen.set_difficulty(3);
        assert_eq!(
            click(&mut screen, Item::Difficulty, &mut options),
            Outcome::Difficulty(0),
            "hard wraps to peaceful"
        );
    }

    fn label(opt: Opt, options: &GameOptions) -> String {
        let mut texts = Texts::default();
        write_label(opt, options, &Lang::new(), &mut texts);
        texts.out
    }

    #[test]
    fn compose_fills_vanilla_patterns() {
        let mut out = String::new();
        compose(&mut out, "%s: %s%%", &["Music", "40"]);
        assert_eq!(out, "Music: 40%");
        out.clear();
        compose(&mut out, "Button %1$s", &["4"]);
        assert_eq!(out, "Button 4");
    }

    #[test]
    fn labels_match_vanilla_texts() {
        let mut options = GameOptions::default();
        assert_eq!(label(Opt::Fov, &options), "FOV: Normal");
        assert_eq!(
            label(Opt::RenderDistance, &options),
            "Render Distance: 12 Chunks"
        );
        assert_eq!(label(Opt::MaxFps, &options), "Max Framerate: 120 fps");
        assert_eq!(label(Opt::Vsync, &options), "VSync: ON");
        assert_eq!(label(Opt::SmoothLighting, &options), "Smooth Lighting: ON");
        assert_eq!(label(Opt::Sensitivity, &options), "Sensitivity: 100%");
        assert_eq!(
            label(Opt::M(Setting::BiomeBlend), &options),
            "Biome Blend: 5x5 (Normal)"
        );
        assert_eq!(
            label(Opt::M(Setting::SimulationDistance), &options),
            "Simulation Distance: 12 Chunks"
        );
        assert_eq!(
            label(Opt::M(Setting::EntityDistance), &options),
            "Entity Distance: 100%"
        );
        assert_eq!(
            label(Opt::M(Setting::ChunkFade), &options),
            "Chunk Fade: 0.75 second(s)"
        );
        assert_eq!(
            label(Opt::M(Setting::ToggleCrouch), &options),
            "Sneak: Hold"
        );
        assert_eq!(label(Opt::ChatWidth, &options), "Width: 320px");
        assert_eq!(
            label(Opt::M(Setting::VolumeMaster), &options),
            "Master Volume: 100%"
        );
        options.modern.set(Setting::VolumeMusic, 0.0);
        assert_eq!(label(Opt::M(Setting::VolumeMusic), &options), "Music: OFF");
        options.max_fps = UNLIMITED_FPS;
        assert_eq!(label(Opt::MaxFps, &options), "Max Framerate: Unlimited");
        options.render_distance = 48;
        assert_eq!(
            label(Opt::RenderDistance, &options),
            "Render Distance: 32 Chunks"
        );
        assert_eq!(
            label(Opt::M(Setting::GraphicsPreset), &options),
            "Preset: Fancy"
        );
    }

    #[test]
    fn links_open_pages_and_done_goes_back_then_exits() {
        let mut options = GameOptions::default();
        let mut screen = OptionsScreen::default();
        assert_eq!(
            click(&mut screen, Item::Link(Page::Video), &mut options),
            Outcome::None
        );
        assert_eq!(screen.page, Page::Video);
        assert_eq!(
            screen.key(KeyCode::Escape, Mods::default(), &mut options),
            Outcome::Saved
        );
        assert_eq!(screen.page, Page::Options);
        click(&mut screen, Item::Link(Page::Controls), &mut options);
        click(&mut screen, Item::Link(Page::Mouse), &mut options);
        assert_eq!(
            screen.key(KeyCode::Escape, Mods::default(), &mut options),
            Outcome::Saved
        );
        assert_eq!(screen.page, Page::Controls);
        screen.key(KeyCode::Escape, Mods::default(), &mut options);
        assert_eq!(
            screen.key(KeyCode::Escape, Mods::default(), &mut options),
            Outcome::Exit
        );
    }

    #[test]
    fn a_long_label_swings_between_its_two_ends() {
        assert_eq!(label_offset(0.0, 2.0), 0.0);
        assert_eq!(label_offset(0.7, 2.0), 0.0);
        assert_eq!(label_offset(0.8, 2.0), 1.0);
        assert_eq!(label_offset(1.4, 2.0), 1.0);
        assert_eq!(label_offset(3.4, 14.0), 13.0);
        assert_eq!(label_offset(3.0, 2.0), 0.0);
    }

    #[test]
    fn buttons_change_options_and_quality_changes_make_the_preset_custom() {
        let mut options = GameOptions::default();
        let mut screen = screen(Page::Video);
        let outcome = click(&mut screen, o(Opt::Vsync), &mut options);
        assert_eq!(outcome, Outcome::Changed);
        assert!(!options.vsync);
        click(&mut screen, o(Opt::SmoothLighting), &mut options);
        assert_eq!(options.smooth_lighting, SmoothLighting::Off);
        assert_eq!(options.modern.int(Setting::GraphicsPreset), 3);
        click(&mut screen, m(Setting::GraphicsPreset), &mut options);
        assert_eq!(options.modern.int(Setting::GraphicsPreset), 2);
    }

    /// The presses and what they set are the real client's (oracle run 51202124657, `04_press`).
    #[test]
    fn clouds_and_biome_blend_change_from_the_video_list() {
        let mut options = GameOptions::default();
        let mut screen = screen(Page::Video);
        assert_eq!(options.clouds, Clouds::Fancy);
        for expected in [Clouds::Off, Clouds::Fast, Clouds::Fancy] {
            click(&mut screen, o(Opt::Clouds), &mut options);
            assert_eq!(options.clouds, expected);
        }
        assert_eq!(options.modern.int(Setting::GraphicsPreset), 3);

        screen.scroll = 60.0;
        let rect = rect_of(&screen, m(Setting::BiomeBlend));
        for (value, x) in [4.5, 25.5, 47.5, 65.5, 80.5, 100.5, 120.5, 146.5]
            .into_iter()
            .enumerate()
        {
            let at = (rect.x + x, rect.y + 7.0);
            screen.press(MouseButton::Left, at, SIZE, &mut options);
            screen.release();
            assert_eq!(options.modern.int(Setting::BiomeBlend), value as i32, "{x}");
        }
    }

    #[test]
    fn languages_are_found_by_name_and_region() {
        let shown = "Portugu\u{ea}s (Brasil)";
        for (wanted, found) in [
            ("", true),
            ("brasil", true),
            ("portugu\u{ea}", true),
            ("(brasil", false),
            ("pt_br", false),
            ("_br", false),
        ] {
            assert_eq!(language_matches(shown, wanted), found, "{wanted}");
        }
    }

    #[test]
    fn sliders_follow_the_mouse() {
        let mut options = GameOptions::default();
        let mut screen = screen(Page::Video);
        // The row is below the first screenful.
        screen.scroll = 60.0;
        let rect = rect_of(&screen, o(Opt::RenderDistance));
        let y = rect.y + 5.0;
        screen.press(
            MouseButton::Left,
            (rect.x + rect.w - 1.0, y),
            SIZE,
            &mut options,
        );
        assert_eq!(options.render_distance, 32);
        screen.drag((rect.x, y), SIZE, &mut options);
        assert_eq!(options.render_distance, 2);
        screen.release();
        screen.drag((rect.x + rect.w, y), SIZE, &mut options);
        assert_eq!(options.render_distance, 2, "no drag after release");
    }

    #[test]
    fn a_key_used_twice_names_the_others() {
        let mut options = GameOptions::default();
        let mut screen = screen(Page::KeyBinds);
        screen.binds = bind_rows(&Lang::new());
        for row in &screen.binds {
            if let BindRow::Bind { which, key, .. } = row {
                assert_eq!(screen.shared_key(*which, &options), None, "{key}");
            }
        }
        let forward = BindRef::Shared(Action::Forward);
        forward.set(&mut options, Bind::Key(KeyCode::KeyG));
        assert_eq!(
            screen.shared_key(forward, &options).as_deref(),
            Some("This key is also used for:\nQuick Actions, Show Chunk Boundaries")
        );
        assert_eq!(
            screen
                .shared_key(BindRef::Modern(ModernBind::QuickActions), &options)
                .as_deref(),
            Some("This key is also used for:\nWalk Forward")
        );
    }

    /// The way of `1.21.11-screens-keys2/binds` and `-keys3/language`.
    #[test]
    fn the_keyboard_walks_the_binds_and_the_languages() {
        let mut options = GameOptions::default();
        let mut screen = screen(Page::KeyBinds);
        screen.size = SIZE;
        screen.binds = bind_rows(&Lang::new());
        let press = |screen: &mut OptionsScreen, options: &mut GameOptions, code| {
            screen.key(code, Mods::default(), options);
            screen.focus
        };
        let tab = KeyCode::Tab;
        assert_eq!(
            press(&mut screen, &mut options, tab),
            Some(Spot::Heading(0))
        );
        for action in [Action::Jump, Action::Sneak, Action::Sprint] {
            let which = BindRef::Shared(action);
            assert_eq!(
                press(&mut screen, &mut options, tab),
                Some(Spot::BindKey(which))
            );
        }

        screen.open(Page::Language, &options);
        screen.languages = ["a", "b", "c"].map(|n| (n.into(), n.into())).to_vec();
        screen.selected_language = Some("a".into());
        assert_eq!(screen.focus, Some(Spot::Search));
        assert!(!screen.typed(tab, None, Mods::default()));
        assert_eq!(press(&mut screen, &mut options, tab), Some(Spot::Languages));
        for (code, language) in [
            (KeyCode::ArrowDown, "b"),
            (KeyCode::ArrowDown, "c"),
            (KeyCode::ArrowUp, "b"),
        ] {
            press(&mut screen, &mut options, code);
            assert_eq!(screen.selected_language.as_deref(), Some(language));
        }
        assert!(
            !screen.typed(KeyCode::KeyA, Some("a"), Mods::default()),
            "the box has not the keyboard"
        );
        for below in [Below::FontSettings, Below::Done] {
            assert_eq!(
                press(&mut screen, &mut options, tab),
                Some(Spot::Below(below))
            );
        }
        assert_eq!(press(&mut screen, &mut options, tab), Some(Spot::Search));
    }

    #[test]
    fn key_binds_capture_keys_and_esc_unbinds() {
        let mut options = GameOptions::default();
        let mut screen = screen(Page::KeyBinds);
        screen.capture = Some(BindRef::Modern(ModernBind::SwapOffhand));
        assert_eq!(
            screen.key(KeyCode::KeyR, Mods::default(), &mut options),
            Outcome::Changed
        );
        assert_eq!(
            options.modern.bind(ModernBind::SwapOffhand),
            Bind::Key(KeyCode::KeyR)
        );
        screen.capture = Some(BindRef::Shared(Action::Jump));
        screen.key(KeyCode::Escape, Mods::default(), &mut options);
        assert_eq!(options.keys.get(Action::Jump), Bind::None);
        assert_eq!(screen.page, Page::KeyBinds, "Esc only cleared the bind");
        screen.capture = Some(BindRef::Shared(Action::Attack));
        screen.press(MouseButton::Back, (0.0, 0.0), SIZE, &mut options);
        assert_eq!(options.keys.get(Action::Attack), Bind::Mouse(3));
    }

    #[test]
    fn bind_list_has_every_category_in_vanilla_order_and_no_stream_binds() {
        let rows = bind_rows(&Lang::new());
        let headers: Vec<BindCategory> = rows
            .iter()
            .filter_map(|row| match row {
                BindRow::Header(category) => Some(*category),
                BindRow::Bind { .. } => None,
            })
            .collect();
        assert_eq!(headers, BindCategory::ALL.to_vec());
        assert!(!rows.iter().any(|row| matches!(
            row,
            BindRow::Bind {
                which: BindRef::Shared(Action::StreamStartStop),
                ..
            }
        )));
    }

    #[test]
    fn scrolling_stays_inside_the_list() {
        let mut screen = screen(Page::Video);
        screen.scroll(-100.0, SIZE);
        let max = screen.max_scroll(SIZE.1);
        assert!(max > 0.0);
        assert_eq!(screen.scroll, max);
        screen.scroll(100.0, SIZE);
        assert_eq!(screen.scroll, 0.0);
        // The recorded wheel turns of 1, 1 and 2.5 notches at a sensitivity of 3.
        for turn in [1.0, 1.0, 2.5] {
            let amount = crate::v774_controls::scroll_amount(-turn, 3.0, false);
            screen.scroll(amount, SIZE);
        }
        assert_eq!(screen.scroll, (37.5 + 37.5 + 93.75_f32).min(max));
    }

    #[test]
    fn the_video_list_shows_only_settings_that_take_effect() {
        // Each of these is read by the game (`v774_game.rs`, `v774_player.rs` or the renderer
        // set-up). A setting that is only saved must stay off the list.
        let working = [
            Item::Opt(Opt::FullscreenResolution),
            Item::Opt(Opt::MaxFps),
            Item::Opt(Opt::Vsync),
            Item::Opt(Opt::GuiScale),
            Item::Opt(Opt::Fullscreen),
            Item::Opt(Opt::Gamma),
            Item::Opt(Opt::RenderDistance),
            Item::Opt(Opt::SmoothLighting),
            Item::Opt(Opt::Clouds),
            Item::Opt(Opt::Particles),
            Item::Opt(Opt::Mipmap),
            m(Setting::InactivityFpsLimit),
            m(Setting::GraphicsPreset),
            m(Setting::BiomeBlend),
            m(Setting::SimulationDistance),
            m(Setting::CutoutLeaves),
            m(Setting::WeatherRadius),
            Item::Opt(Opt::EntityShadows),
            m(Setting::EntityDistance),
            m(Setting::MenuBlur),
            m(Setting::CloudRange),
            m(Setting::AttackIndicator),
            m(Setting::Vignette),
            m(Setting::ChunkFade),
        ];
        for row in VIDEO {
            let items: Vec<Item> = match *row {
                Row::Pair(a, b) => vec![a, b],
                Row::Left(a) | Row::Wide(a) => vec![a],
                Row::Header(..) => Vec::new(),
            };
            for item in items {
                assert!(working.contains(&item), "{item:?} has no effect yet");
            }
        }
    }

    #[test]
    fn rotate_with_minecarts_is_grey_without_the_experiment() {
        let mut options = GameOptions::default();
        let mut screen = screen(Page::Accessibility);
        screen.scroll = screen.max_scroll(SIZE.1);
        let item = m(Setting::RotateWithMinecart);
        let rect = rect_of(&screen, item);
        let at = (rect.x + 5.0, rect.y + 5.0);
        assert!(matches!(
            screen.press(MouseButton::Left, at, SIZE, &mut options),
            Outcome::None
        ));
        assert!(!options.modern.on(Setting::RotateWithMinecart));
        assert_eq!(screen.focus, None);
    }

    #[test]
    fn drawing_every_page_works() {
        let options = GameOptions::default();
        let mut ui = Ui::new();
        for page in [
            Page::Options,
            Page::Online,
            Page::Skin,
            Page::Sounds,
            Page::Video,
            Page::Controls,
            Page::Mouse,
            Page::KeyBinds,
            Page::Font,
            Page::Chat,
            Page::Accessibility,
        ] {
            let mut screen = screen(page);
            ui.begin(1280, 720, 3.0);
            screen.draw(&mut ui, (10.0, 10.0), &options);
        }
    }
}
