use mako_audio::Volumes;
use mako_render::{Ui, rgb};
use winit::event::MouseButton;
use winit::keyboard::KeyCode;

use crate::font::BitmapFont;
use crate::game_options::{GameOptions, SkinPart, Slider};
use crate::keybinds::{Action, Bind, Category, sorted_actions};
use crate::options::{OptionsEvent, SoundOptions};
use crate::widgets::{self, BUTTON_H, List, Rect};

const WHITE: u32 = 0xffffff;
const TEXT: u32 = 0xe0e0e0;
const HOVER: u32 = 0xffffa0;
const RED: u32 = 0xff5555;
const YELLOW: u32 = 0xffff55;
const VIDEO_ROW: f32 = 25.0;
const KEY_LABEL_MARGIN: f32 = 4.0;
const KEY_ROW: f32 = 20.0;
const RESERVED_HINT: &str = "RSHIFT is reserved for Mako";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Main,
    Sound,
    Video,
    Controls,
    Skin,
    Chat,
    Language,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Id {
    Done,
    Sound,
    Video,
    Controls,
    ResourcePacks,
    Skin,
    Chat,
    Language,
    GuiScale,
    Vsync,
    LowLatency,
    PerfRecord,
    RenderScale,
    InactivityFps,
    Fullscreen,
    FullscreenMode,
    Invert,
    ResetKeys,
    Graphics,
    SmoothLighting,
    ViewBobbing,
    Clouds,
    Particles,
    AlternateBlocks,
    EntityShadows,
    FarDistance,
    ExactDistance,
    SkinPart(SkinPart),
    ChatVisibility,
    ChatColors,
    ChatLinks,
    ChatLinksPrompt,
    ReducedDebugInfo,
    ForceUnicodeFont,
    LanguageRow(usize),
    Bind(Action),
    ResetBind(Action),
    Slider(Slider),
    Difficulty,
    Fixed,
}

#[derive(Debug, Clone)]
struct Widget {
    rect: Rect,
    id: Id,
    label: String,
    enabled: bool,
    in_list: bool,
}

#[derive(Debug, Clone, Copy)]
enum VideoItem {
    Slider(Slider),
    GuiScale,
    Vsync,
    LowLatency,
    PerfRecord,
    RenderScale,
    InactivityFps,
    Fullscreen,
    FullscreenMode,
    Graphics,
    SmoothLighting,
    ViewBobbing,
    Clouds,
    Particles,
    AlternateBlocks,
    EntityShadows,
    FarDistance,
    ExactDistance,
    Fixed(&'static str),
}

const VIDEO: [VideoItem; 23] = [
    VideoItem::Graphics,
    VideoItem::Slider(Slider::RenderDistance),
    VideoItem::SmoothLighting,
    VideoItem::Slider(Slider::MaxFps),
    VideoItem::Fixed("3D Anaglyph: OFF"),
    VideoItem::ViewBobbing,
    VideoItem::GuiScale,
    VideoItem::Slider(Slider::Gamma),
    VideoItem::Clouds,
    VideoItem::Particles,
    VideoItem::Fullscreen,
    VideoItem::Vsync,
    VideoItem::Slider(Slider::Mipmap),
    VideoItem::AlternateBlocks,
    VideoItem::Fixed("Use VBOs: OFF"),
    VideoItem::EntityShadows,
    VideoItem::LowLatency,
    VideoItem::FarDistance,
    VideoItem::ExactDistance,
    VideoItem::FullscreenMode,
    VideoItem::InactivityFps,
    VideoItem::PerfRecord,
    VideoItem::RenderScale,
];

type Cell = (Id, &'static str);

const MAIN_ROWS: [(f32, Cell, Cell); 5] = [
    (
        48.0,
        (Id::Skin, "Skin Customization..."),
        (Id::Fixed, "Super Secret Settings..."),
    ),
    (
        72.0,
        (Id::Sound, "Music & Sounds..."),
        (Id::Fixed, "Broadcast Settings..."),
    ),
    (
        96.0,
        (Id::Video, "Video Settings..."),
        (Id::Controls, "Controls..."),
    ),
    (
        120.0,
        (Id::Language, "Language..."),
        (Id::Chat, "Chat Settings..."),
    ),
    (
        144.0,
        (Id::ResourcePacks, "Resource Packs..."),
        (Id::Fixed, "Snooper Settings..."),
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    Header(Category),
    Key(Action),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub click: bool,
    pub sound: bool,
    pub save: bool,
    pub closed: bool,
    pub resume: bool,
    pub packs: bool,
    pub settings: bool,
    pub language: bool,
    pub reload: bool,
    pub video: bool,
    pub difficulty: Option<u8>,
}

pub struct OptionsMenu {
    page: Option<Page>,
    sound: SoundOptions,
    cursor: (f32, f32),
    dragging: Option<Slider>,
    drag_start: f32,
    drag_value: f32,
    scroll: f32,
    waiting: Option<Action>,
    reserved_hint: bool,
    in_game: bool,
    difficulty: Option<u8>,
    difficulty_editable: bool,
    entries: Vec<Entry>,
    languages: Vec<(String, String)>,
    languages_loaded: bool,
}

impl Default for OptionsMenu {
    fn default() -> Self {
        Self::new()
    }
}

fn difficulty_name(difficulty: u8) -> &'static str {
    match difficulty & 3 {
        0 => "Peaceful",
        1 => "Easy",
        2 => "Normal",
        _ => "Hard",
    }
}

/// The real client lets long key names run off the left edge of narrow screens.
fn key_label_x(cx: f32, widest: f32) -> f32 {
    (cx - 34.0 - widest).max(KEY_LABEL_MARGIN)
}

fn key_entries() -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut last = None;
    for action in sorted_actions() {
        if last != Some(action.category()) {
            last = Some(action.category());
            entries.push(Entry::Header(action.category()));
        }
        entries.push(Entry::Key(action));
    }
    entries
}

fn default_languages() -> Vec<(String, String)> {
    vec![("en_US".into(), "English (US)".into())]
}

impl OptionsMenu {
    pub fn new() -> Self {
        Self {
            page: None,
            sound: SoundOptions::default(),
            cursor: (-1.0, -1.0),
            dragging: None,
            drag_start: 0.0,
            drag_value: 0.0,
            scroll: 0.0,
            waiting: None,
            reserved_hint: false,
            in_game: false,
            difficulty: None,
            difficulty_editable: false,
            entries: key_entries(),
            languages: default_languages(),
            languages_loaded: false,
        }
    }

    pub fn set_languages(&mut self, list: Vec<(String, String)>) {
        self.languages = list;
        if self.languages.is_empty() {
            self.languages = default_languages();
        }
        self.languages_loaded = true;
    }

    /// Scroll position of the list, for screenshot scenes.
    pub fn set_scroll(&mut self, scroll: f32) {
        self.scroll = scroll;
    }

    pub fn needs_languages(&self) -> bool {
        self.page == Some(Page::Language) && !self.languages_loaded
    }

    pub fn is_open(&self) -> bool {
        self.page.is_some()
    }

    pub fn waiting_for_key(&self) -> bool {
        self.page.is_some() && self.waiting.is_some()
    }

    pub fn open(&mut self, in_game: bool, difficulty: Option<u8>) {
        self.in_game = in_game;
        self.difficulty = difficulty;
        self.difficulty_editable = false;
        self.show(Page::Main);
    }

    pub fn allow_difficulty_change(&mut self) {
        self.difficulty_editable = self.in_game && self.difficulty.is_some();
    }

    pub fn show(&mut self, page: Page) {
        self.page = Some(page);
        self.dragging = None;
        self.scroll = 0.0;
        self.waiting = None;
        self.reserved_hint = false;
        if page == Page::Sound {
            self.sound.open();
        }
    }

    fn close_all(&mut self) -> Outcome {
        self.sound.close();
        self.page = None;
        self.dragging = None;
        self.waiting = None;
        Outcome {
            save: true,
            closed: true,
            resume: true,
            ..Outcome::default()
        }
    }

    fn video_list((w, h): (f32, f32)) -> List {
        List {
            top: 32.0,
            bottom: h - 32.0,
            slot: VIDEO_ROW,
            rows: VIDEO.len().div_ceil(2),
            bar_x: (w / 2.0).floor() + 156.0,
            lead: 0.0,
        }
    }

    fn controls_list(&self, (w, h): (f32, f32)) -> List {
        List {
            top: 63.0,
            bottom: h - 32.0,
            slot: KEY_ROW,
            rows: self.entries.len(),
            bar_x: (w / 2.0).floor() + 139.0,
            lead: 0.0,
        }
    }

    fn language_list(&self, (w, h): (f32, f32)) -> List {
        List {
            top: 32.0,
            bottom: h - 65.0 + 4.0,
            slot: 18.0,
            rows: self.languages.len(),
            bar_x: (w / 2.0).floor() + 124.0,
            lead: 0.0,
        }
    }

    fn list(&self, size: (f32, f32)) -> Option<List> {
        match self.page {
            Some(Page::Video) => Some(Self::video_list(size)),
            Some(Page::Controls) => Some(self.controls_list(size)),
            Some(Page::Language) => Some(self.language_list(size)),
            _ => None,
        }
    }

    fn widgets(&self, size: (f32, f32), options: &GameOptions) -> Vec<Widget> {
        let (w, h) = size;
        let cx = (w / 2.0).floor();
        let mut out = Vec::new();
        let mut add = |x: f32, y: f32, width: f32, id: Id, label: String, enabled: bool| {
            out.push(Widget {
                rect: Rect::new(x, y, width, BUTTON_H),
                id,
                label,
                enabled,
                in_list: false,
            });
        };
        match self.page {
            Some(Page::Main) => {
                let top = (h / 6.0).floor();
                add(
                    cx - 155.0,
                    top - 12.0,
                    150.0,
                    Id::Slider(Slider::Fov),
                    options.label(Slider::Fov),
                    true,
                );
                if self.in_game
                    && let Some(difficulty) = self.difficulty
                {
                    add(
                        cx + 5.0,
                        top - 12.0,
                        150.0,
                        if self.difficulty_editable {
                            Id::Difficulty
                        } else {
                            Id::Fixed
                        },
                        format!("Difficulty: {}", difficulty_name(difficulty)),
                        self.difficulty_editable,
                    );
                }
                for (row, left, right) in MAIN_ROWS {
                    let y = top + row - 6.0;
                    add(
                        cx - 155.0,
                        y,
                        150.0,
                        left.0,
                        left.1.into(),
                        left.0 != Id::Fixed,
                    );
                    add(
                        cx + 5.0,
                        y,
                        150.0,
                        right.0,
                        right.1.into(),
                        right.0 != Id::Fixed,
                    );
                }
                add(
                    cx - 100.0,
                    top + 168.0,
                    200.0,
                    Id::Done,
                    "Done".into(),
                    true,
                );
            }
            Some(Page::Video) => {
                let list = Self::video_list(size);
                for (i, item) in VIDEO.iter().enumerate() {
                    let x = cx - 155.0 + (i % 2) as f32 * 160.0;
                    let y = list.row_y(i / 2, self.scroll);
                    let (id, label, enabled) = match *item {
                        VideoItem::Slider(kind) => (Id::Slider(kind), options.label(kind), true),
                        VideoItem::GuiScale => (Id::GuiScale, options.gui_scale_label(), true),
                        VideoItem::Vsync => (Id::Vsync, options.vsync_label(), true),
                        VideoItem::LowLatency => {
                            (Id::LowLatency, options.low_latency_label(), true)
                        }
                        VideoItem::PerfRecord => {
                            (Id::PerfRecord, options.perf_record_label(), true)
                        }
                        VideoItem::RenderScale => {
                            (Id::RenderScale, options.render_scale_label(), true)
                        }
                        VideoItem::InactivityFps => {
                            (Id::InactivityFps, options.inactivity_fps_label(), true)
                        }
                        VideoItem::Fullscreen => (Id::Fullscreen, options.fullscreen_label(), true),
                        VideoItem::FullscreenMode => {
                            (Id::FullscreenMode, options.fullscreen_mode_label(), true)
                        }
                        VideoItem::Graphics => (Id::Graphics, options.graphics_label(), true),
                        VideoItem::SmoothLighting => {
                            (Id::SmoothLighting, options.smooth_lighting_label(), true)
                        }
                        VideoItem::ViewBobbing => {
                            (Id::ViewBobbing, options.view_bobbing_label(), true)
                        }
                        VideoItem::Clouds => (Id::Clouds, options.clouds_label(), true),
                        VideoItem::Particles => (Id::Particles, options.particles_label(), true),
                        VideoItem::AlternateBlocks => {
                            (Id::AlternateBlocks, options.alternate_blocks_label(), true)
                        }
                        VideoItem::EntityShadows => {
                            (Id::EntityShadows, options.entity_shadows_label(), true)
                        }
                        VideoItem::FarDistance => {
                            (Id::FarDistance, options.far_distance_label(), true)
                        }
                        VideoItem::ExactDistance => {
                            (Id::ExactDistance, options.exact_distance_label(), true)
                        }
                        VideoItem::Fixed(text) => (Id::Fixed, text.to_string(), false),
                    };
                    add(x, y, 150.0, id, label, enabled);
                }
                for widget in &mut out {
                    widget.in_list = true;
                }
                out.push(Widget {
                    rect: Rect::new(cx - 100.0, h - 27.0, 200.0, BUTTON_H),
                    id: Id::Done,
                    label: "Done".into(),
                    enabled: true,
                    in_list: false,
                });
            }
            Some(Page::Controls) => {
                let list = self.controls_list(size);
                let x = cx - 124.0;
                for (row, entry) in self.entries.iter().enumerate() {
                    let Entry::Key(action) = *entry else {
                        continue;
                    };
                    let y = list.row_y(row, self.scroll);
                    add(
                        x + 105.0,
                        y,
                        75.0,
                        Id::Bind(action),
                        options.keys.get(action).name(),
                        true,
                    );
                    add(
                        x + 190.0,
                        y,
                        50.0,
                        Id::ResetBind(action),
                        "Reset".into(),
                        !options.keys.is_default(action),
                    );
                }
                for widget in &mut out {
                    widget.in_list = true;
                }
                let mut add = |x: f32, y: f32, id: Id, label: String, enabled: bool| {
                    out.push(Widget {
                        rect: Rect::new(x, y, 150.0, BUTTON_H),
                        id,
                        label,
                        enabled,
                        in_list: false,
                    });
                };
                add(cx - 155.0, 18.0, Id::Invert, options.invert_label(), true);
                add(
                    cx + 5.0,
                    18.0,
                    Id::Slider(Slider::Sensitivity),
                    options.label(Slider::Sensitivity),
                    true,
                );
                add(
                    cx - 155.0,
                    42.0,
                    Id::Fixed,
                    "Touchscreen Mode: OFF".into(),
                    false,
                );
                add(cx - 155.0, h - 29.0, Id::Done, "Done".into(), true);
                add(
                    cx + 5.0,
                    h - 29.0,
                    Id::ResetKeys,
                    "Reset Keys".into(),
                    !options.keys.all_default(),
                );
            }
            Some(Page::Skin) => {
                let top = (h / 6.0).floor();
                for (i, part) in SkinPart::ALL.iter().enumerate() {
                    let x = cx - 155.0 + (i % 2) as f32 * 160.0;
                    let y = top + 24.0 * (i / 2) as f32;
                    add(
                        x,
                        y,
                        150.0,
                        Id::SkinPart(*part),
                        options.skin_part_label(*part),
                        true,
                    );
                }
                let rows = SkinPart::ALL.len().div_ceil(2);
                add(
                    cx - 100.0,
                    top + 24.0 * rows as f32,
                    200.0,
                    Id::Done,
                    "Done".into(),
                    true,
                );
            }
            Some(Page::Chat) => {
                let top = (h / 6.0).floor();
                let items = [
                    (Id::ChatVisibility, options.chat_visibility_label()),
                    (Id::ChatColors, options.chat_colors_label()),
                    (Id::ChatLinks, options.chat_links_label()),
                    (
                        Id::Slider(Slider::ChatOpacity),
                        options.label(Slider::ChatOpacity),
                    ),
                    (Id::ChatLinksPrompt, options.chat_links_prompt_label()),
                    (
                        Id::Slider(Slider::ChatScale),
                        options.label(Slider::ChatScale),
                    ),
                    (
                        Id::Slider(Slider::ChatHeightFocused),
                        options.label(Slider::ChatHeightFocused),
                    ),
                    (
                        Id::Slider(Slider::ChatHeightUnfocused),
                        options.label(Slider::ChatHeightUnfocused),
                    ),
                    (
                        Id::Slider(Slider::ChatWidth),
                        options.label(Slider::ChatWidth),
                    ),
                    (Id::ReducedDebugInfo, options.reduced_debug_info_label()),
                ];
                for (i, (id, label)) in items.into_iter().enumerate() {
                    let x = cx - 155.0 + (i % 2) as f32 * 160.0;
                    let y = top + 24.0 * (i / 2) as f32;
                    add(x, y, 150.0, id, label, true);
                }
                add(
                    cx - 100.0,
                    top + 120.0,
                    200.0,
                    Id::Done,
                    "Done".into(),
                    true,
                );
            }
            Some(Page::Language) => {
                let list = self.language_list(size);
                for (i, (_, display)) in self.languages.iter().enumerate() {
                    add(
                        0.0,
                        list.row_y(i, self.scroll),
                        w,
                        Id::LanguageRow(i),
                        display.clone(),
                        true,
                    );
                }
                for widget in &mut out {
                    widget.in_list = true;
                }
                out.push(Widget {
                    rect: Rect::new(cx - 155.0, h - 38.0, 150.0, BUTTON_H),
                    id: Id::ForceUnicodeFont,
                    label: options.force_unicode_font_label(),
                    enabled: true,
                    in_list: false,
                });
                out.push(Widget {
                    rect: Rect::new(cx + 5.0, h - 38.0, 150.0, BUTTON_H),
                    id: Id::Done,
                    label: "Done".into(),
                    enabled: true,
                    in_list: false,
                });
            }
            _ => {}
        }
        out
    }

    fn hit(&self, size: (f32, f32), options: &GameOptions) -> Option<Widget> {
        let list = self.list(size);
        self.widgets(size, options).into_iter().find(|w| {
            w.enabled
                && w.rect.contains(self.cursor)
                && (!w.in_list || list.is_some_and(|l| l.holds(self.cursor.1)))
        })
    }

    fn drag_to(&mut self, size: (f32, f32), options: &mut GameOptions) -> Outcome {
        let Some(kind) = self.dragging else {
            return Outcome::default();
        };
        let Some(widget) = self
            .widgets(size, options)
            .into_iter()
            .find(|w| w.id == Id::Slider(kind))
        else {
            return Outcome::default();
        };
        let t = widgets::slider_value(widget.rect, self.cursor.0);
        let before = options.get(kind);
        options.set(kind, kind.denormalize(t));
        self.drag_value = options.get(kind);
        Outcome {
            video: self.drag_value != before
                && matches!(
                    kind,
                    Slider::RenderDistance | Slider::MaxFps | Slider::Gamma | Slider::Mipmap
                ),
            ..Outcome::default()
        }
    }

    pub fn set_cursor(
        &mut self,
        x: f32,
        y: f32,
        size: (f32, f32),
        options: &mut GameOptions,
        volumes: &Volumes,
    ) -> Outcome {
        self.cursor = (x, y);
        if self.page == Some(Page::Sound) {
            return Outcome {
                sound: self.sound.set_cursor(x, y, size, volumes),
                ..Outcome::default()
            };
        }
        self.drag_to(size, options)
    }

    pub fn press(
        &mut self,
        button: MouseButton,
        size: (f32, f32),
        options: &mut GameOptions,
        volumes: &Volumes,
    ) -> Outcome {
        match self.page {
            None => return Outcome::default(),
            Some(Page::Sound) => {
                if button != MouseButton::Left {
                    return Outcome::default();
                }
                return match self.sound.press(size, volumes) {
                    OptionsEvent::None => Outcome::default(),
                    OptionsEvent::Changed => Outcome {
                        click: true,
                        sound: true,
                        ..Outcome::default()
                    },
                    OptionsEvent::Closed => {
                        self.show(Page::Main);
                        Outcome {
                            click: true,
                            sound: true,
                            ..Outcome::default()
                        }
                    }
                };
            }
            Some(Page::Controls) if self.waiting.is_some() => {
                let (Some(action), Some(bind)) = (self.waiting, Bind::mouse(button)) else {
                    return Outcome::default();
                };
                let _ = options.keys.set(action, bind);
                self.waiting = None;
                return Outcome {
                    save: true,
                    ..Outcome::default()
                };
            }
            Some(_) => {}
        }
        if button != MouseButton::Left {
            return Outcome::default();
        }
        let Some(widget) = self.hit(size, options) else {
            return Outcome::default();
        };
        let mut outcome = Outcome {
            click: true,
            ..Outcome::default()
        };
        match widget.id {
            Id::Slider(kind) => {
                self.dragging = Some(kind);
                self.drag_start = options.get(kind);
                self.drag_value = self.drag_start;
                outcome.video = self.drag_to(size, options).video;
            }
            Id::Done if self.page == Some(Page::Main) => {
                self.page = None;
                outcome.save = true;
                outcome.closed = true;
            }
            Id::Done => {
                self.show(Page::Main);
                outcome.save = true;
            }
            Id::Sound => self.show(Page::Sound),
            Id::Video => self.show(Page::Video),
            Id::Controls => self.show(Page::Controls),
            Id::ResourcePacks => outcome.packs = true,
            Id::Skin => self.show(Page::Skin),
            Id::Chat => self.show(Page::Chat),
            Id::Language => self.show(Page::Language),
            Id::GuiScale => {
                options.cycle_gui_scale();
                outcome.video = true;
            }
            Id::Vsync => {
                options.vsync = !options.vsync;
                outcome.video = true;
            }
            Id::LowLatency => {
                options.low_latency = !options.low_latency;
                outcome.video = true;
            }
            Id::RenderScale => {
                options.cycle_render_scale();
                outcome.video = true;
            }
            Id::InactivityFps => options.cycle_inactivity_fps(),
            Id::PerfRecord => options.perf_record = !options.perf_record,
            Id::Fullscreen => {
                options.fullscreen = !options.fullscreen;
                outcome.video = true;
            }
            Id::FullscreenMode => {
                options.cycle_fullscreen_mode();
                outcome.video = true;
            }
            Id::Invert => options.invert_mouse = !options.invert_mouse,
            Id::Graphics => {
                options.cycle_graphics();
                outcome.video = true;
            }
            Id::SmoothLighting => {
                options.cycle_smooth_lighting();
                outcome.video = true;
            }
            Id::ViewBobbing => {
                options.toggle_view_bobbing();
                outcome.video = true;
            }
            Id::Clouds => {
                options.cycle_clouds();
                outcome.video = true;
            }
            Id::Particles => {
                options.cycle_particles();
                outcome.video = true;
            }
            Id::AlternateBlocks => {
                options.toggle_alternate_blocks();
                outcome.video = true;
            }
            Id::EntityShadows => {
                options.toggle_entity_shadows();
                outcome.video = true;
            }
            Id::FarDistance => {
                options.cycle_far_distance();
                outcome.video = true;
            }
            Id::ExactDistance => {
                options.cycle_exact_distance();
                outcome.video = true;
            }
            Id::SkinPart(part) => {
                options.toggle_skin_part(part);
                outcome.settings = true;
            }
            Id::ChatVisibility => {
                options.cycle_chat_visibility();
                outcome.settings = true;
            }
            Id::ChatColors => {
                options.toggle_chat_colors();
                outcome.settings = true;
            }
            Id::ChatLinks => options.toggle_chat_links(),
            Id::ChatLinksPrompt => options.toggle_chat_links_prompt(),
            Id::ReducedDebugInfo => options.toggle_reduced_debug_info(),
            Id::ForceUnicodeFont => options.toggle_force_unicode_font(),
            Id::LanguageRow(i) => {
                if let Some((code, _)) = self.languages.get(i)
                    && options.lang != *code
                {
                    options.lang = code.clone();
                    outcome.settings = true;
                    outcome.language = true;
                    outcome.save = true;
                }
            }
            Id::ResetKeys => {
                options.keys.reset_all();
                outcome.save = true;
            }
            Id::Bind(action) => {
                self.waiting = Some(action);
                self.reserved_hint = false;
            }
            Id::ResetBind(action) => {
                let _ = options.keys.set(action, action.default_bind());
                outcome.save = true;
            }
            Id::Difficulty => {
                let next = self.difficulty.map_or(2, |now| (now + 1) & 3);
                self.difficulty = Some(next);
                outcome.difficulty = Some(next);
            }
            Id::Fixed => outcome.click = false,
        }
        outcome
    }

    pub fn release(&mut self) -> Outcome {
        let mut outcome = Outcome::default();
        if self.dragging == Some(Slider::Mipmap) && self.drag_value != self.drag_start {
            outcome.reload = true;
            outcome.video = true;
        }
        self.dragging = None;
        if self.page == Some(Page::Sound) && self.sound.release() == OptionsEvent::Changed {
            outcome.sound = true;
        }
        outcome
    }

    pub fn wheel(&mut self, notches: i32, size: (f32, f32)) {
        if let Some(list) = self.list(size) {
            self.scroll = list.wheel(self.scroll, notches);
        }
    }

    pub fn key(&mut self, code: KeyCode, options: &mut GameOptions) -> Outcome {
        if self.page.is_none() {
            return Outcome::default();
        }
        if let Some(action) = self.waiting {
            let bind = match code {
                KeyCode::Escape => Bind::None,
                KeyCode::ShiftRight => {
                    self.reserved_hint = true;
                    return Outcome::default();
                }
                other => match Bind::key(other) {
                    Some(bind) => bind,
                    None => return Outcome::default(),
                },
            };
            if options.keys.set(action, bind).is_err() {
                self.reserved_hint = true;
                return Outcome::default();
            }
            self.waiting = None;
            self.reserved_hint = false;
            return Outcome {
                save: true,
                ..Outcome::default()
            };
        }
        if code == KeyCode::Escape {
            return self.close_all();
        }
        Outcome::default()
    }

    pub fn draw(&self, ui: &mut Ui, font: &BitmapFont, options: &GameOptions, volumes: &Volumes) {
        let Some(page) = self.page else {
            return;
        };
        let size = ui.size();
        let cx = (size.0 / 2.0).floor();
        if page == Page::Sound {
            self.sound.draw(ui, font, volumes, self.in_game);
            return;
        }
        let items = self.widgets(size, options);
        let list = self.list(size);
        match list {
            Some(list) => list.draw_back(ui, self.scroll),
            None if self.in_game => widgets::dim(ui),
            None => widgets::background(ui),
        }
        if let Some(list) = list {
            if page == Page::Controls {
                self.draw_key_labels(ui, font, list, cx);
            }
            for widget in items.iter().filter(|w| w.in_list) {
                if widget.rect.y + widget.rect.h < list.top - 4.0 || widget.rect.y > list.bottom {
                    continue;
                }
                self.draw_widget(ui, font, widget, options);
            }
            list.draw_front(ui, self.scroll);
        }
        if page == Page::Language {
            font.draw_centered(
                ui,
                cx,
                size.1 - 56.0,
                "(Language translations may not be 100% accurate)",
                rgb(0x808080),
            );
        }
        let (title, title_y) = match page {
            Page::Main => ("Options", 15.0),
            Page::Video => ("Video Settings", 5.0),
            Page::Skin => ("Skin Customization", 20.0),
            Page::Chat => ("Chat Settings...", 20.0),
            Page::Language => ("Language...", 16.0),
            _ => ("Controls", 8.0),
        };
        font.draw_centered(ui, cx, title_y, title, rgb(WHITE));
        for widget in items.iter().filter(|w| !w.in_list) {
            self.draw_widget(ui, font, widget, options);
        }
        if page == Page::Controls && self.reserved_hint {
            font.draw_centered(ui, cx + 80.0, 48.0, RESERVED_HINT, rgb(RED));
        }
    }

    fn draw_key_labels(&self, ui: &mut Ui, font: &BitmapFont, list: List, cx: f32) {
        let label_w = self
            .entries
            .iter()
            .filter_map(|e| match e {
                Entry::Key(action) => Some(font.width(&action.label())),
                Entry::Header(_) => None,
            })
            .fold(0.0, f32::max);
        let x = key_label_x(cx, label_w);
        for (row, entry) in self.entries.iter().enumerate() {
            let y = list.row_y(row, self.scroll);
            if y + KEY_ROW < list.top - 4.0 || y > list.bottom {
                continue;
            }
            match entry {
                Entry::Header(category) => {
                    let text = category.label();
                    let w = font.width(text);
                    font.draw_flat(
                        ui,
                        cx - (w / 2.0).floor(),
                        y + KEY_ROW - 4.0 - 9.0 - 1.0,
                        text,
                        rgb(WHITE),
                    );
                }
                Entry::Key(action) => {
                    font.draw_flat(ui, x, y + 4.0, &action.label(), rgb(WHITE));
                }
            }
        }
    }

    fn draw_widget(&self, ui: &mut Ui, font: &BitmapFont, widget: &Widget, options: &GameOptions) {
        match widget.id {
            Id::Slider(kind) => widgets::slider(
                ui,
                font,
                widget.rect,
                &widget.label,
                kind.normalize(options.get(kind)),
                widget.enabled,
                self.cursor,
            ),
            Id::LanguageRow(i) => {
                let cx = (ui.size().0 / 2.0).floor();
                let selected = self
                    .languages
                    .get(i)
                    .is_some_and(|(code, _)| *code == options.lang);
                if selected {
                    let y = widget.rect.y;
                    ui.rect(cx - 110.0, y - 2.0, 220.0, 18.0, rgb(0x808080), 0.0);
                    ui.rect(cx - 109.0, y - 1.0, 218.0, 16.0, rgb(0), 0.0);
                }
                font.draw_centered(ui, cx, widget.rect.y + 1.0, &widget.label, rgb(WHITE));
            }
            Id::Bind(action) => {
                widgets::button(ui, font, widget.rect, "", true, self.cursor);
                let name = &widget.label;
                let ty = widget.rect.y + (widget.rect.h - 8.0) / 2.0;
                let cx = widget.rect.x + (widget.rect.w / 2.0).floor();
                if self.waiting == Some(action) {
                    let total = font.width("> ") + font.width(name) + font.width(" <");
                    let mut x = (cx - total / 2.0).round();
                    x += font.draw(ui, x, ty, "> ", rgb(WHITE));
                    x += font.draw(ui, x, ty, name, rgb(YELLOW));
                    font.draw(ui, x, ty, " <", rgb(WHITE));
                } else {
                    let color = if options.keys.conflicts(action) {
                        RED
                    } else if widget.rect.contains(self.cursor) {
                        HOVER
                    } else {
                        TEXT
                    };
                    font.draw_centered(ui, cx, ty, name, rgb(color));
                }
            }
            _ => widgets::button(
                ui,
                font,
                widget.rect,
                &widget.label,
                widget.enabled,
                self.cursor,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_options::{ChatVisibility, Clouds, Particles, SmoothLighting};
    use crate::limiter::InactivityFps;

    const SIZE: (f32, f32) = (427.0, 240.0);

    fn find(menu: &OptionsMenu, options: &GameOptions, id: Id) -> Rect {
        menu.widgets(SIZE, options)
            .into_iter()
            .find(|w| w.id == id)
            .map(|w| w.rect)
            .unwrap()
    }

    fn click(menu: &mut OptionsMenu, options: &mut GameOptions, id: Id) -> Outcome {
        let rect = find(menu, options, id);
        let volumes = Volumes::default();
        menu.set_cursor(rect.x + 2.0, rect.y + 2.0, SIZE, options, &volumes);
        menu.press(MouseButton::Left, SIZE, options, &volumes)
    }

    fn label(menu: &OptionsMenu, options: &GameOptions, text: &str) -> Widget {
        menu.widgets(SIZE, options)
            .into_iter()
            .find(|w| w.label == text)
            .unwrap()
    }

    #[test]
    fn main_page_matches_the_vanilla_layout() {
        let mut menu = OptionsMenu::new();
        let options = GameOptions::default();
        menu.open(false, Some(2));
        let fov = find(&menu, &options, Id::Slider(Slider::Fov));
        assert_eq!((fov.x, fov.y, fov.w), (58.0, 28.0, 150.0));
        let sound = label(&menu, &options, "Music & Sounds...");
        assert_eq!((sound.rect.x, sound.rect.y), (58.0, 106.0));
        assert!(sound.enabled);
        let controls = label(&menu, &options, "Controls...");
        assert_eq!((controls.rect.x, controls.rect.y), (218.0, 130.0));
        assert!(label(&menu, &options, "Resource Packs...").enabled);
        let done = find(&menu, &options, Id::Done);
        assert_eq!((done.x, done.y, done.w), (113.0, 208.0, 200.0));
        for enabled in ["Skin Customization...", "Language...", "Chat Settings..."] {
            assert!(label(&menu, &options, enabled).enabled, "{enabled}");
        }
        for disabled in [
            "Super Secret Settings...",
            "Broadcast Settings...",
            "Snooper Settings...",
        ] {
            assert!(!label(&menu, &options, disabled).enabled, "{disabled}");
        }
        assert!(
            menu.widgets(SIZE, &options)
                .iter()
                .all(|w| !w.label.starts_with("Difficulty"))
        );
        menu.open(true, Some(2));
        assert!(!label(&menu, &options, "Difficulty: Normal").enabled);
    }

    #[test]
    fn the_singleplayer_difficulty_button_cycles_through_all_four() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        menu.open(true, Some(2));
        menu.allow_difficulty_change();
        assert!(label(&menu, &options, "Difficulty: Normal").enabled);
        let mut seen = Vec::new();
        for _ in 0..4 {
            seen.push(click(&mut menu, &mut options, Id::Difficulty).difficulty);
        }
        assert_eq!(seen, [Some(3), Some(0), Some(1), Some(2)]);
        assert!(label(&menu, &options, "Difficulty: Normal").enabled);
        menu.open(true, Some(2));
        assert!(!label(&menu, &options, "Difficulty: Normal").enabled);
        let mut away = OptionsMenu::new();
        away.open(false, Some(2));
        away.allow_difficulty_change();
        assert!(!away.difficulty_editable);
    }

    #[test]
    fn pages_open_and_done_returns_to_the_main_page() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        menu.open(true, None);
        let packs = click(&mut menu, &mut options, Id::ResourcePacks);
        assert!(packs.click && packs.packs);
        assert_eq!(menu.page, Some(Page::Main));
        for (id, page) in [
            (Id::Video, Page::Video),
            (Id::Controls, Page::Controls),
            (Id::Sound, Page::Sound),
            (Id::Skin, Page::Skin),
            (Id::Chat, Page::Chat),
            (Id::Language, Page::Language),
        ] {
            assert!(click(&mut menu, &mut options, id).click);
            assert_eq!(menu.page, Some(page));
            if page == Page::Sound {
                let (_, done) = crate::options::layout(SIZE);
                let volumes = Volumes::default();
                menu.set_cursor(done.x + 1.0, done.y + 1.0, SIZE, &mut options, &volumes);
                menu.press(MouseButton::Left, SIZE, &mut options, &volumes);
            } else {
                assert!(click(&mut menu, &mut options, Id::Done).save);
            }
            assert_eq!(menu.page, Some(Page::Main));
        }
        let outcome = click(&mut menu, &mut options, Id::Done);
        assert!(outcome.closed && outcome.save && !outcome.resume);
        assert!(!menu.is_open());
    }

    #[test]
    fn escape_closes_every_page_and_resumes() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        menu.open(true, None);
        click(&mut menu, &mut options, Id::Video);
        let outcome = menu.key(KeyCode::Escape, &mut options);
        assert!(outcome.closed && outcome.resume && outcome.save);
        assert!(!menu.is_open());
        assert_eq!(menu.key(KeyCode::Escape, &mut options), Outcome::default());
    }

    #[test]
    fn sliders_and_toggles_change_the_options() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        let volumes = Volumes::default();
        menu.open(false, None);
        let fov = find(&menu, &options, Id::Slider(Slider::Fov));
        menu.set_cursor(fov.x, fov.y + 5.0, SIZE, &mut options, &volumes);
        menu.press(MouseButton::Left, SIZE, &mut options, &volumes);
        assert_eq!(options.fov, 30.0);
        menu.set_cursor(fov.x + fov.w, fov.y + 50.0, SIZE, &mut options, &volumes);
        assert_eq!(options.fov, 110.0);
        menu.release();
        menu.set_cursor(fov.x, fov.y + 5.0, SIZE, &mut options, &volumes);
        assert_eq!(options.fov, 110.0);

        click(&mut menu, &mut options, Id::Video);
        click(&mut menu, &mut options, Id::Vsync);
        assert!(!options.vsync);
        click(&mut menu, &mut options, Id::Fullscreen);
        assert!(options.fullscreen);

        click(&mut menu, &mut options, Id::GuiScale);
        assert_eq!(options.gui_scale, 1);
        click(&mut menu, &mut options, Id::Graphics);
        assert!(!options.fancy_graphics);
        click(&mut menu, &mut options, Id::Clouds);
        assert_eq!(options.clouds, crate::game_options::Clouds::Fast);
        let fps = find(&menu, &options, Id::Slider(Slider::MaxFps));
        menu.set_cursor(
            fps.x + fps.w - 1.0,
            fps.y + 5.0,
            SIZE,
            &mut options,
            &volumes,
        );
        menu.press(MouseButton::Left, SIZE, &mut options, &volumes);
        assert_eq!(options.fps_limit(), None);
        menu.release();
        assert!(!click(&mut menu, &mut options, Id::Fixed).click);
    }

    #[test]
    fn inactivity_fps_cycles_from_the_bottom_of_the_video_list() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        menu.open(false, None);
        click(&mut menu, &mut options, Id::Video);
        menu.wheel(-7, SIZE);
        assert_eq!(
            label(&menu, &options, "Inactivity FPS: Unfocused").id,
            Id::InactivityFps
        );
        click(&mut menu, &mut options, Id::InactivityFps);
        assert_eq!(options.inactivity_fps, InactivityFps::Minimized);
        click(&mut menu, &mut options, Id::InactivityFps);
        assert_eq!(options.inactivity_fps, InactivityFps::Off);
        assert_eq!(
            label(&menu, &options, "Inactivity FPS: OFF").id,
            Id::InactivityFps
        );
        click(&mut menu, &mut options, Id::InactivityFps);
        assert_eq!(options.inactivity_fps, InactivityFps::Unfocused);
    }

    #[test]
    fn render_scale_cycles_from_the_bottom_of_the_video_list() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        menu.open(false, None);
        click(&mut menu, &mut options, Id::Video);
        menu.wheel(-20, SIZE);
        assert_eq!(
            label(&menu, &options, "Render Scale: 100%").id,
            Id::RenderScale
        );
        assert!(click(&mut menu, &mut options, Id::RenderScale).video);
        assert_eq!(options.render_scale, 50);
        assert_eq!(
            label(&menu, &options, "Render Scale: 50%").id,
            Id::RenderScale
        );
        click(&mut menu, &mut options, Id::RenderScale);
        assert_eq!(options.render_scale, 60);
    }

    #[test]
    fn video_list_scrolls_and_hidden_rows_do_not_click() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        menu.open(false, None);
        click(&mut menu, &mut options, Id::Video);
        let list = OptionsMenu::video_list(SIZE);
        assert_eq!(list.max_scroll(), 128.0);
        let before = find(&menu, &options, Id::Vsync);
        menu.wheel(-1, SIZE);
        assert_eq!(menu.scroll, 12.0);
        menu.wheel(-20, SIZE);
        assert_eq!(menu.scroll, 128.0);
        let after = find(&menu, &options, Id::Vsync);
        assert_eq!(before.y - after.y, 128.0);
        let hidden = find(&menu, &options, Id::Slider(Slider::RenderDistance));
        assert!(hidden.y + hidden.h < list.top);
        let volumes = Volumes::default();
        menu.set_cursor(hidden.x + 2.0, hidden.y + 2.0, SIZE, &mut options, &volumes);
        assert_eq!(
            menu.press(MouseButton::Left, SIZE, &mut options, &volumes),
            Outcome::default()
        );
        assert_eq!(options.render_distance, 12);
        menu.wheel(20, SIZE);
        assert_eq!(menu.scroll, 0.0);
        let below = find(&menu, &options, Id::LowLatency);
        assert!(below.y > list.bottom);
    }

    #[test]
    fn binding_keys_and_mouse_buttons() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        let volumes = Volumes::default();
        menu.open(true, None);
        click(&mut menu, &mut options, Id::Controls);
        assert!(!find_widget(&menu, &options, Id::ResetKeys).enabled);
        click(&mut menu, &mut options, Id::Bind(Action::Attack));
        assert_eq!(menu.waiting, Some(Action::Attack));
        assert_eq!(
            menu.key(KeyCode::KeyW, &mut options),
            Outcome {
                save: true,
                ..Outcome::default()
            }
        );
        assert_eq!(options.keys.get(Action::Attack), Bind::Key(KeyCode::KeyW));
        assert!(options.keys.conflicts(Action::Forward));
        assert!(find_widget(&menu, &options, Id::ResetBind(Action::Attack)).enabled);
        assert!(find_widget(&menu, &options, Id::ResetKeys).enabled);

        click(&mut menu, &mut options, Id::Bind(Action::Use));
        menu.press(MouseButton::Middle, SIZE, &mut options, &volumes);
        assert_eq!(options.keys.get(Action::Use), Bind::Mouse(2));
        assert!(options.keys.conflicts(Action::PickBlock));

        click(&mut menu, &mut options, Id::Bind(Action::Drop));
        menu.key(KeyCode::Escape, &mut options);
        assert_eq!(options.keys.get(Action::Drop), Bind::None);
        assert!(menu.is_open());

        click(&mut menu, &mut options, Id::ResetBind(Action::Attack));
        assert!(options.keys.is_default(Action::Attack));
        click(&mut menu, &mut options, Id::ResetKeys);
        assert!(options.keys.all_default());
    }

    #[test]
    fn right_shift_is_refused_and_keeps_waiting() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        menu.open(false, None);
        click(&mut menu, &mut options, Id::Controls);
        click(&mut menu, &mut options, Id::Bind(Action::Drop));
        assert_eq!(
            menu.key(KeyCode::ShiftRight, &mut options),
            Outcome::default()
        );
        assert!(menu.reserved_hint);
        assert_eq!(menu.waiting, Some(Action::Drop));
        assert_eq!(options.keys.get(Action::Drop), Bind::Key(KeyCode::KeyQ));
        menu.key(KeyCode::KeyJ, &mut options);
        assert_eq!(options.keys.get(Action::Drop), Bind::Key(KeyCode::KeyJ));
        assert!(!menu.reserved_hint);
    }

    #[test]
    fn key_names_stay_on_narrow_screens() {
        assert_eq!(key_label_x(320.0, 155.0), 131.0);
        assert_eq!(key_label_x(180.0, 155.0), KEY_LABEL_MARGIN);
    }

    #[test]
    fn controls_list_starts_with_gameplay_and_scrolls_to_the_end() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        menu.open(false, None);
        click(&mut menu, &mut options, Id::Controls);
        assert_eq!(menu.entries[0], Entry::Header(Category::Gameplay));
        assert_eq!(menu.entries[1], Entry::Key(Action::Attack));
        assert_eq!(menu.entries.len(), 39);
        let attack = find(&menu, &options, Id::Bind(Action::Attack));
        assert_eq!((attack.x, attack.y, attack.w), (194.0, 87.0, 75.0));
        let list = menu.controls_list(SIZE);
        menu.wheel(-100, SIZE);
        assert_eq!(menu.scroll, list.max_scroll());
        let last = find(&menu, &options, Id::Bind(Action::StreamStartStop));
        assert!(last.y + last.h <= list.bottom);
    }

    fn find_widget(menu: &OptionsMenu, options: &GameOptions, id: Id) -> Widget {
        menu.widgets(SIZE, options)
            .into_iter()
            .find(|w| w.id == id)
            .unwrap()
    }

    #[test]
    fn skin_page_toggles_parts_and_matches_the_layout() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        menu.open(false, None);
        assert!(click(&mut menu, &mut options, Id::Skin).click);
        assert_eq!(menu.page, Some(Page::Skin));
        let cape = find(&menu, &options, Id::SkinPart(SkinPart::Cape));
        assert_eq!((cape.x, cape.y, cape.w), (58.0, 40.0, 150.0));
        let hat = find(&menu, &options, Id::SkinPart(SkinPart::Hat));
        assert_eq!((hat.x, hat.y), (58.0, 112.0));
        let done = find(&menu, &options, Id::Done);
        assert_eq!((done.x, done.y, done.w), (113.0, 136.0, 200.0));
        let outcome = click(&mut menu, &mut options, Id::SkinPart(SkinPart::Cape));
        assert!(outcome.click && outcome.settings && !outcome.video);
        assert!(!options.skin_part_enabled(SkinPart::Cape));
        assert_eq!(
            find_widget(&menu, &options, Id::SkinPart(SkinPart::Cape)).label,
            "Cape: OFF"
        );
        click(&mut menu, &mut options, Id::SkinPart(SkinPart::Cape));
        assert!(options.skin_part_enabled(SkinPart::Cape));
        assert!(click(&mut menu, &mut options, Id::Done).save);
        assert_eq!(menu.page, Some(Page::Main));
    }

    #[test]
    fn chat_page_cycles_toggles_and_drags_sliders() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        let volumes = Volumes::default();
        menu.open(false, None);
        click(&mut menu, &mut options, Id::Chat);
        assert_eq!(menu.page, Some(Page::Chat));
        let visibility = find(&menu, &options, Id::ChatVisibility);
        assert_eq!(
            (visibility.x, visibility.y, visibility.w),
            (58.0, 40.0, 150.0)
        );
        let opacity = find(&menu, &options, Id::Slider(Slider::ChatOpacity));
        assert_eq!((opacity.x, opacity.y), (218.0, 64.0));
        let done = find(&menu, &options, Id::Done);
        assert_eq!((done.x, done.y, done.w), (113.0, 160.0, 200.0));

        let outcome = click(&mut menu, &mut options, Id::ChatVisibility);
        assert!(outcome.settings && !outcome.language);
        assert_eq!(options.chat_visibility, ChatVisibility::CommandsOnly);
        assert!(click(&mut menu, &mut options, Id::ChatColors).settings);
        assert!(!options.chat_colors);
        click(&mut menu, &mut options, Id::ChatLinks);
        assert!(!options.chat_links);
        click(&mut menu, &mut options, Id::ChatLinksPrompt);
        assert!(!options.chat_links_prompt);
        click(&mut menu, &mut options, Id::ReducedDebugInfo);
        assert!(options.reduced_debug_info);

        menu.set_cursor(opacity.x, opacity.y + 5.0, SIZE, &mut options, &volumes);
        menu.press(MouseButton::Left, SIZE, &mut options, &volumes);
        assert_eq!(options.chat_opacity, 0.0);
        menu.set_cursor(
            opacity.x + opacity.w,
            opacity.y + 5.0,
            SIZE,
            &mut options,
            &volumes,
        );
        assert_eq!(options.chat_opacity, 1.0);
        menu.release();
        assert!(click(&mut menu, &mut options, Id::Done).save);
        assert_eq!(menu.page, Some(Page::Main));
    }

    #[test]
    fn language_page_selects_and_reports_changes() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        menu.set_languages(vec![
            ("cs_CZ".into(), "Cestina (Cesko)".into()),
            ("de_DE".into(), "Deutsch (Deutschland)".into()),
            ("en_US".into(), "English (US)".into()),
        ]);
        menu.open(false, None);
        click(&mut menu, &mut options, Id::Language);
        assert_eq!(menu.page, Some(Page::Language));
        let list = menu.language_list(SIZE);
        assert_eq!((list.top, list.bottom, list.slot), (32.0, 179.0, 18.0));
        let row = find(&menu, &options, Id::LanguageRow(0));
        assert_eq!((row.x, row.y, row.w), (0.0, 36.0, 427.0));
        let unicode = find(&menu, &options, Id::ForceUnicodeFont);
        assert_eq!((unicode.x, unicode.y, unicode.w), (58.0, 202.0, 150.0));
        let done = find(&menu, &options, Id::Done);
        assert_eq!((done.x, done.y, done.w), (218.0, 202.0, 150.0));

        let outcome = click(&mut menu, &mut options, Id::LanguageRow(0));
        assert!(outcome.click && outcome.settings && outcome.language && outcome.save);
        assert_eq!(options.lang, "cs_CZ");
        let again = click(&mut menu, &mut options, Id::LanguageRow(0));
        assert!(again.click && !again.language && !again.settings && !again.save);
        click(&mut menu, &mut options, Id::ForceUnicodeFont);
        assert!(options.force_unicode_font);
        assert!(click(&mut menu, &mut options, Id::Done).save);
        assert_eq!(menu.page, Some(Page::Main));
    }

    #[test]
    fn language_list_falls_back_to_english() {
        let options = GameOptions::default();
        let mut menu = OptionsMenu::new();
        menu.show(Page::Language);
        assert_eq!(
            find_widget(&menu, &options, Id::LanguageRow(0)).label,
            "English (US)"
        );
        menu.set_languages(Vec::new());
        assert_eq!(
            find_widget(&menu, &options, Id::LanguageRow(0)).label,
            "English (US)"
        );
        assert!(
            menu.widgets(SIZE, &options)
                .iter()
                .all(|w| w.id != Id::LanguageRow(1))
        );
    }

    #[test]
    fn language_list_scrolls() {
        let mut menu = OptionsMenu::new();
        menu.set_languages(
            (0..40)
                .map(|i| (format!("l{i:02}"), format!("Lang {i}")))
                .collect(),
        );
        menu.open(false, None);
        menu.show(Page::Language);
        let list = menu.language_list(SIZE);
        assert_eq!(list.max_scroll(), 577.0);
        menu.wheel(-100, SIZE);
        assert_eq!(menu.scroll, 577.0);
        menu.wheel(100, SIZE);
        assert_eq!(menu.scroll, 0.0);
    }

    #[test]
    fn video_buttons_cycle_and_toggle() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        menu.open(false, None);
        click(&mut menu, &mut options, Id::Video);
        let outcome = click(&mut menu, &mut options, Id::Graphics);
        assert!(outcome.video && !outcome.settings);
        assert!(!options.fancy_graphics);
        assert_eq!(
            find_widget(&menu, &options, Id::Graphics).label,
            "Graphics: Fast"
        );
        click(&mut menu, &mut options, Id::Graphics);
        assert!(options.fancy_graphics);
        click(&mut menu, &mut options, Id::SmoothLighting);
        assert_eq!(options.smooth_lighting, SmoothLighting::Off);
        click(&mut menu, &mut options, Id::SmoothLighting);
        assert_eq!(options.smooth_lighting, SmoothLighting::Minimum);
        click(&mut menu, &mut options, Id::SmoothLighting);
        assert_eq!(options.smooth_lighting, SmoothLighting::Maximum);
        click(&mut menu, &mut options, Id::ViewBobbing);
        assert!(!options.view_bobbing);
        click(&mut menu, &mut options, Id::Clouds);
        assert_eq!(options.clouds, Clouds::Fast);
        click(&mut menu, &mut options, Id::Clouds);
        assert_eq!(options.clouds, Clouds::Off);
        click(&mut menu, &mut options, Id::Particles);
        assert_eq!(options.particles, Particles::Decreased);
        click(&mut menu, &mut options, Id::AlternateBlocks);
        assert!(!options.alternate_blocks);
        menu.wheel(-100, SIZE);
        click(&mut menu, &mut options, Id::EntityShadows);
        assert!(!options.entity_shadows);
        assert!(!label(&menu, &options, "3D Anaglyph: OFF").enabled);
        assert!(label(&menu, &options, "Low Latency Mode: ON").enabled);
    }

    #[test]
    fn mipmap_slider_applies_on_release() {
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        let volumes = Volumes::default();
        menu.open(false, None);
        click(&mut menu, &mut options, Id::Video);
        let mipmap = find(&menu, &options, Id::Slider(Slider::Mipmap));
        assert_eq!((mipmap.x, mipmap.y), (58.0, 186.0));
        menu.set_cursor(mipmap.x, mipmap.y + 5.0, SIZE, &mut options, &volumes);
        let outcome = menu.press(MouseButton::Left, SIZE, &mut options, &volumes);
        assert_eq!(options.mipmap_levels, 0);
        assert!(outcome.video && !outcome.reload);
        menu.set_cursor(
            mipmap.x + mipmap.w / 2.0,
            mipmap.y + 5.0,
            SIZE,
            &mut options,
            &volumes,
        );
        assert_eq!(options.mipmap_levels, 2);
        let outcome = menu.release();
        assert!(outcome.reload && outcome.video);
        menu.set_cursor(
            mipmap.x + mipmap.w / 2.0,
            mipmap.y + 5.0,
            SIZE,
            &mut options,
            &volumes,
        );
        menu.press(MouseButton::Left, SIZE, &mut options, &volumes);
        assert!(!menu.release().reload);
    }

    #[test]
    fn every_page_draws() {
        let mut ui = Ui::new();
        let font = BitmapFont::from_atlas(&[]);
        let mut menu = OptionsMenu::new();
        let mut options = GameOptions::default();
        let volumes = Volumes::default();
        options
            .keys
            .set(Action::Drop, Bind::Key(KeyCode::KeyW))
            .unwrap();
        menu.set_languages(vec![
            ("en_US".into(), "English (US)".into()),
            ("cs_CZ".into(), "Cestina (Cesko)".into()),
        ]);
        ui.begin(854, 480, 2.0);
        menu.draw(&mut ui, &font, &options, &volumes);
        for in_game in [false, true] {
            menu.open(in_game, Some(1));
            for page in [
                Page::Main,
                Page::Sound,
                Page::Video,
                Page::Controls,
                Page::Skin,
                Page::Chat,
                Page::Language,
            ] {
                menu.show(page);
                menu.waiting = Some(Action::Jump);
                menu.reserved_hint = true;
                ui.begin(854, 480, 2.0);
                menu.draw(&mut ui, &font, &options, &volumes);
            }
        }
    }
}
