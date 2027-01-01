//! The Settings page: wires the Slint `SettingsState` to the launcher's preferences.
//!
//! Every control saves on its own, as in the web launcher: the change goes through the core `preferences::save`
//! (via `Launcher::change_preferences`) on a worker thread, and the page shows "Saved." or the error. Nothing here
//! runs per frame; the page is redrawn from a `Model` when it opens and after each save.

mod editor;
mod model;
mod parts;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use mako_launcher_core::preferences::{GraphicsApi, Preferences};
use mako_launcher_core::servers::{self, Saved};
use mako_launcher_core::update::Channel;
use mako_launcher_core::versions;
use slint::Model as _;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

use crate::appearance::{Appearance, Preview, ThemeEntry, Thumb};
use crate::launcher::{self, Handle};
use crate::studio_compare;
use crate::ui::{
    AppWindow, SettingsState, StudioFigure, StudioIssues, StudioLayers, StudioSlot, StudioVariants,
    ThemeCard,
};
use editor::{Draft, Slot};
use model::{Change, Model};

pub const NAME: &str = "settings";

const TONE_NONE: i32 = 0;
const TONE_SAVED: i32 = 1;
const TONE_ERROR: i32 = 2;

pub fn init(app: &AppWindow) {
    let state = app.global::<SettingsState>();
    state.set_editor_swatches(ModelRc::new(VecModel::from(
        editor::SWATCHES
            .iter()
            .map(|rgb| rgb_color(*rgb))
            .collect::<Vec<_>>(),
    )));
    state.set_editor_styles(strings(editor::STYLES.iter().map(|(label, _)| *label)));
    show_draft(app, &Draft::default(), false);
    crate::studio_compare::init(app);
}

fn slot_index(slot: Slot) -> i32 {
    Slot::ALL
        .iter()
        .position(|each| *each == slot)
        .map_or(0, index)
}

fn rgb_color(rgb: u32) -> slint::Color {
    slint::Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// What each picture slot of the Theme Studio says, in `Slot::ALL` order.
const SLOT_TEXT: [(&str, &str); 6] = [
    (
        "Background",
        "Fills the Play hero and shows behind the other pages. PNG, JPEG or WebP, up to 8 MB.",
    ),
    (
        "Figures",
        "Up to eight on the Play page. Drag them on the preview, and the corner to resize. PNG or WebP with a see-through background.",
    ),
    (
        "Logo",
        "Replaces the Mako mark in the top bar. PNG, up to 8 MB.",
    ),
    ("Top bar picture", ""),
    ("Side menu picture", ""),
    ("Play button picture", ""),
];

/// Copies the theme editor's draft into the Slint properties. Main thread only.
/// Shows the framing step with `pixels`, at zoom 1 in the middle.
fn open_frame(app: &AppWindow, pixels: slint::SharedPixelBuffer<slint::Rgba8Pixel>) {
    let state = app.global::<SettingsState>();
    state.set_frame_image(slint::Image::from_rgba8(pixels));
    state.set_frame_aspect(editor::FRAME_ASPECT);
    state.set_frame_zoom(1.0);
    state.set_frame_x(0.5);
    state.set_frame_y(0.5);
    state.set_frame_open(true);
}

/// What can happen to one placed figure in the studio.
#[derive(Clone, Debug, PartialEq)]
enum FigureChange {
    /// New centre, as fractions of the Play area.
    Move(f32, f32),
    /// New height, as a fraction of the area's height.
    Size(f32),
    Opacity(f32),
    Flip,
    /// One step towards the front (true) or the back.
    Order(bool),
    Duplicate,
    Delete,
    /// Moves the figure to this place in the list (a drag in the Layers panel).
    Reorder(usize),
    /// Gives the figure a layer name (empty clears it).
    Rename(String),
}

/// How the Layers panel's per-figure flags (hidden, locked: one bit each, bit 0 is the first figure) follow a change
/// of the list.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FlagMove {
    None,
    /// The figure at the first place went to the second.
    Move(usize, usize),
    /// A new figure at this place, shown and unlocked.
    Insert(usize),
    Remove(usize),
}

impl FlagMove {
    /// What `change` on the figure at `at` does to the flags, given the place `selected` that `change_figure` gave.
    fn of(change: &FigureChange, at: usize, selected: usize) -> Self {
        match change {
            FigureChange::Order(_) | FigureChange::Reorder(_) => Self::Move(at, selected),
            FigureChange::Duplicate => Self::Insert(selected),
            FigureChange::Delete => Self::Remove(at),
            _ => Self::None,
        }
    }

    fn apply(self, flags: i32) -> i32 {
        // Bits at and above `at` shift: out for a removal, up for an insertion.
        let remove = |flags: i32, at: usize| {
            let low = flags & ((1 << at) - 1);
            low | ((flags >> (at + 1)) << at)
        };
        let insert = |flags: i32, at: usize, bit: i32| {
            let low = flags & ((1 << at) - 1);
            low | (bit << at) | ((flags >> at) << (at + 1))
        };
        match self {
            Self::None => flags,
            Self::Move(from, to) => insert(remove(flags, from), to, (flags >> from) & 1),
            Self::Insert(at) => insert(flags, at, 0),
            Self::Remove(at) => remove(flags, at),
        }
    }
}

/// Applies `change` to the figure at `at` and returns the figure to select afterwards (the window clears the
/// selection when the list is empty). `None` when `at` is not a figure or nothing changed.
fn change_figure(
    figures: &mut Vec<editor::PlacedFigure>,
    at: i32,
    change: FigureChange,
) -> Option<usize> {
    let at = usize::try_from(at).ok().filter(|at| *at < figures.len())?;
    match change {
        FigureChange::Move(x, y) => figures[at].place(x, y),
        FigureChange::Size(height) => figures[at].resize(height),
        FigureChange::Opacity(opacity) => figures[at].opacity = opacity.clamp(0.0, 1.0),
        FigureChange::Flip => figures[at].flip = !figures[at].flip,
        FigureChange::Reorder(to) => {
            if to >= figures.len() || to == at {
                return None;
            }
            let figure = figures.remove(at);
            figures.insert(to, figure);
            return Some(to);
        }
        FigureChange::Rename(name) => {
            return figures[at].rename(&name).then_some(at);
        }
        FigureChange::Order(forward) => {
            let to = if forward {
                (at + 1 < figures.len()).then_some(at + 1)?
            } else {
                at.checked_sub(1)?
            };
            figures.swap(at, to);
            return Some(to);
        }
        FigureChange::Duplicate => {
            if figures.len() >= mako_mods::MAX_FIGURES {
                return None;
            }
            let mut copy = figures[at].clone();
            // A little to the side, so the copy shows.
            copy.place(copy.x + 0.06, copy.y);
            figures.insert(at + 1, copy);
            return Some(at + 1);
        }
        FigureChange::Delete => {
            figures.remove(at);
            return Some(at.min(figures.len().saturating_sub(1)));
        }
    }
    Some(at)
}

/// A slider's percent as a fraction; a negative percent is "Auto".
fn fraction(percent: i32) -> Option<f32> {
    (percent >= 0).then(|| percent.min(100) as f32 / 100.0)
}

/// A fraction as a slider's percent; `None` is -1, "Auto".
fn percent(value: Option<f32>) -> i32 {
    value.map_or(-1, |value| (value.clamp(0.0, 1.0) * 100.0).round() as i32)
}

/// The dim, panel, gradient, particle and sound controls of the studio.
/// The rows of a list on screen. When the list keeps its length, the rows that changed are updated where they
/// are: building a new model would rebuild every row, and a control the player is pressing or dragging would
/// vanish under the mouse, so the click or the drag is lost.
fn rows_in_place<T: Clone + PartialEq + 'static>(shown: ModelRc<T>, rows: Vec<T>) -> ModelRc<T> {
    if let Some(model) = shown.as_any().downcast_ref::<VecModel<T>>()
        && model.row_count() == rows.len()
    {
        for (at, row) in rows.into_iter().enumerate() {
            if model.row_data(at).as_ref() != Some(&row) {
                model.set_row_data(at, row);
            }
        }
        return shown;
    }
    ModelRc::new(VecModel::from(rows))
}

fn show_extras(state: &SettingsState, extras: &editor::Extras) {
    state.set_editor_dim(percent(extras.dim));
    state.set_editor_panel(percent(extras.panel_opacity));
    state.set_editor_gradient_on(extras.gradient.is_some());
    if let Some((from, to, angle)) = extras.gradient {
        state.set_editor_gradient_from(editor::hex(from).into());
        state.set_editor_gradient_to(editor::hex(to).into());
        state.set_editor_gradient_angle(angle.round() as i32);
    }
    let particles = extras.particles.as_ref();
    let kind = particles
        .and_then(|particles| {
            editor::PARTICLE_KINDS
                .iter()
                .position(|kind| *kind == particles.kind)
        })
        .unwrap_or(0);
    state.set_editor_particle_kind(index(kind));
    if let Some(particles) = particles {
        state
            .set_editor_particle_color(particles.color.map(editor::hex).unwrap_or_default().into());
        state.set_editor_particle_density(i32::from(
            particles.density.unwrap_or(editor::DEFAULT_DENSITY),
        ));
        state.set_editor_particle_speed((particles.speed.unwrap_or(1.0) * 100.0).round() as i32);
    }
    let sounds: Vec<SharedString> = editor::SoundSlot::ALL
        .into_iter()
        .map(|slot| {
            extras
                .sound(slot)
                .map_or(SharedString::new(), |sound| sound.source.as_str().into())
        })
        .collect();
    state.set_editor_sounds(rows_in_place(state.get_editor_sounds(), sounds));
}

fn show_draft(app: &AppWindow, draft: &Draft, previewing: bool) {
    let state = app.global::<SettingsState>();
    let swatch = editor::SWATCHES
        .iter()
        .position(|rgb| *rgb == draft.accent)
        .map_or(-1, index);
    state.set_editor_swatch(swatch);
    state.set_editor_hex(editor::hex(draft.accent).into());
    state.set_editor_style(index(draft.style));
    let slots: Vec<StudioSlot> = Slot::ALL
        .into_iter()
        .zip(SLOT_TEXT)
        .map(|(slot, (title, help))| StudioSlot {
            title: title.into(),
            help: help.into(),
            // The figures card always offers to add another; its list shows the ones there are.
            file: if slot == Slot::Figure {
                SharedString::new()
            } else {
                draft
                    .slot(slot)
                    .map_or("", |picture| picture.source.as_str())
                    .into()
            },
        })
        .collect();
    state.set_editor_slots(rows_in_place(state.get_editor_slots(), slots));
    let figures: Vec<StudioFigure> = draft
        .figures
        .iter()
        .map(|figure| StudioFigure {
            name: if figure.name.is_empty() {
                figure.picture.source.as_str()
            } else {
                figure.name.as_str()
            }
            .into(),
            opacity: (figure.opacity * 100.0).round() as i32,
            size: (figure.height * 100.0).round() as i32,
            flip: figure.flip,
        })
        .collect();
    let count = figures.len();
    state.set_editor_figures(rows_in_place(state.get_editor_figures(), figures));
    if usize::try_from(state.get_figure_selected()).is_ok_and(|selected| selected >= count) {
        state.set_figure_selected(index(count) - 1);
    }
    // Hidden and locked flags of figures that are gone (an undo, a reset) go with them.
    let layers = app.global::<StudioLayers>();
    let kept = (1_i32 << count) - 1;
    layers.set_hidden_figures(layers.get_hidden_figures() & kept);
    layers.set_locked_figures(layers.get_locked_figures() & kept);
    state.set_editor_contain(draft.contain);
    state.set_editor_from_file(draft.file_id.is_some());
    show_extras(&state, &draft.extras);
    parts::show(app, &draft.extras);
    state.set_editor_can_frame(draft.background_source.is_some());
    let mode = match draft.text {
        None => 0,
        Some(editor::TEXT_LIGHT) => 1,
        Some(editor::TEXT_DARK) => 2,
        Some(_) => 3,
    };
    state.set_editor_text_mode(mode);
    if let Some(text) = draft.text {
        state.set_editor_text_hex(editor::hex(text).into());
    }
    state.set_editor_previewing(previewing);
    let variants = app.global::<StudioVariants>();
    let (editing, mode) = draft.pair.as_ref().map_or((0, 0), |pair| {
        (
            if pair.dark { 2 } else { 1 },
            match pair.mode {
                mako_mods::SchemeMode::System => 0,
                mako_mods::SchemeMode::Light => 1,
                mako_mods::SchemeMode::Dark => 2,
            },
        )
    });
    variants.set_editing(editing);
    variants.set_mode(mode);
}

struct Controller {
    launcher: Handle,
    window: Weak<AppWindow>,
    /// The model on screen: the "Start in" and "Graphics API" controls send an index, this maps it back.
    shown: Mutex<Option<Model>>,
    /// Saves and refreshes go to one worker thread, so they run in the order the player made them.
    jobs: Sender<Job>,
    /// Changes sent to the worker and not finished yet.
    pending: AtomicUsize,
    appearance: Arc<Appearance>,
    /// The installed themes, listed when the page opens and after an import (listing reads the files).
    themes: Mutex<Vec<ThemeEntry>>,
    /// The theme being made in Settings -> Appearance; it shows on the window while the player edits it.
    draft: Mutex<Draft>,
    /// The studio's undo and redo.
    history: Mutex<editor::History>,
    /// The draft as it was opened, saved or discarded last.
    clean: Mutex<Draft>,
    /// Opening another theme replaced a draft with unsaved work, which only undo still holds.
    replaced: AtomicBool,
}

/// The picture on the clipboard for `slot`: a copied picture, or a copied picture file (its path in the text).
/// Reads the clipboard, which can wait on the program that copied: call off the main thread.
fn pasted(slot: Slot) -> Result<editor::Picture, String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|_| "The clipboard could not be opened.".to_string())?;
    if let Ok(image) = clipboard.get_image() {
        let (width, height) = (
            u32::try_from(image.width).map_err(|_| "That picture is too large to paste.")?,
            u32::try_from(image.height).map_err(|_| "That picture is too large to paste.")?,
        );
        return editor::pasted_picture(width, height, image.bytes.into_owned(), slot);
    }
    clipboard
        .get_text()
        .ok()
        .as_deref()
        .and_then(editor::copied_path)
        .map_or_else(
            || {
                Err(
                    "There is no picture on the clipboard. Copy a picture or a picture file first."
                        .into(),
                )
            },
            |path| editor::load_picture(&path, dirs::home_dir().as_deref(), slot),
        )
}

enum Job {
    Refresh { clear_feedback: bool },
    Change(Change),
    ImportTheme(String),
    Edit(Edit),
}

/// What the player did in the Theme Studio.
enum Edit {
    /// Opens a saved theme in the studio (`--theme` of the pop-out window).
    Load(PathBuf),
    Picture(Slot, String),
    /// Ctrl+V or Paste: the picture, or the picture file, on the clipboard.
    Paste(Slot),
    ClearPicture(Slot),
    /// How much the picture is darkened; `None` leaves it to the launcher.
    Dim(Option<f32>),
    /// How solid the panels are; `None` leaves it to the launcher.
    Panel(Option<f32>),
    Gradient(Option<(u32, u32, f32)>),
    Particles(Option<mako_mods::LauncherParticles>),
    /// A colour, size or the font of a launcher part.
    Part(editor::PartEdit),
    /// Reads the background picture for swatches and sets the accent colour from it.
    SuggestAccent,
    /// A sound from a typed or picked path.
    Sound(editor::SoundSlot, String),
    ClearSound(editor::SoundSlot),
    /// The background shows whole (true) or fills the window.
    Fit(bool),
    /// Open the framing step again for the background.
    Reframe,
    /// Crop the background to this frame; `None` keeps the whole picture.
    Frame(Option<editor::Frame>),
    /// A change to one placed figure, by its place in the list.
    Figure(i32, FigureChange),
    Text(Option<u32>),
    /// What the Light / Dark switch edits: `None` one look for both, else the light (`false`) or dark variant.
    Variant(Option<bool>),
    /// Which variant the theme shows (`None` follows the system).
    Scheme(Option<bool>),
    /// The studio opened again: show the unsaved draft, if there is one.
    Reopen,
    /// The studio closed: show the chosen theme again; the draft stays for next time.
    Close,
    Accent(u32),
    Style(usize),
    /// Back one step, or forward again (Ctrl+Z, Ctrl+Y).
    Undo,
    Redo,
    /// One section of the studio back as a new theme has it (`Draft::reset`).
    Reset(usize),
    /// Save under this name; `true` as a new theme even when the draft was opened from a saved one.
    Save(String, bool),
    Discard,
}

fn differs(draft: &Draft, clean: &Draft, name: Option<&str>) -> bool {
    draft != clean || name.is_some_and(|name| name != clean.name)
}

/// Runs the jobs one at a time, in the order they arrive, until every sender is gone.
fn work<T>(jobs: Receiver<T>, mut run: impl FnMut(T)) {
    for job in jobs {
        // One edit that panics must not end the worker: the studio would stop answering.
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(job))).is_err() {
            log::error!("A launcher job panicked; skipping it.");
        }
    }
}

/// The Theme Studio of a window, for the pop-out mode: it can open a saved theme.
#[derive(Clone)]
pub struct Studio(Arc<Controller>);

impl Studio {
    /// Opens a `.makotheme` in the studio, as a draft to edit. Its pictures are cleaned again on the way in.
    pub fn load(&self, path: PathBuf) {
        self.0.edit(Edit::Load(path));
    }
}

/// Connects the page to the launcher state. Call once, on the main thread, before the event loop starts.
pub fn attach(app: &AppWindow, launcher: Handle, appearance: Arc<Appearance>) -> Studio {
    let (jobs, queue) = mpsc::channel();
    let controller = Arc::new(Controller {
        launcher,
        window: app.as_weak(),
        shown: Mutex::new(None),
        jobs,
        pending: AtomicUsize::new(0),
        appearance,
        themes: Mutex::new(Vec::new()),
        draft: Mutex::new(Draft::default()),
        history: Mutex::new(editor::History::default()),
        clean: Mutex::new(Draft::default()),
        replaced: AtomicBool::new(false),
    });
    std::thread::spawn({
        let controller = controller.clone();
        move || work(queue, |job| controller.run(job))
    });
    controller.appearance.watch({
        let controller = Arc::downgrade(&controller);
        move |choice| {
            if let Some(controller) = controller.upgrade() {
                controller.adopt(&choice);
            }
        }
    });
    let state = app.global::<SettingsState>();
    state.on_refresh({
        let controller = controller.clone();
        move || controller.refresh()
    });
    state.on_name_submitted({
        let controller = controller.clone();
        move |name| controller.change(Change::PlayerName(name.trim().to_owned()))
    });
    state.on_checker_toggled({
        let controller = controller.clone();
        move |on| controller.change(Change::Checker(on))
    });
    state.on_start_picked({
        let controller = controller.clone();
        move |index| {
            let address = controller.shown.lock().ok().and_then(|shown| {
                let model = shown.as_ref()?;
                model
                    .start_values
                    .get(usize::try_from(index).ok()?)
                    .cloned()
            });
            if let Some(address) = address {
                controller.change(Change::StartServer(address));
            }
        }
    });
    state.on_keep_open_toggled({
        let controller = controller.clone();
        move |on| controller.change(Change::KeepOpen(on))
    });
    state.on_vsync_toggled({
        let controller = controller.clone();
        move |on| controller.change(Change::VerticalSync(on))
    });
    state.on_api_picked({
        let controller = controller.clone();
        move |index| {
            let api = controller.shown.lock().ok().and_then(|shown| {
                let model = shown.as_ref()?;
                model.api_values.get(usize::try_from(index).ok()?).copied()
            });
            if let Some(api) = api {
                controller.change(Change::GraphicsApi(api));
            }
        }
    });
    state.on_crash_reports_toggled({
        let controller = controller.clone();
        move |on| controller.change(Change::CrashReports(on))
    });
    state.on_daily_count_toggled({
        let controller = controller.clone();
        move |on| controller.change(Change::DailyCount(on))
    });
    state.on_analytics_toggled({
        let controller = controller.clone();
        move |on| controller.change(Change::Analytics(on))
    });
    state.on_turn_all_off({
        let controller = controller.clone();
        move || controller.change(Change::SendNothing)
    });
    state.on_auto_update_toggled({
        let controller = controller.clone();
        move |on| controller.change(Change::AutoUpdate(on))
    });
    state.on_channel_picked({
        let controller = controller.clone();
        move |index| {
            let channel = if index == 1 {
                Channel::Experimental
            } else {
                Channel::Stable
            };
            controller.change(Change::Channel(channel));
        }
    });
    state.on_theme_picked({
        let controller = controller.clone();
        move |index| {
            let theme = controller.shown.lock().ok().and_then(|shown| {
                let model = shown.as_ref()?;
                model
                    .theme_values
                    .get(usize::try_from(index).ok()?)
                    .cloned()
            });
            if let Some(theme) = theme {
                controller.stop_matching_game();
                // Live preview: the window changes now, the choice is saved behind it.
                controller.appearance.select(theme.as_deref());
                controller.change(Change::LauncherTheme(theme));
            }
        }
    });
    state.on_light_toggled({
        let controller = controller.clone();
        move |on| {
            controller.appearance.set_light(on);
            controller.change(Change::LightLauncher(on));
        }
    });
    state.on_match_game_toggled({
        let controller = controller.clone();
        move |on| {
            controller.appearance.set_match_game(on);
            controller.change(Change::MatchGameTheme(on));
        }
    });
    state.on_sound_volume_changed({
        let controller = controller.clone();
        move |volume| {
            let volume = u8::try_from(volume.clamp(0, 100)).unwrap_or(0);
            controller.appearance.set_sound_volume(volume);
            controller.change(Change::SoundVolume(volume));
        }
    });
    state.on_theme_import({
        let controller = controller.clone();
        move |text| controller.import_theme(text.to_string())
    });
    state.on_editor_use_slot({
        let controller = controller.clone();
        move |slot, text| {
            if let Some(slot) = Slot::from_index(slot) {
                controller.edit(Edit::Picture(slot, text.to_string()));
            }
        }
    });
    let window = app.as_weak();
    state.on_theme_browse(move || {
        crate::file_pick::pick(
            window.clone(),
            crate::file_pick::Kind::Theme,
            |app, path| {
                let state = app.global::<SettingsState>();
                state.set_theme_input(path.as_str().into());
                state.invoke_theme_import(path.into());
            },
        );
    });
    let window = app.as_weak();
    state.on_editor_browse_slot(move |slot| {
        let Some(slot) = Slot::from_index(slot) else {
            return;
        };
        let kind = match slot {
            Slot::Background => crate::file_pick::Kind::Picture,
            Slot::Figure => crate::file_pick::Kind::Figure,
            Slot::Logo => crate::file_pick::Kind::Logo,
            Slot::TopBar | Slot::Sidebar | Slot::PlayButton => crate::file_pick::Kind::Picture,
        };
        let index = slot_index(slot);
        crate::file_pick::pick(window.clone(), kind, move |app, path| {
            app.global::<SettingsState>()
                .invoke_editor_use_slot(index, path.into());
        });
    });
    state.on_editor_paste_slot({
        let controller = controller.clone();
        move |slot| {
            if let Some(slot) = Slot::from_index(slot) {
                controller.edit(Edit::Paste(slot));
            }
        }
    });
    state.on_editor_clear_slot({
        let controller = controller.clone();
        move |slot| {
            if let Some(slot) = Slot::from_index(slot) {
                controller.edit(Edit::ClearPicture(slot));
            }
        }
    });
    state.on_editor_fit({
        let controller = controller.clone();
        move |contain| controller.edit(Edit::Fit(contain))
    });
    state.on_editor_frame({
        let controller = controller.clone();
        move || controller.edit(Edit::Reframe)
    });
    state.on_editor_frame_apply({
        let controller = controller.clone();
        move |zoom, x, y| controller.edit(Edit::Frame(Some(editor::Frame { zoom, x, y })))
    });
    state.on_editor_frame_whole({
        let controller = controller.clone();
        move || controller.edit(Edit::Frame(None))
    });
    state.on_figure_moved({
        let controller = controller.clone();
        move |at, x, y| controller.edit(Edit::Figure(at, FigureChange::Move(x, y)))
    });
    state.on_figure_resized({
        let controller = controller.clone();
        move |at, height| controller.edit(Edit::Figure(at, FigureChange::Size(height)))
    });
    state.on_figure_opacity({
        let controller = controller.clone();
        move |at, percent| {
            controller.edit(Edit::Figure(
                at,
                FigureChange::Opacity(percent.clamp(0, 100) as f32 / 100.0),
            ));
        }
    });
    state.on_figure_flip({
        let controller = controller.clone();
        move |at| controller.edit(Edit::Figure(at, FigureChange::Flip))
    });
    state.on_figure_order({
        let controller = controller.clone();
        move |at, forward| controller.edit(Edit::Figure(at, FigureChange::Order(forward)))
    });
    state.on_figure_duplicate({
        let controller = controller.clone();
        move |at| controller.edit(Edit::Figure(at, FigureChange::Duplicate))
    });
    state.on_figure_reorder({
        let controller = controller.clone();
        move |at, to| {
            if let Ok(to) = usize::try_from(to) {
                controller.edit(Edit::Figure(at, FigureChange::Reorder(to)));
            }
        }
    });
    state.on_figure_rename({
        let controller = controller.clone();
        move |at, name| {
            controller.edit(Edit::Figure(at, FigureChange::Rename(name.to_string())));
        }
    });
    state.on_figure_delete({
        let controller = controller.clone();
        move |at| controller.edit(Edit::Figure(at, FigureChange::Delete))
    });
    state.on_editor_text_picked({
        let controller = controller.clone();
        move |mode| {
            let text = match mode {
                1 => Some(editor::TEXT_LIGHT),
                2 => Some(editor::TEXT_DARK),
                3 => {
                    let typed = controller.window.upgrade().and_then(|app| {
                        editor::parse_hex(&app.global::<SettingsState>().get_editor_text_hex())
                    });
                    Some(typed.unwrap_or(0xffd166))
                }
                _ => None,
            };
            controller.edit(Edit::Text(text));
        }
    });
    state.on_editor_text_hex_submitted({
        let controller = controller.clone();
        move |text| match editor::parse_hex(&text) {
            Some(rgb) => controller.edit(Edit::Text(Some(rgb))),
            None => controller.show_feedback(TONE_ERROR, "Type a colour like #ffd166."),
        }
    });
    let variants = app.global::<StudioVariants>();
    variants.on_edit({
        let controller = controller.clone();
        move |index| {
            controller.edit(Edit::Variant(match index {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            }));
        }
    });
    variants.on_mode_picked({
        let controller = controller.clone();
        move |index| {
            controller.edit(Edit::Scheme(match index {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            }));
        }
    });
    // Fix on a hard-to-read text: the colour `theme_check` worked out, or Auto (-1).
    app.global::<StudioIssues>().on_fix({
        let controller = controller.clone();
        move |target, rgb| {
            use crate::theme_check::Target;
            let Some(target) = Target::from_index(target) else {
                return;
            };
            let colour = u32::try_from(rgb).ok();
            let part = |part| Edit::Part(editor::PartEdit::Color(part, colour));
            controller.edit(match target {
                Target::Text => part(editor::PartColor::Text),
                Target::TextDim => part(editor::PartColor::TextDim),
                Target::ButtonText => part(editor::PartColor::OnAccent),
                Target::TopBar => part(editor::PartColor::TopBar),
                Target::Sidebar => part(editor::PartColor::Sidebar),
                Target::PictureText => Edit::Text(colour),
            });
        }
    });
    state.on_studio_opened({
        let controller = controller.clone();
        move || controller.edit(Edit::Reopen)
    });
    state.on_studio_unsaved({
        let controller = controller.clone();
        move |name| controller.unsaved(&name)
    });
    state.on_studio_closed({
        let controller = controller.clone();
        move || {
            // The pop-out window is only the studio: closing it ends the process.
            if controller
                .window
                .upgrade()
                .is_some_and(|app| app.get_studio_only())
            {
                let _ = slint::quit_event_loop();
                return;
            }
            controller.edit(Edit::Close)
        }
    });
    state.on_open_studio({
        let controller = controller.clone();
        move || {
            if !crate::studio_window::open(None) {
                // No second process (it could not start): the studio opens inside this window as before.
                if let Some(app) = controller.window.upgrade() {
                    let state = app.global::<SettingsState>();
                    state.set_studio_open(true);
                    state.invoke_studio_opened();
                }
            }
        }
    });
    state.on_theme_edit({
        let controller = controller.clone();
        move || {
            let Some(path) = controller.appearance.chosen_file() else {
                return;
            };
            if !crate::studio_window::open(Some(&path)) {
                controller.show_feedback(TONE_ERROR, "The Theme Studio could not be started.");
            }
        }
    });
    state.on_editor_dim_picked({
        let controller = controller.clone();
        move |percent| controller.edit(Edit::Dim(fraction(percent)))
    });
    state.on_editor_panel_picked({
        let controller = controller.clone();
        move |percent| controller.edit(Edit::Panel(fraction(percent)))
    });
    state.on_editor_gradient({
        let controller = controller.clone();
        move |on, from, to, angle| {
            if !on {
                controller.edit(Edit::Gradient(None));
                return;
            }
            match (editor::parse_hex(&from), editor::parse_hex(&to)) {
                (Some(from), Some(to)) => {
                    controller.edit(Edit::Gradient(Some((from, to, angle.clamp(0, 360) as f32))))
                }
                _ => {
                    controller.show_feedback(TONE_ERROR, "Type both gradient colours like #203a5c.")
                }
            }
        }
    });
    state.on_editor_particles({
        let controller = controller.clone();
        move |kind, color, density, speed| {
            let color = color.trim();
            let parsed = if color.is_empty() {
                None
            } else if let Some(rgb) = editor::parse_hex(color) {
                Some(rgb)
            } else {
                controller.show_feedback(
                    TONE_ERROR,
                    "Type a particle colour like #ffffff, or leave it empty.",
                );
                return;
            };
            let particles = editor::particles(
                usize::try_from(kind).unwrap_or(0),
                parsed,
                u16::try_from(density.max(0)).unwrap_or(u16::MAX),
                speed as f32 / 100.0,
            );
            controller.edit(Edit::Particles(particles));
        }
    });
    parts::connect(
        app,
        {
            let controller = controller.clone();
            move |change| controller.edit(Edit::Part(change))
        },
        {
            let controller = controller.clone();
            move |message| controller.show_feedback(TONE_ERROR, message)
        },
        {
            let controller = controller.clone();
            move || controller.edit(Edit::SuggestAccent)
        },
    );
    state.on_editor_use_sound({
        let controller = controller.clone();
        move |slot, text| {
            if let Some(slot) = editor::SoundSlot::from_index(slot) {
                controller.edit(Edit::Sound(slot, text.to_string()));
            }
        }
    });
    state.on_editor_clear_sound({
        let controller = controller.clone();
        move |slot| {
            if let Some(slot) = editor::SoundSlot::from_index(slot) {
                controller.edit(Edit::ClearSound(slot));
            }
        }
    });
    state.on_editor_test_sound({
        let appearance = controller.appearance.clone();
        move |slot| {
            appearance.test_sound(match slot {
                0 => crate::ui_sound::Cue::Click,
                1 => crate::ui_sound::Cue::Hover,
                _ => crate::ui_sound::Cue::Launch,
            });
        }
    });
    let sound_window = app.as_weak();
    state.on_editor_browse_sound(move |slot| {
        crate::file_pick::pick(
            sound_window.clone(),
            crate::file_pick::Kind::Sound,
            move |app, path| {
                app.global::<SettingsState>()
                    .invoke_editor_use_sound(slot, path.into());
            },
        );
    });
    state.on_editor_swatch_picked({
        let controller = controller.clone();
        move |picked| {
            if let Some(rgb) = usize::try_from(picked)
                .ok()
                .and_then(|picked| editor::SWATCHES.get(picked))
            {
                controller.edit(Edit::Accent(*rgb));
            }
        }
    });
    state.on_editor_hex_submitted({
        let controller = controller.clone();
        move |text| match editor::parse_hex(&text) {
            Some(rgb) => controller.edit(Edit::Accent(rgb)),
            None => controller.show_feedback(TONE_ERROR, "Type a colour like #e0508a."),
        }
    });
    state.on_editor_style_picked({
        let controller = controller.clone();
        move |picked| {
            if let Ok(style) = usize::try_from(picked)
                && style < editor::STYLES.len()
            {
                controller.edit(Edit::Style(style));
            }
        }
    });
    state.on_editor_save({
        let controller = controller.clone();
        move |name| controller.edit(Edit::Save(name.to_string(), false))
    });
    state.on_editor_save_new({
        let controller = controller.clone();
        move |name| controller.edit(Edit::Save(name.to_string(), true))
    });
    state.on_editor_discard({
        let controller = controller.clone();
        move || controller.edit(Edit::Discard)
    });
    let studio = app.global::<crate::ui::StudioEdit>();
    studio.on_undo({
        let controller = controller.clone();
        move || controller.edit(Edit::Undo)
    });
    studio.on_redo({
        let controller = controller.clone();
        move || controller.edit(Edit::Redo)
    });
    studio.on_reset({
        let controller = controller.clone();
        move |section| {
            if let Ok(section) = usize::try_from(section) {
                controller.edit(Edit::Reset(section));
            }
        }
    });
    Studio(controller)
}

/// Turns off the Settings page's own controls, for the Theme Studio's preview: they still respond on screen but
/// save nothing, choose no theme and start nothing. The editor's callbacks stay connected.
pub fn sandbox(app: &AppWindow) {
    let state = app.global::<SettingsState>();
    state.on_name_submitted(|_| {});
    state.on_checker_toggled(|_| {});
    state.on_start_picked(|_| {});
    state.on_keep_open_toggled(|_| {});
    state.on_vsync_toggled(|_| {});
    state.on_api_picked(|_| {});
    state.on_crash_reports_toggled(|_| {});
    state.on_daily_count_toggled(|_| {});
    state.on_analytics_toggled(|_| {});
    state.on_turn_all_off(|| {});
    state.on_auto_update_toggled(|_| {});
    state.on_channel_picked(|_| {});
    state.on_theme_picked(|_| {});
    state.on_theme_browse(|| {});
    state.on_light_toggled(|_| {});
    state.on_match_game_toggled(|_| {});
    state.on_sound_volume_changed(|_| {});
    state.on_theme_import(|_| {});
    state.on_open_studio(|| {});
    state.on_theme_edit(|| {});
}

impl Controller {
    /// Reads the preferences and the saved servers and shows them. Runs when the page opens. Feedback of a save
    /// that is still queued is kept.
    fn refresh(&self) {
        let clear_feedback = self.pending.load(Ordering::Acquire) == 0;
        let _ = self.jobs.send(Job::Refresh { clear_feedback });
    }

    fn run(&self, job: Job) {
        match job {
            Job::Refresh { clear_feedback } => {
                if clear_feedback {
                    self.show_feedback(TONE_NONE, "");
                }
                self.relist();
                if let Ok(preferences) = self.preferences() {
                    self.show(&preferences, true);
                }
            }
            Job::Change(change) => {
                self.save(&change);
                self.pending.fetch_sub(1, Ordering::AcqRel);
            }
            Job::ImportTheme(text) => {
                self.import(&text);
                self.pending.fetch_sub(1, Ordering::AcqRel);
            }
            Job::Edit(edit) => {
                // A panic in one edit must still count the edit as done, or the studio waits for it forever.
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    self.run_edit(edit);
                }));
                self.pending.fetch_sub(1, Ordering::AcqRel);
                if done.is_err() {
                    log::error!("A Theme Studio edit panicked; skipping it.");
                    self.show_feedback(TONE_ERROR, "That edit could not be applied.");
                }
            }
        }
    }

    fn edit(&self, edit: Edit) {
        if !matches!(edit, Edit::Discard | Edit::Load(_)) {
            self.stop_matching_game();
        }
        self.pending.fetch_add(1, Ordering::AcqRel);
        if self.jobs.send(Job::Edit(edit)).is_err() {
            self.pending.fetch_sub(1, Ordering::AcqRel);
        }
    }

    /// Opens the framing step on the background as it came in. Decodes it here, on the worker thread.
    fn show_frame(&self, draft: &Draft) {
        let Some(pixels) = draft
            .background_source
            .as_ref()
            .and_then(|source| crate::theme_art::frame_pixels(&source.bytes))
        else {
            return;
        };
        let _ = self
            .window
            .upgrade_in_event_loop(move |app| open_frame(&app, pixels));
    }

    /// Puts a loaded or pasted picture into the draft and empties the typed path, or shows why it failed.
    fn take_picture(
        &self,
        draft: &mut Draft,
        slot: Slot,
        picture: Result<editor::Picture, String>,
    ) -> bool {
        match picture {
            Ok(_) if slot == Slot::Figure && draft.figures.len() >= mako_mods::MAX_FIGURES => {
                self.show_feedback(TONE_ERROR, "A theme has at most eight figures.");
                false
            }
            Ok(picture) => {
                draft.set_slot(slot, Some(picture));
                if slot == Slot::Figure {
                    // The new figure is the one the handles show.
                    let selected = index(draft.figures.len()) - 1;
                    let _ = self.window.upgrade_in_event_loop(move |app| {
                        app.global::<SettingsState>().set_figure_selected(selected);
                    });
                }
                // A new background that fills the window: let the player frame it first.
                if slot == Slot::Background && !draft.contain {
                    self.show_frame(draft);
                }
                let _ = self.window.upgrade_in_event_loop(|app| {
                    let state = app.global::<SettingsState>();
                    state.set_editor_input_reset(state.get_editor_input_reset() + 1);
                });
                true
            }
            Err(message) => {
                self.show_feedback(TONE_ERROR, &message);
                false
            }
        }
    }

    /// Changes the draft and shows it on the window, or saves it as a theme.
    fn run_edit(&self, edit: Edit) {
        let mut draft = match self.draft.lock() {
            Ok(draft) => draft.clone(),
            Err(_) => return,
        };
        // The draft before this edit, for undo. Cheap: pictures are shared.
        let before = draft.clone();
        let tracked = !matches!(edit, Edit::Load(_) | Edit::Undo | Edit::Redo | Edit::Reopen);
        match edit {
            Edit::Load(path) => match editor::Draft::from_file(&path) {
                Ok(loaded) => {
                    let name = loaded.name.clone();
                    // Before is the theme as it is on disk now.
                    studio_compare::set_source(
                        &self.window,
                        studio_compare::before_source(Some(&path)),
                    );
                    // An unsaved draft is not lost: Ctrl+Z brings it back.
                    let keep = before != editor::Draft::default() && before != loaded;
                    if self.unsaved_draft(&before, None) {
                        self.replaced.store(true, Ordering::Release);
                    }
                    self.set_clean(loaded.clone());
                    draft = loaded;
                    self.change_history(|history| {
                        history.end_run(&before);
                        if keep {
                            history.record(before.clone(), true);
                        } else {
                            history.clear();
                        }
                    });
                    let _ = self.window.upgrade_in_event_loop(move |app| {
                        app.global::<SettingsState>()
                            .set_editor_name(name.as_str().into());
                    });
                }
                Err(message) => {
                    self.show_feedback(TONE_ERROR, &message);
                    return;
                }
            },
            Edit::Picture(slot, text) => {
                let picture = editor::load_picture(&text, dirs::home_dir().as_deref(), slot);
                if !self.take_picture(&mut draft, slot, picture) {
                    return;
                }
            }
            Edit::Paste(slot) => {
                if !self.take_picture(&mut draft, slot, pasted(slot)) {
                    return;
                }
            }
            Edit::Fit(contain) => draft.contain = contain,
            Edit::Reframe => {
                self.show_frame(&draft);
                return;
            }
            Edit::Frame(frame) => {
                if let Err(message) = draft.frame_background(frame) {
                    self.show_feedback(TONE_ERROR, &message);
                    return;
                }
            }
            Edit::ClearPicture(slot) => draft.set_slot(slot, None),
            Edit::Dim(dim) => draft.extras.dim = dim,
            Edit::Panel(opacity) => draft.extras.panel_opacity = opacity,
            Edit::Gradient(gradient) => draft.extras.gradient = gradient,
            Edit::Particles(particles) => draft.extras.particles = particles,
            Edit::Part(change) => draft.extras.apply(change),
            Edit::SuggestAccent => {
                let Some(picture) = draft.picture.as_ref() else {
                    self.show_feedback(TONE_ERROR, "Pick a background picture first.");
                    return;
                };
                let colors = editor::picture_colors(&picture.bytes, 5);
                let Some(accent) = editor::suggest_accent(&colors) else {
                    self.show_feedback(TONE_ERROR, "No colours could be read from that picture.");
                    return;
                };
                draft.accent = accent;
                let _ = self
                    .window
                    .upgrade_in_event_loop(move |app| parts::show_swatches(&app, &colors));
            }
            Edit::Sound(slot, text) => {
                match editor::load_sound(&text, dirs::home_dir().as_deref(), slot) {
                    Ok(sound) => draft.extras.set_sound(slot, Some(sound)),
                    Err(message) => {
                        self.show_feedback(TONE_ERROR, &message);
                        return;
                    }
                }
            }
            Edit::ClearSound(slot) => draft.extras.set_sound(slot, None),
            Edit::Figure(at, change) => {
                let Some(selected) = change_figure(&mut draft.figures, at, change.clone()) else {
                    return;
                };
                let flags = FlagMove::of(&change, usize::try_from(at).unwrap_or(0), selected);
                let selected = index(selected);
                let _ = self.window.upgrade_in_event_loop(move |app| {
                    // A rename keeps the layer chosen: the one the player typed in is the one shown.
                    app.global::<SettingsState>().set_figure_selected(selected);
                    let layers = app.global::<StudioLayers>();
                    layers.set_hidden_figures(flags.apply(layers.get_hidden_figures()));
                    layers.set_locked_figures(flags.apply(layers.get_locked_figures()));
                });
            }
            Edit::Text(text) => draft.text = text,
            Edit::Variant(Some(dark)) => draft.edit_variant(dark),
            Edit::Variant(None) => draft.end_pair(),
            Edit::Scheme(mode) => draft.set_scheme_mode(match mode {
                None => mako_mods::SchemeMode::System,
                Some(false) => mako_mods::SchemeMode::Light,
                Some(true) => mako_mods::SchemeMode::Dark,
            }),
            Edit::Reopen => {
                if draft == Draft::default() {
                    return;
                }
            }
            Edit::Close => {
                self.appearance.restore();
                self.show_feedback(TONE_NONE, "");
                return;
            }
            Edit::Accent(rgb) => draft.accent = rgb,
            Edit::Style(style) => draft.style = style,
            Edit::Reset(section) => draft.reset(section),
            Edit::Undo | Edit::Redo => {
                let undo = matches!(edit, Edit::Undo);
                let Some(step) = self.history.lock().ok().and_then(|mut history| {
                    if undo {
                        history.undo(draft.clone())
                    } else {
                        history.redo(draft.clone())
                    }
                }) else {
                    return;
                };
                draft = step;
                self.show_history();
            }
            Edit::Save(name, as_new) => {
                draft.name = name;
                if as_new {
                    draft.file_id = None;
                }
                self.save_draft(&draft);
                self.change_history(editor::History::clear);
                return;
            }
            Edit::Discard => {
                studio_compare::set_source(&self.window, studio_compare::BeforeSource::Default);
                self.change_history(editor::History::clear);
                self.forget_unsaved();
                self.set_draft(Draft::default(), false);
                let _ = self.window.upgrade_in_event_loop(|app| {
                    app.global::<SettingsState>().set_editor_name("".into());
                });
                self.appearance.restore();
                self.show_feedback(TONE_NONE, "");
                return;
            }
        }
        // More edits wait in the queue (a slider being dragged sends many): only the last one builds the file and
        // the preview, so the studio never works through a backlog while the controls lag behind the mouse.
        let settled = self.pending.load(Ordering::Acquire) <= 1;
        if tracked && draft != before {
            self.change_history(|history| history.record(before, settled));
        } else if tracked && settled {
            self.change_history(|history| history.end_run(&draft));
        }
        if !settled {
            if let Ok(mut shown) = self.draft.lock() {
                *shown = draft;
            }
            return;
        }
        match draft.file() {
            Ok((_, bundle)) => {
                self.appearance
                    .preview(bundle, draft.pair.as_ref().map(|pair| pair.dark));
                self.show_feedback(TONE_NONE, "Preview. Save the theme to keep it.");
                self.set_draft(draft, true);
            }
            Err(message) => self.show_feedback(TONE_ERROR, &message),
        }
    }

    /// Whether closing the studio now would lose work; `name` is what the name field holds.
    fn unsaved(&self, name: &str) -> bool {
        self.pending.load(Ordering::Acquire) > 0
            || self.replaced.load(Ordering::Acquire)
            || self
                .draft
                .lock()
                .is_ok_and(|draft| self.unsaved_draft(&draft, Some(name)))
    }

    fn unsaved_draft(&self, draft: &Draft, name: Option<&str>) -> bool {
        self.clean
            .lock()
            .is_ok_and(|clean| differs(draft, &clean, name))
    }

    fn set_clean(&self, draft: Draft) {
        if let Ok(mut clean) = self.clean.lock() {
            *clean = draft;
        }
    }

    fn forget_unsaved(&self) {
        self.set_clean(Draft::default());
        self.replaced.store(false, Ordering::Release);
    }

    /// Changes the undo history and shows whether undo and redo can be used.
    fn change_history(&self, change: impl FnOnce(&mut editor::History)) {
        if let Ok(mut history) = self.history.lock() {
            change(&mut history);
        }
        self.show_history();
    }

    fn show_history(&self) {
        let Ok(history) = self.history.lock() else {
            return;
        };
        let (undo, redo) = (history.can_undo(), history.can_redo());
        let _ = self.window.upgrade_in_event_loop(move |app| {
            let studio = app.global::<crate::ui::StudioEdit>();
            studio.set_can_undo(undo);
            studio.set_can_redo(redo);
        });
    }

    fn set_draft(&self, draft: Draft, previewing: bool) {
        if let Ok(mut shown) = self.draft.lock() {
            *shown = draft.clone();
        }
        let _ = self
            .window
            .upgrade_in_event_loop(move |app| show_draft(&app, &draft, previewing));
    }

    /// Writes the draft as a `.makotheme` into the launcher's themes and into the game's themes folder, shows it
    /// and saves it as the launcher's theme.
    fn save_draft(&self, draft: &Draft) {
        let (bytes, _) = match draft.file() {
            Ok(file) => file,
            Err(message) => {
                self.show_feedback(TONE_ERROR, &message);
                return;
            }
        };
        let title = draft.title();
        let installed = match &draft.file_id {
            Some(id) => self.appearance.install_as(id, &bytes).map(|()| id.clone()),
            None => self.appearance.install(&title, &bytes),
        };
        let id = match installed {
            Ok(id) => id,
            Err(_) => {
                self.show_feedback(TONE_ERROR, "Could not save the theme.");
                return;
            }
        };
        let in_game = servers::game_config_dir()
            .map(|dir| editor::game_themes_dir(&dir))
            .is_some_and(|dir| crate::appearance::write_theme(&dir, &id, &bytes).is_ok());
        self.relist();
        // The saved version is what the next edits are compared with.
        studio_compare::set_source(
            &self.window,
            studio_compare::before_source(self.appearance.file_of(&id).as_deref()),
        );
        self.appearance.select(Some(&id));
        self.forget_unsaved();
        self.set_draft(Draft::default(), false);
        if self.save(&Change::LauncherTheme(Some(id))) {
            let message = if in_game {
                format!("Saved {title}. The game lists it in its themes too.")
            } else {
                format!("Saved {title}. The game's themes folder was not found.")
            };
            let tone = if in_game { TONE_SAVED } else { TONE_ERROR };
            self.show_feedback(tone, &message);
            let _ = self.window.upgrade_in_event_loop(|app| {
                app.global::<SettingsState>().set_editor_name("".into());
            });
        }
    }

    /// A theme choice saved by another process (the pop-out Theme Studio): shown, kept in the launcher state so a
    /// later save does not undo it, and the theme list read again so a new theme is in the picker.
    fn adopt(&self, choice: &mako_mods::active_theme::Choice) {
        if let Ok(mut launcher) = launcher::lock(&self.launcher) {
            launcher.adopt_look(choice.theme.clone(), choice.match_game);
        }
        self.appearance.adopt(choice);
        self.refresh();
    }

    /// Reads the installed themes again (reads files, so only on the worker thread).
    fn relist(&self) {
        let entries = self.appearance.list();
        if let Ok(mut themes) = self.themes.lock() {
            *themes = entries;
        }
    }

    fn import_theme(&self, text: String) {
        self.pending.fetch_add(1, Ordering::AcqRel);
        if self.jobs.send(Job::ImportTheme(text)).is_err() {
            self.pending.fetch_sub(1, Ordering::AcqRel);
        }
    }

    /// Adds the theme, shows it and saves it as the choice.
    fn import(&self, text: &str) {
        self.show_feedback(TONE_NONE, "Importing…");
        match self.appearance.import(text) {
            Ok(entry) => {
                self.relist();
                self.appearance.select(Some(&entry.id));
                if self.save(&Change::LauncherTheme(Some(entry.id.clone()))) {
                    self.show_feedback(TONE_SAVED, &format!("Imported {}.", entry.name));
                    let _ = self.window.upgrade_in_event_loop(|app| {
                        app.global::<SettingsState>().set_theme_input("".into());
                    });
                }
            }
            Err(message) => self.show_feedback(TONE_ERROR, &message),
        }
    }

    fn preferences(&self) -> Result<Preferences> {
        Ok(launcher::lock(&self.launcher)?.snapshot()?.preferences)
    }

    fn change(&self, change: Change) {
        if let Err(message) = change.check() {
            self.show_feedback(TONE_ERROR, message);
            self.mark_name(true);
            return;
        }
        if matches!(change, Change::PlayerName(_)) {
            self.mark_name(false);
        }
        self.pending.fetch_add(1, Ordering::AcqRel);
        if self.jobs.send(Job::Change(change)).is_err() {
            self.pending.fetch_sub(1, Ordering::AcqRel);
        }
    }

    /// Saves one change. Returns whether it is saved (also when it changed nothing).
    fn save(&self, change: &Change) -> bool {
        // Nothing to save: the web launcher stays silent too.
        if self
            .preferences()
            .is_ok_and(|saved| !change.changes(&saved))
        {
            return true;
        }
        self.show_feedback(TONE_NONE, "Saving…");
        let result = launcher::lock(&self.launcher)
            .and_then(|mut launcher| launcher.change_preferences(|next| change.apply(next)));
        match result {
            Ok(preferences) => {
                self.show(&preferences, false);
                self.show_feedback(TONE_SAVED, "Saved.");
                true
            }
            Err(error) => {
                // Put the controls back to what is saved.
                if let Ok(preferences) = self.preferences() {
                    self.show(&preferences, false);
                    self.appearance
                        .select(preferences.launcher_theme.as_deref());
                    self.appearance.set_light(preferences.light_launcher);
                    self.appearance.set_match_game(preferences.match_game_theme);
                    self.appearance.set_sound_volume(preferences.sound_volume);
                }
                self.show_feedback(
                    TONE_ERROR,
                    &format!("Could not save {}. {error:#}", change.label()),
                );
                false
            }
        }
    }

    fn show(&self, preferences: &Preferences, with_name: bool) {
        let saved = servers::load(servers::game_config_dir().as_deref());
        let themes = self
            .themes
            .lock()
            .map(|themes| themes.clone())
            .unwrap_or_default();
        let model = Model::build(preferences, &saved, &themes);
        if let Ok(mut shown) = self.shown.lock() {
            *shown = Some(model.clone());
        }
        let _ = self
            .window
            .upgrade_in_event_loop(move |app| apply(&app, &model, with_name));
    }

    /// Picking a theme or making one is a choice of look, so Match game theme turns off and saves that; otherwise
    /// the game's colours would cover the choice.
    fn stop_matching_game(&self) {
        if !self.appearance.stop_matching_game() {
            return;
        }
        let _ = self.window.upgrade_in_event_loop(|app| {
            app.global::<SettingsState>().set_match_game_theme(false);
        });
        self.change(Change::MatchGameTheme(false));
    }

    fn show_feedback(&self, tone: i32, text: &str) {
        let text = SharedString::from(text);
        let _ = self.window.upgrade_in_event_loop(move |app| {
            let state = app.global::<SettingsState>();
            state.set_feedback_tone(tone);
            state.set_feedback(text);
        });
    }

    fn mark_name(&self, invalid: bool) {
        let _ = self.window.upgrade_in_event_loop(move |app| {
            app.global::<SettingsState>().set_name_invalid(invalid);
        });
    }
}

/// Copies a model into the Slint properties. Runs on the main thread. The name field is left alone after a save,
/// so typing is not overwritten.
fn apply(app: &AppWindow, model: &Model, with_name: bool) {
    let state = app.global::<SettingsState>();
    if with_name {
        state.set_player_name(model.player_name.as_str().into());
        state.set_name_invalid(false);
    }
    state.set_launcher_version(crate::VERSION.into());
    state.set_dev_build(mako_launcher_core::account::DEV_BUILD);
    state.set_checker(model.checker);
    state.set_start_labels(strings(model.start_labels.iter().map(String::as_str)));
    state.set_start_index(index(model.start_index));
    state.set_keep_open(model.keep_open);
    state.set_vsync(model.vertical_sync);
    state.set_api_labels(strings(model.api_labels.iter().copied()));
    state.set_api_index(index(model.api_index));
    state.set_crash_reports(model.crash_reports);
    state.set_daily_count(model.daily_count);
    state.set_analytics(model.analytics);
    state.set_all_off(model.all_off);
    state.set_auto_update(model.auto_update);
    state.set_channel_index(i32::from(model.channel == Channel::Experimental));
    let game = versions::find(&model.game_version).map_or(model.game_version.as_str(), |v| v.name);
    state.set_game_version(game.into());
    state.set_theme_labels(strings(model.theme_labels.iter().map(String::as_str)));
    state.set_theme_cards(ModelRc::new(VecModel::from(
        model.theme_cards.iter().map(card).collect::<Vec<_>>(),
    )));
    state.set_theme_index(index(model.theme_index));
    state.set_theme_editable(model.theme_editable);
    state.set_theme_detail(model.theme_detail.as_str().into());
    state.set_light_launcher(model.light_launcher);
    state.set_match_game_theme(model.match_game_theme);
    state.set_sound_volume(i32::from(model.sound_volume));
}

fn card(card: &model::ThemeCard) -> ThemeCard {
    let preview = &card.preview;
    ThemeCard {
        name: card.name.as_str().into(),
        byline: card.byline.as_str().into(),
        bg: slint::Color::from_argb_encoded(0xff00_0000 | preview.bg),
        surface: slint::Color::from_argb_encoded(0xff00_0000 | preview.surface),
        accent: slint::Color::from_argb_encoded(0xff00_0000 | preview.accent),
        has_thumb: preview.thumb.is_some(),
        thumb: preview
            .thumb
            .as_ref()
            .map(|thumb| slint::Image::from_rgba8(thumb.0.clone()))
            .unwrap_or_default(),
    }
}

fn strings<'a>(items: impl Iterator<Item = &'a str>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items.map(SharedString::from).collect::<Vec<_>>(),
    ))
}

fn index(value: usize) -> i32 {
    i32::try_from(value).unwrap_or(0)
}

/// A theme with only this background picture, as Make a theme builds it, for `--background` in screenshots.
pub fn picture_theme(path: &str) -> Result<mako_mods::ThemeBundle> {
    let picture = editor::load_picture(path, dirs::home_dir().as_deref(), Slot::Background)
        .map_err(anyhow::Error::msg)?;
    let draft = Draft {
        picture: Some(picture),
        ..Draft::default()
    };
    draft
        .file()
        .map(|(_, bundle)| bundle)
        .map_err(anyhow::Error::msg)
}

/// A drawn stand-in for a theme's background picture: a pink sky over a dark hill.
fn fixture_thumb() -> slint::SharedPixelBuffer<slint::Rgba8Pixel> {
    let (width, height) = (384u32, 216u32);
    let mut pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(width, height);
    let bytes = pixels.make_mut_slice();
    for (i, pixel) in bytes.iter_mut().enumerate() {
        let i = u32::try_from(i).unwrap_or(0);
        let (x, y) = (i % width, i / width);
        let hill = height * 2 / 3 + (x * 7 % 40) / 4;
        let shade = u8::try_from(y * 120 / height).unwrap_or(0);
        *pixel = if y > hill {
            slint::Rgba8Pixel::new(40, 26, 34, 255)
        } else {
            slint::Rgba8Pixel::new(250 - shade, 180 - shade, 205 - shade / 2, 255)
        };
    }
    pixels
}

/// A fixed state for `--screenshot --page settings --state <name>`.
pub fn fixture(app: &AppWindow, name: &str) -> Result<()> {
    let mut preferences = Preferences::default();
    let saved = [
        Saved {
            index: 0,
            name: "Hills test server".into(),
            address: "hills.example.org".into(),
            icon: None,
        },
        Saved {
            index: 1,
            name: String::new(),
            address: "mc.example.net:25570".into(),
            icon: None,
        },
    ];
    let state = app.global::<SettingsState>();
    let section = match name {
        "game" | "game-no-servers" => 0,
        "game-same-names" => {
            preferences.start_server = Some("play.example.org".into());
            0
        }
        "servers" => {
            preferences.start_server = Some("hills.example.org".into());
            0
        }
        "performance" => 0,
        "api" => {
            preferences.graphics_api = GraphicsApi::offered().first().copied();
            0
        }
        "privacy" => 2,
        "privacy-off" => {
            preferences.crash_reports = false;
            preferences.daily_count = false;
            preferences.answer_analytics(false);
            2
        }
        "updates" => 3,
        "import" | "import-none" => {
            super::import::list_fixture(app, name == "import");
            4
        }
        "about" => 5,
        discord if discord.starts_with("discord") => {
            super::discord::fixture(app, discord)?;
            7
        }
        "appearance" | "appearance-light" | "theme-editor" | "studio" | "studio-simple"
        | "studio-other" | "studio-frame" => {
            preferences.launcher_theme = Some("sakura-garden.makotheme".into());
            preferences.light_launcher = name == "appearance-light";
            1
        }
        "saved" => {
            state.set_feedback_tone(TONE_SAVED);
            state.set_feedback("Saved.".into());
            0
        }
        "error" => {
            state.set_feedback_tone(TONE_ERROR);
            state.set_feedback(model::NAME_ERROR.into());
            state.set_name_invalid(true);
            0
        }
        studio if studio.starts_with("studio-window") => {
            preferences.launcher_theme = Some("sakura-garden.makotheme".into());
            6
        }
        other => bail!(
            "unknown settings state {other}, use one of game, game-no-servers, game-same-names, servers, performance, api, privacy, privacy-off, updates, import, discord, discord-sign-in, discord-error, discord-browser, discord-linked, discord-problem, about, appearance, appearance-light, theme-editor, studio, studio-simple, studio-other, studio-window, studio-window-mods, studio-window-packs, studio-window-servers, studio-window-settings, studio-window-edit, studio-window-light, studio-window-dark, studio-window-contrast, studio-window-game, studio-window-game-edit, studio-window-safe-area, studio-window-game-safe-area, studio-window-game-brand, studio-window-layers, studio-window-layers-game, studio-window-compare, studio-window-game-compare, studio-window-leaving, studio-frame, saved, error"
        ),
    };
    state.set_section(section);
    let own = [
        ThemeEntry {
            id: "sakura-garden.makotheme".into(),
            name: "Sakura Garden".into(),
            author: Some("Mako".into()),
            tags: vec!["nature".into(), "cute".into()],
            preview: Preview {
                bg: 0x1b1216,
                surface: 0x2a1c22,
                accent: 0xf2a7c3,
                thumb: Some(Thumb(fixture_thumb())),
            },
        },
        ThemeEntry {
            id: "deep-night.makotheme".into(),
            name: "Deep Night".into(),
            author: None,
            tags: vec!["dark".into(), "minimal".into()],
            preview: Preview {
                bg: 0x05060a,
                surface: 0x10131c,
                accent: 0x8b7bff,
                thumb: None,
            },
        },
    ];
    let mut themes: Vec<_> = crate::appearance::builtin_entries().collect();
    themes.extend(own);
    // Three servers with the game's default name, as a player who never renamed them has.
    let same_name: Vec<Saved> = ["mc.example.net", "play.example.org", "192.168.1.20:25570"]
        .into_iter()
        .enumerate()
        .map(|(index, address)| Saved {
            index,
            name: "Minecraft Server".into(),
            address: address.into(),
            icon: None,
        })
        .collect();
    let saved: &[Saved] = match name {
        "game-no-servers" => &[],
        "game-same-names" => &same_name,
        _ => &saved,
    };
    let model = Model::build(&preferences, saved, &themes);
    apply(app, &model, true);
    if name == "error" {
        state.set_name_invalid(true);
    }
    // The pop-out window of `--theme-studio`, with the sample pages its preview shows, on Play or another page,
    // in edit mode with a part picked (`studio-edit`).
    if let Some(page) = name.strip_prefix("studio-window") {
        app.set_studio_only(true);
        super::studio_demo(app);
        let studio = app.global::<crate::ui::StudioEdit>();
        let number = match page {
            "-mods" => 1,
            "-packs" => 2,
            "-servers" => 3,
            "-settings" => 4,
            _ => 0,
        };
        studio.set_preview_page(number);
        studio.set_can_undo(true);
        if page == "-edit" || page == "-game-edit" {
            studio.set_edit_mode(true);
            studio.invoke_show(3);
        }
        // The game's title screen with the theme (`ui/game_preview.slint`).
        studio.set_in_game(page.starts_with("-game") || page == "-layers-game");
        // The safe-area boxes (`studio-window-safe-area`, `studio-window-game-safe-area`).
        app.global::<crate::ui::Snapping>()
            .set_safe_on(page.ends_with("safe-area"));
    }
    if name == "studio-other" {
        app.global::<crate::ui::StudioEdit>().set_preview_page(4);
    }
    if name == "theme-editor"
        || name.starts_with("studio-window")
        || name == "studio"
        || name == "studio-simple"
        || name == "studio-other"
        || name == "studio-frame"
    {
        let full = name != "studio-simple";
        let png = |pixels: image::RgbaImage| {
            let mut out = Vec::new();
            image::DynamicImage::ImageRgba8(pixels)
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                .map(|()| out)
                .unwrap_or_default()
        };
        // Drawn stand-ins, not theme art: a sunset sky, a round figure and a small mark.
        let sky = image::RgbaImage::from_fn(640, 360, |_, y| {
            let t = u8::try_from(y * 150 / 360).unwrap_or(0);
            image::Rgba([250 - t / 3, 170 - t / 2, 120 + t / 2, 255])
        });
        let figure = image::RgbaImage::from_fn(200, 300, |x, y| {
            let (dx, dy) = (i64::from(x) - 100, i64::from(y) - 190);
            let head = (i64::from(x) - 100).pow(2) + (i64::from(y) - 70).pow(2) < 45 * 45;
            let body = dx * dx * 4 + dy * dy < 90 * 90 * 4 && dy.abs() < 110;
            if head || body {
                image::Rgba([40, 30, 60, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            }
        });
        let mark = image::RgbaImage::from_fn(64, 64, |x, y| {
            if (i64::from(x) - 32).pow(2) + (i64::from(y) - 32).pow(2) < 28 * 28 {
                image::Rgba([255, 209, 102, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            }
        });
        let picture = |asset: &str, source: &str, bytes: Vec<u8>| editor::Picture {
            asset: asset.into(),
            source: source.into(),
            bytes: bytes.into(),
        };
        let mut draft = Draft {
            name: if full { "Sunset".into() } else { String::new() },
            accent: editor::SWATCHES[2],
            style: if full { 2 } else { 1 },
            picture: Some(picture("background.png", "sunset.png", png(sky))),
            figures: if full {
                let mut back = editor::PlacedFigure::new(picture(
                    "figure.png",
                    "surfer.png",
                    png(figure.clone()),
                ));
                back.place(0.18, 0.7);
                back.resize(0.45);
                back.flip = true;
                back.opacity = 0.7;
                vec![
                    back,
                    editor::PlacedFigure::new(picture("figure.png", "surfer.png", png(figure))),
                ]
            } else {
                Vec::new()
            },
            // `studio-window-game-brand`: no logo, so the game shows its own brand lockup.
            logo: (full && name != "studio-window-game-brand")
                .then(|| picture("logo.png", "sun.png", png(mark))),
            text: None,
            contain: false,
            background_source: None,
            file_id: None,
            pair: None,
            extras: if full {
                editor::Extras {
                    dim: Some(0.35),
                    gradient: Some((0x3a1c4a, 0x07090d, 160.0)),
                    particles: editor::particles(1, None, 70, 1.2),
                    ..editor::Extras::default()
                }
            } else {
                editor::Extras::default()
            },
        };
        // `studio-window-light` and `-dark`: a theme with both variants, the named one being edited.
        if let Some(dark) = match name {
            "studio-window-light" => Some(false),
            "studio-window-dark" => Some(true),
            _ => None,
        } {
            let night = draft.look();
            let day = editor::VariantLook {
                accent: 0x8a4fd8,
                text: Some(editor::TEXT_DARK),
                picture: Some(picture(
                    "background.png",
                    "day.png",
                    png(image::RgbaImage::from_fn(640, 360, |_, y| {
                        let t = u8::try_from(y * 90 / 360).unwrap_or(0);
                        image::Rgba([250 - t / 2, 238 - t / 3, 225, 255])
                    })),
                )),
                dim: Some(0.0),
                gradient: Some((0xf3efe8, 0xe6dccb, 160.0)),
                ..night.clone()
            };
            let mut day = day;
            day.background_source.clone_from(&day.picture);
            day.colors[editor::PartColor::Window as usize] = Some(0xf3efe8);
            day.colors[editor::PartColor::Text as usize] = Some(0x1f2328);
            day.colors[editor::PartColor::TextDim as usize] = Some(0x6b6f76);
            day.colors[editor::PartColor::Card as usize] = Some(0xfffdf9);
            day.colors[editor::PartColor::OnAccent as usize] = Some(0xffffff);
            let (own, other) = if dark { (night, day) } else { (day, night) };
            draft = draft.with_look(&own);
            draft.pair = Some(editor::Pair {
                mode: mako_mods::SchemeMode::System,
                dark,
                other,
            });
        }
        // `studio-window-contrast`: colours that are hard to read, with the list open and the parts marked.
        if name == "studio-window-contrast" {
            draft.accent = 0xf2e6a0;
            draft.text = Some(0xffffff);
            draft.extras.colors[editor::PartColor::TextDim as usize] = Some(0x232b38);
            draft.extras.colors[editor::PartColor::OnAccent as usize] = Some(0xffffff);
            draft.extras.colors[editor::PartColor::TopBar as usize] = Some(0x7a7a7a);
            let studio = app.global::<crate::ui::StudioEdit>();
            studio.set_edit_mode(true);
            studio.invoke_show(4);
            app.global::<StudioIssues>().set_open(true);
        }
        show_draft(app, &draft, true);
        state.set_figure_selected(if full { 1 } else { -1 });
        // The Layers panel: one figure hidden, one locked and one selected (`-layers-game`: the logo selected and the
        // particles hidden too).
        if name.starts_with("studio-window-layers") {
            let layers = app.global::<StudioLayers>();
            layers.set_hidden_figures(1);
            layers.set_locked_figures(2);
            if name == "studio-window-layers-game" {
                layers.set_hidden(1 << 2);
                layers.set_selected(crate::ui::StudioPart::Logo);
                layers.set_selected_index(-1);
            } else {
                layers.set_selected(crate::ui::StudioPart::Figure);
                layers.set_selected_index(1);
            }
        }
        state.set_editor_name(draft.name.as_str().into());
        state.set_feedback("Preview. Save the theme to keep it.".into());
        state.set_studio_open(true);
        state.set_editor_can_frame(true);
        state.set_studio_leaving(name == "studio-window-leaving");
        if name == "studio-frame"
            && let Some(sky) = draft
                .picture
                .as_ref()
                .and_then(|picture| crate::theme_art::frame_pixels(&picture.bytes))
        {
            open_frame(app, sky);
            state.set_frame_zoom(1.6);
            state.set_frame_x(0.6);
        }
        let file = draft.file();
        // `MAKO_SCREENSHOT_THEME_OUT=<file>`: the sample theme as a file, for the game's own snapshot of it.
        if let (Ok((bytes, _)), Some(out)) = (&file, std::env::var_os("MAKO_SCREENSHOT_THEME_OUT"))
        {
            std::fs::write(out, bytes).context("write the sample theme")?;
        }
        if let Ok((_, bundle)) = file
            && let Some(loaded) = crate::theme_art::from_bundle_as(
                &bundle,
                &crate::theme_art::PictureCache::default(),
                draft.pair.as_ref().map(|pair| pair.dark),
            )
        {
            loaded.look.apply(app);
            crate::theme_art::apply(app, loaded);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_reorder_and_rename_as_one_change() {
        let figure = |source: &str| {
            editor::PlacedFigure::new(editor::Picture {
                asset: "figure.png".into(),
                source: source.into(),
                bytes: Vec::new().into(),
            })
        };
        let order = |figures: &[editor::PlacedFigure]| {
            figures
                .iter()
                .map(|figure| figure.picture.source.clone())
                .collect::<Vec<_>>()
        };
        let mut figures = vec![figure("a"), figure("b"), figure("c")];
        assert_eq!(
            change_figure(&mut figures, 0, FigureChange::Reorder(2)),
            Some(2)
        );
        assert_eq!(order(&figures), ["b", "c", "a"]);
        assert_eq!(
            change_figure(&mut figures, 2, FigureChange::Reorder(0)),
            Some(0)
        );
        assert_eq!(order(&figures), ["a", "b", "c"]);
        // Out of range or to the same place changes nothing, so no undo step is made.
        assert_eq!(
            change_figure(&mut figures, 1, FigureChange::Reorder(1)),
            None
        );
        assert_eq!(
            change_figure(&mut figures, 1, FigureChange::Reorder(3)),
            None
        );
        assert_eq!(
            change_figure(&mut figures, 7, FigureChange::Reorder(0)),
            None
        );
        assert_eq!(order(&figures), ["a", "b", "c"]);

        assert_eq!(
            change_figure(&mut figures, 1, FigureChange::Rename("Big  Surfer".into())),
            Some(1)
        );
        assert_eq!(figures[1].name, "big surfer");
        assert_eq!(
            change_figure(&mut figures, 1, FigureChange::Rename("big surfer".into())),
            None
        );
        // The name goes along with its figure.
        change_figure(&mut figures, 1, FigureChange::Reorder(0));
        assert_eq!(figures[0].name, "big surfer");
    }

    #[test]
    fn only_changes_since_the_last_open_or_save_are_unsaved() {
        let clean = Draft {
            name: "Reef".into(),
            ..Draft::default()
        };
        assert!(!differs(&clean, &clean, Some("Reef")));
        assert!(differs(&clean, &clean, Some("Reef 2")));
        let mut changed = clean.clone();
        changed.contain = true;
        assert!(differs(&changed, &clean, Some("Reef")));
        assert!(differs(&changed, &clean, None));
    }

    #[test]
    fn layer_flags_follow_their_figures() {
        // Bit 0 is the first figure. Hidden: figures 0 and 2 (0b101).
        let flags = 0b101;
        // Figure 0 moves up to place 2: the flags of 1 and 2 move down, its own goes to place 2.
        assert_eq!(FlagMove::Move(0, 2).apply(flags), 0b110);
        assert_eq!(FlagMove::Move(2, 0).apply(flags), 0b011);
        assert_eq!(FlagMove::Move(0, 1).apply(0b001), 0b010);
        assert_eq!(FlagMove::Move(1, 0).apply(0b010), 0b001);
        // A copy at place 1 is shown and unlocked, the later ones move up.
        assert_eq!(FlagMove::Insert(1).apply(flags), 0b1001);
        assert_eq!(FlagMove::Insert(3).apply(flags), 0b0101);
        assert_eq!(FlagMove::Remove(0).apply(flags), 0b10);
        assert_eq!(FlagMove::Remove(2).apply(flags), 0b01);
        assert_eq!(FlagMove::Remove(1).apply(flags), 0b11);
        assert_eq!(FlagMove::None.apply(flags), flags);
        // The change decides the move: a step is a move by one, a drag by any distance.
        assert_eq!(
            FlagMove::of(&FigureChange::Order(true), 1, 2),
            FlagMove::Move(1, 2)
        );
        assert_eq!(
            FlagMove::of(&FigureChange::Reorder(0), 3, 0),
            FlagMove::Move(3, 0)
        );
        assert_eq!(
            FlagMove::of(&FigureChange::Duplicate, 1, 2),
            FlagMove::Insert(2)
        );
        assert_eq!(
            FlagMove::of(&FigureChange::Delete, 1, 1),
            FlagMove::Remove(1)
        );
        assert_eq!(FlagMove::of(&FigureChange::Flip, 1, 1), FlagMove::None);
    }

    #[test]
    fn figures_move_reorder_copy_and_go() {
        let figure = |source: &str| {
            editor::PlacedFigure::new(editor::Picture {
                asset: "figure.png".into(),
                source: source.into(),
                bytes: Vec::new().into(),
            })
        };
        let mut figures = vec![figure("a"), figure("b")];
        let names = |figures: &[editor::PlacedFigure]| {
            figures
                .iter()
                .map(|figure| figure.picture.source.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(change_figure(&mut figures, 5, FigureChange::Flip), None);
        assert_eq!(
            change_figure(&mut figures, 0, FigureChange::Move(0.1, 0.2)),
            Some(0)
        );
        assert_eq!((figures[0].x, figures[0].y), (0.1, 0.2));
        assert_eq!(
            change_figure(&mut figures, 0, FigureChange::Order(true)),
            Some(1)
        );
        assert_eq!(names(&figures), ["b", "a"]);
        assert_eq!(
            change_figure(&mut figures, 0, FigureChange::Order(false)),
            None
        );
        assert_eq!(
            change_figure(&mut figures, 1, FigureChange::Duplicate),
            Some(2)
        );
        assert_eq!(names(&figures), ["b", "a", "a"]);
        assert!(figures[2].x > figures[1].x);
        assert_eq!(
            change_figure(&mut figures, 2, FigureChange::Delete),
            Some(1)
        );
        assert_eq!(
            change_figure(&mut figures, 0, FigureChange::Opacity(3.0)),
            Some(0)
        );
        assert_eq!(figures[0].opacity, 1.0);
        while !figures.is_empty() {
            change_figure(&mut figures, 0, FigureChange::Delete);
        }
        assert_eq!(change_figure(&mut figures, 0, FigureChange::Flip), None);
    }

    #[test]
    fn jobs_run_one_at_a_time_in_the_order_they_were_sent() {
        let (sender, queue) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut seen = Vec::new();
            work(queue, |job: usize| {
                if job.is_multiple_of(100) {
                    std::thread::yield_now();
                }
                seen.push(job);
            });
            seen
        });
        for job in 0..1000 {
            sender.send(job).unwrap();
        }
        drop(sender);
        assert_eq!(worker.join().unwrap(), (0..1000).collect::<Vec<_>>());
    }
}
