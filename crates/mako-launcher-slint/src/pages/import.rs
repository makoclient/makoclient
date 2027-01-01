//! Import: finds other clients, previews and applies their settings, and undoes an import.
//!
//! Same flow as `launcher/app.js` (the Tauri launcher): a first-run dialog, a notice above the Play scene and a
//! list for Settings -> Import. Every call into the core blocks, so each action runs on a worker thread and the
//! result goes back with `upgrade_in_event_loop`.

mod model;

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Result, bail};
use base64::Engine;
use mako_import::{Backup, HintState, ImportPlan};
use mako_launcher_core::import::{self, Source};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel, Weak};

use crate::launcher::{self, Handle};
use crate::ui::{AppWindow, ImportRow, ImportState, Page};
use model::{Entry, changed_ids, error_message, group_summary, imported_message, offer_text};

#[derive(Clone)]
struct Found {
    id: String,
    label: String,
    supported: bool,
    logo: Option<SharedPixelBuffer<Rgba8Pixel>>,
}

#[derive(Default)]
struct Hint {
    source: Option<Found>,
    result: Option<(String, bool)>,
    backup: Option<Backup>,
    shown: bool,
    closed: bool,
    checking: bool,
}

#[derive(Default)]
struct View {
    sources: Option<Vec<Found>>,
    plans: HashMap<String, ImportPlan>,
    entries: HashMap<String, Entry>,
    dismissed: HashSet<String>,
    busy: bool,
    status: Option<(String, bool)>,
    hint: Hint,
    /// The player the previews were made for (`None`: nobody was signed in), so a sign-in or a switch reloads them.
    player: Option<String>,
    /// The first-run dialog is open (closing it marks the hint dismissed and goes on to Quick setup).
    welcome: bool,
}

struct RowData {
    id: String,
    kind: i32,
    text: String,
    summary: String,
    logo: Option<SharedPixelBuffer<Rgba8Pixel>>,
    can_undo: bool,
}

/// Everything the globals show, copied out of the view so the lock is not held while the UI updates.
struct Shown {
    rows: Vec<RowData>,
    /// Shown instead of rows: still looking, nothing found, or nothing new.
    empty_text: String,
    status: String,
    status_error: bool,
    busy: bool,
    imported: bool,
    hint_visible: bool,
    hint_text: String,
    hint_kind: i32,
    hint_undo: bool,
}

struct Outcome {
    message: String,
    error: bool,
    backup: Option<Backup>,
}

struct Controller {
    launcher: Handle,
    window: Weak<AppWindow>,
    view: Mutex<View>,
}

fn view_of(controller: &Controller) -> MutexGuard<'_, View> {
    controller
        .view
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Connects the import to the launcher state. Call once, on the main thread, before the event loop starts.
pub fn attach(app: &AppWindow, launcher: Handle) {
    let controller = Arc::new(Controller {
        launcher,
        window: app.as_weak(),
        view: Mutex::new(View::default()),
    });
    let state = app.global::<ImportState>();
    state.on_import_source({
        let controller = controller.clone();
        move |id| {
            let controller = controller.clone();
            let id = id.to_string();
            std::thread::spawn(move || {
                controller.run_import(&id);
            });
        }
    });
    state.on_undo_source({
        let controller = controller.clone();
        move |id| {
            let controller = controller.clone();
            let id = id.to_string();
            std::thread::spawn(move || {
                let backup = match view_of(&controller).entries.get(&id) {
                    Some(Entry::Done { backup, .. }) => backup.clone(),
                    _ => None,
                };
                if let Some(backup) = backup {
                    controller.run_undo(&backup, Some(&id));
                }
            });
        }
    });
    state.on_later_source({
        let controller = controller.clone();
        move |id| controller.later(id.as_str())
    });
    state.on_close_dialog({
        let controller = controller.clone();
        move || controller.close_dialog()
    });
    state.on_hint_import({
        let controller = controller.clone();
        move || {
            let controller = controller.clone();
            std::thread::spawn(move || controller.hint_import());
        }
    });
    state.on_hint_undo_clicked({
        let controller = controller.clone();
        move || {
            let controller = controller.clone();
            std::thread::spawn(move || controller.hint_undo());
        }
    });
    state.on_hint_dismiss({
        let controller = controller.clone();
        move || controller.hint_dismiss()
    });
    state.on_open_discord(|| {
        if let Err(error) = import::open_discord() {
            log::warn!("Could not open Discord: {error}");
        }
    });
    std::thread::spawn(move || {
        controller.load();
        super::consent::wait();
        controller.first_run();
        loop {
            super::awake::wait(PLAYER_POLL);
            controller.reload_for_player();
        }
    });
}

const PLAYER_POLL: std::time::Duration = std::time::Duration::from_secs(2);

fn player_key(player: &Result<mako_import::Player>) -> Option<String> {
    player.as_ref().ok().map(|player| {
        format!(
            "{}|{}",
            player.uuid.as_deref().unwrap_or_default(),
            player.name
        )
    })
}

fn player_changed(shown: &Option<String>, now: &Option<String>) -> bool {
    shown != now
}

fn decode_logo(icon: &str) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let data = icon.strip_prefix("data:image/png;base64,")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    decode_png(&bytes)
}

fn decode_png(bytes: &[u8]) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut data = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut data).ok()?;
    let (width, height) = (info.width, info.height);
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    let pixels = buffer.make_mut_slice();
    let source = &data[..info.buffer_size()];
    let rgba = |pixel: &mut Rgba8Pixel, [r, g, b, a]: [u8; 4]| *pixel = Rgba8Pixel { r, g, b, a };
    match info.color_type {
        png::ColorType::Rgba => source
            .as_chunks::<4>()
            .0
            .iter()
            .zip(pixels)
            .for_each(|(src, dst)| rgba(dst, [src[0], src[1], src[2], src[3]])),
        png::ColorType::Rgb => source
            .as_chunks::<3>()
            .0
            .iter()
            .zip(pixels)
            .for_each(|(src, dst)| rgba(dst, [src[0], src[1], src[2], 255])),
        png::ColorType::GrayscaleAlpha => source
            .as_chunks::<2>()
            .0
            .iter()
            .zip(pixels)
            .for_each(|(src, dst)| rgba(dst, [src[0], src[0], src[0], src[1]])),
        png::ColorType::Grayscale => source
            .iter()
            .zip(pixels)
            .for_each(|(&gray, dst)| rgba(dst, [gray, gray, gray, 255])),
        png::ColorType::Indexed => return None,
    }
    Some(buffer)
}

/// The logos the website already ships (`web/assets/bench`), for the clients that have one.
fn bundled_logo(id: &str) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let bytes: &[u8] = match id {
        "lunar" => include_bytes!("../../../../web/assets/bench/lunar.png"),
        "dawn" => include_bytes!("../../../../web/assets/bench/dawn.png"),
        "badlion" => include_bytes!("../../../../web/assets/bench/badlion.png"),
        _ => return None,
    };
    decode_png(bytes)
}

fn found(source: &Source) -> Found {
    Found {
        id: source.source.id().to_owned(),
        label: source.label.to_owned(),
        supported: source.supported,
        // The bundled logo first, so the rows look alike; else the client's own icon from this computer.
        // Without either, the page draws a plain game icon.
        logo: bundled_logo(source.source.id())
            .or_else(|| source.icon.as_deref().and_then(decode_logo)),
    }
}

/// The clients to show: one that has an entry (running or finished) or can still change something and was not
/// dismissed.
fn visible_offers(view: &View) -> Vec<&Found> {
    view.sources
        .iter()
        .flatten()
        .filter(|source| {
            let offered = source.supported
                && view
                    .plans
                    .get(&source.id)
                    .is_none_or(|plan| !changed_ids(plan).is_empty());
            view.entries.contains_key(&source.id)
                || (offered && !view.dismissed.contains(&source.id))
        })
        .collect()
}

fn row(source: &Found, entry: Option<&Entry>) -> RowData {
    let (kind, text, summary, can_undo) = match entry {
        Some(Entry::Importing) => (1, offer_text(&source.label), String::new(), false),
        Some(Entry::Done {
            message,
            summary,
            backup,
        }) => (2, message.clone(), summary.clone(), backup.is_some()),
        Some(Entry::Error(message)) => (3, message.clone(), String::new(), false),
        Some(Entry::Undoing) => (4, "Undoing…".to_owned(), String::new(), false),
        Some(Entry::Restored) => (4, "Settings restored".to_owned(), String::new(), false),
        None => (0, offer_text(&source.label), String::new(), false),
    };
    RowData {
        id: source.id.clone(),
        kind,
        text,
        summary,
        logo: source.logo.clone(),
        can_undo,
    }
}

/// Only clients found on this computer get a row; this line says why there is none.
fn empty_text(view: &View, no_rows: bool) -> String {
    match &view.sources {
        None => "Looking for other clients…".to_owned(),
        Some(sources) if sources.is_empty() => "No other clients found.".to_owned(),
        Some(sources) if no_rows => sources
            .iter()
            .find(|source| {
                source.supported
                    && view
                        .plans
                        .get(&source.id)
                        .is_some_and(|plan| plan.items().next().is_none())
            })
            .map_or_else(
                || "Nothing new to import.".to_owned(),
                |source| format!("No saved settings found in {}.", source.label),
            ),
        Some(_) => String::new(),
    }
}

fn shown(view: &View) -> Shown {
    let offers = visible_offers(view);
    let rows: Vec<RowData> = offers
        .iter()
        .map(|source| row(source, view.entries.get(&source.id)))
        .collect();
    let imported = offers
        .iter()
        .any(|source| matches!(view.entries.get(&source.id), Some(Entry::Done { .. })));
    let hint = &view.hint;
    let hint_visible = hint.result.is_some() || (hint.source.is_some() && !hint.closed);
    let (hint_text, hint_kind) = match (&hint.result, &hint.source) {
        (Some((message, true)), _) => (message.clone(), 3),
        (Some((message, false)), _) if hint.backup.is_none() && view.busy => (message.clone(), 1),
        (Some((message, false)), _) => (message.clone(), 2),
        (None, Some(source)) => (offer_text(&source.label), 0),
        (None, None) => (String::new(), 0),
    };
    let (status, status_error) = view.status.clone().unwrap_or_default();
    Shown {
        empty_text: empty_text(view, rows.is_empty()),
        rows,
        status,
        status_error,
        busy: view.busy,
        imported,
        hint_visible,
        hint_text,
        hint_kind,
        hint_undo: hint.backup.is_some(),
    }
}

fn apply(app: &AppWindow, shown: Shown) {
    let state = app.global::<ImportState>();
    let rows: Vec<ImportRow> = shown
        .rows
        .into_iter()
        .map(|row| ImportRow {
            id: row.id.into(),
            kind: row.kind,
            text: row.text.into(),
            summary: row.summary.into(),
            has_logo: row.logo.is_some(),
            logo: row.logo.map(Image::from_rgba8).unwrap_or_default(),
            can_undo: row.can_undo,
        })
        .collect();
    state.set_rows(ModelRc::new(VecModel::from(rows)));
    state.set_empty_text(shown.empty_text.into());
    state.set_status(shown.status.into());
    state.set_status_error(shown.status_error);
    state.set_busy(shown.busy);
    state.set_imported(shown.imported);
    state.set_hint_visible(shown.hint_visible);
    state.set_hint_text(shown.hint_text.into());
    state.set_hint_kind(shown.hint_kind);
    state.set_hint_undo(shown.hint_undo);
}

impl Controller {
    fn render(&self) {
        let shown = shown(&view_of(self));
        let _ = self
            .window
            .upgrade_in_event_loop(move |app| apply(&app, shown));
    }

    fn with_launcher<T>(
        &self,
        work: impl FnOnce(&mut launcher::Launcher) -> Result<T>,
    ) -> Result<T> {
        work(&mut *launcher::lock(&self.launcher)?)
    }

    /// The hint state saved in the preferences, or `Shown` when they cannot be read.
    fn saved_hint(&self) -> HintState {
        self.with_launcher(|launcher| Ok(launcher.import_hint()))
            .unwrap_or(HintState::Shown)
    }

    /// Writes a hint state to the import's own file and to the preferences, like `markImportHint`.
    fn mark_hint(&self, value: HintState) {
        if value != HintState::Shown {
            view_of(self).hint.closed = true;
        }
        let current = self.saved_hint();
        if current == value || current == HintState::Imported || value == HintState::Open {
            return;
        }
        let _ = import::mark_hint(value);
        if let Err(error) =
            self.with_launcher(|launcher| launcher.set_setup_choices(Some(value), false, None))
        {
            eprintln!("Cannot save the import choice: {error:#}");
        }
    }

    /// Looks for other clients and previews each one that can be imported.
    fn load(&self) {
        {
            let mut view = view_of(self);
            if view.busy {
                return;
            }
            view.busy = true;
            if view.sources.is_none() {
                view.status = Some(("Looking for other clients…".into(), false));
            }
        }
        self.render();
        let signed = self.with_launcher(|launcher| launcher.import_player());
        let key = player_key(&signed);
        let player = signed.ok();
        let sources = import::detect();
        let mut plans = HashMap::new();
        if let Some(player) = &player {
            for source in sources.iter().filter(|source| source.supported) {
                if let Ok(plan) = import::preview(source.source.id(), player) {
                    plans.insert(source.source.id().to_owned(), plan);
                }
            }
        }
        {
            let mut view = view_of(self);
            view.sources = Some(sources.iter().map(found).collect());
            view.plans = plans;
            view.player = key;
            view.status = None;
            view.busy = false;
        }
        self.render();
        self.evaluate_hint();
    }

    /// Previews again and re-evaluates the notice when the signed-in player changed since the last load.
    fn reload_for_player(&self) {
        let now = player_key(&self.with_launcher(|launcher| launcher.import_player()));
        {
            let mut view = view_of(self);
            if view.busy || view.sources.is_none() || !player_changed(&view.player, &now) {
                return;
            }
            if view.hint.result.is_none() && !view.hint.closed {
                view.hint.source = None;
            }
        }
        self.load();
    }

    /// The notice above the Play scene: the first client that can be imported and would change something.
    fn evaluate_hint(&self) {
        let candidate = {
            let mut view = view_of(self);
            let hint = &view.hint;
            if hint.source.is_some() || hint.closed || hint.checking {
                return;
            }
            let found: Vec<&Found> = view
                .sources
                .iter()
                .flatten()
                .filter(|source| source.supported)
                .collect();
            let candidate = found
                .iter()
                .find(|source| source.id != "vanilla")
                .or(found.first())
                .map(|source| (*source).clone());
            if candidate.is_some() {
                view.hint.checking = true;
            }
            candidate
        };
        let Some(candidate) = candidate else {
            return;
        };
        let open = self.saved_hint() == HintState::Open;
        if open {
            let changes = view_of(self)
                .plans
                .get(&candidate.id)
                .is_some_and(|plan| !changed_ids(plan).is_empty());
            let saved = import::hint();
            if saved != HintState::Open {
                self.mark_hint(saved);
            } else if changes {
                view_of(self).hint.source = Some(candidate);
            }
        }
        view_of(self).hint.checking = false;
        self.render_hint();
    }

    /// Renders the hint and records that it was shown, once.
    fn render_hint(&self) {
        let first = {
            let mut view = view_of(self);
            let showing =
                view.hint.source.is_some() && !view.hint.closed && view.hint.result.is_none();
            let first = showing && !view.hint.shown;
            if first {
                view.hint.shown = true;
            }
            first
        };
        if first {
            self.mark_hint(HintState::Shown);
        }
        self.render();
    }

    /// First start: offers the import dialog when something can be imported, then goes on to Quick setup.
    fn first_run(&self) {
        let offer = self.saved_hint() == HintState::Open
            && import::hint() == HintState::Open
            && !visible_offers(&view_of(self)).is_empty();
        if offer {
            {
                let mut view = view_of(self);
                view.hint.closed = true;
                view.welcome = true;
            }
            self.render();
            let _ = self.window.upgrade_in_event_loop(|app| {
                app.global::<ImportState>().set_dialog_open(true);
            });
        } else {
            super::quick_setup::first_run_reached();
        }
    }

    fn close_dialog(&self) {
        let _ = self.window.upgrade_in_event_loop(|app| {
            app.global::<ImportState>().set_dialog_open(false);
        });
        let welcome = std::mem::take(&mut view_of(self).welcome);
        if welcome {
            self.mark_hint(HintState::Dismissed);
            self.render();
            super::quick_setup::first_run_reached();
        }
    }

    fn later(&self, id: &str) {
        let close = {
            let mut view = view_of(self);
            view.dismissed.insert(id.to_owned());
            view.welcome && visible_offers(&view).is_empty()
        };
        self.mark_hint(HintState::Dismissed);
        self.render();
        if close {
            self.close_dialog();
        }
    }

    /// Previews and applies one client's settings. `None` when another import is running.
    fn run_import(&self, id: &str) -> Option<Outcome> {
        {
            let mut view = view_of(self);
            if view.busy {
                return None;
            }
            view.busy = true;
            view.status = None;
            view.entries.insert(id.to_owned(), Entry::Importing);
        }
        self.render();
        let outcome = self.import_steps(id);
        {
            let mut view = view_of(self);
            view.busy = false;
            let entry = match &outcome {
                Ok((message, summary, backup)) => Entry::Done {
                    message: message.clone(),
                    summary: summary.clone(),
                    backup: backup.clone(),
                },
                Err(message) => Entry::Error(message.clone()),
            };
            view.entries.insert(id.to_owned(), entry);
        }
        if matches!(&outcome, Ok((_, _, Some(_)))) {
            self.mark_hint(HintState::Imported);
        }
        self.render_hint();
        Some(match outcome {
            Ok((message, _, backup)) => Outcome {
                message,
                error: false,
                backup,
            },
            Err(message) => Outcome {
                message,
                error: true,
                backup: None,
            },
        })
    }

    #[allow(clippy::type_complexity)]
    fn import_steps(
        &self,
        id: &str,
    ) -> std::result::Result<(String, String, Option<Backup>), String> {
        let player = self
            .with_launcher(|launcher| launcher.import_player())
            .map_err(|error| error_message(&format!("{error:#}")))?;
        let plan = import::preview(id, &player).map_err(|error| error_message(&error))?;
        let selected = changed_ids(&plan);
        if selected.is_empty() {
            return Ok((
                "Nothing to import. Your settings already match.".into(),
                String::new(),
                None,
            ));
        }
        let running = self
            .with_launcher(|launcher| launcher.begin_import())
            .map_err(|error| error_message(&format!("{error:#}")))?;
        let result = import::apply(id, &selected, &player, running);
        let _ = self.with_launcher(|launcher| {
            launcher.end_import();
            Ok(())
        });
        let applied = result.map_err(|error| error_message(&error))?;
        let message = if applied.applied.is_empty() {
            "Nothing changed. Your settings already match.".to_owned()
        } else {
            imported_message(plan.label, applied.applied.len())
        };
        Ok((
            message,
            group_summary(&plan, &applied.applied),
            applied.backup,
        ))
    }

    /// Restores a backup, then looks for clients again. `None` when another import is running.
    fn run_undo(self: &Arc<Self>, backup: &Backup, id: Option<&str>) -> Option<Outcome> {
        let previous = {
            let mut view = view_of(self);
            if view.busy {
                return None;
            }
            view.busy = true;
            view.status = None;
            id.and_then(|id| view.entries.insert(id.to_owned(), Entry::Undoing))
        };
        self.render();
        let result = self.undo_steps(&backup.id);
        let error = result.is_err();
        let message = match result {
            Ok(()) => "Settings restored".to_owned(),
            Err(message) => message,
        };
        {
            let mut view = view_of(self);
            view.busy = false;
            if error {
                view.status = Some((message.clone(), true));
                if let Some(id) = id {
                    match previous {
                        Some(entry) => view.entries.insert(id.to_owned(), entry),
                        None => view.entries.remove(id),
                    };
                }
            } else if let Some(id) = id {
                view.entries.insert(id.to_owned(), Entry::Restored);
            }
        }
        self.render();
        if error {
            return Some(Outcome {
                message,
                error,
                backup: None,
            });
        }
        if let Some(id) = id {
            self.clear_restored_later(id);
        }
        self.load();
        Some(Outcome {
            message,
            error,
            backup: None,
        })
    }

    fn undo_steps(&self, backup_id: &str) -> std::result::Result<(), String> {
        let running = self
            .with_launcher(|launcher| launcher.begin_import())
            .map_err(|error| error_message(&format!("{error:#}")))?;
        let result = import::undo(backup_id, running);
        let _ = self.with_launcher(|launcher| {
            launcher.end_import();
            Ok(())
        });
        result.map(drop).map_err(|error| error_message(&error))
    }

    /// "Settings restored" stays for four seconds, then the row goes back to what the next scan finds.
    fn clear_restored_later(self: &Arc<Self>, id: &str) {
        let controller = self.clone();
        let id = id.to_owned();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(4));
            let cleared = {
                let mut view = view_of(&controller);
                matches!(view.entries.get(&id), Some(Entry::Restored))
                    && view.entries.remove(&id).is_some()
            };
            if cleared {
                controller.render();
            }
        });
    }

    fn hint_import(&self) {
        let Some(source) = view_of(self).hint.source.clone() else {
            return;
        };
        self.mark_hint(HintState::Dismissed);
        self.show_hint_result(Some(("Importing…".into(), false)), None);
        let outcome = self.run_import(&source.id).unwrap_or(Outcome {
            message: "Another import is still running. Wait for it to finish.".into(),
            error: true,
            backup: None,
        });
        self.show_hint_result(Some((outcome.message, outcome.error)), outcome.backup);
    }

    fn hint_undo(self: &Arc<Self>) {
        let (backup, source) = {
            let view = view_of(self);
            (
                view.hint.backup.clone(),
                view.hint.source.as_ref().map(|source| source.id.clone()),
            )
        };
        let Some(backup) = backup else {
            return;
        };
        self.show_hint_result(Some(("Undoing…".into(), false)), Some(backup.clone()));
        let outcome = self
            .run_undo(&backup, source.as_deref())
            .unwrap_or(Outcome {
                message: "Another import is still running. Wait for it to finish.".into(),
                error: true,
                backup: None,
            });
        let keep = outcome.error.then_some(backup);
        self.show_hint_result(Some((outcome.message, outcome.error)), keep);
    }

    fn hint_dismiss(&self) {
        {
            let mut view = view_of(self);
            view.hint.result = None;
            view.hint.backup = None;
        }
        self.mark_hint(HintState::Dismissed);
        self.render();
    }

    fn show_hint_result(&self, result: Option<(String, bool)>, backup: Option<Backup>) {
        {
            let mut view = view_of(self);
            view.hint.result = result;
            view.hint.backup = backup;
        }
        self.render();
    }
}

fn fixture_found(id: &str, label: &str) -> Found {
    Found {
        id: id.into(),
        label: label.into(),
        supported: true,
        logo: bundled_logo(id),
    }
}

/// The list in Settings -> Import for the screenshot mode: two clients found, or none.
pub fn list_fixture(app: &AppWindow, found: bool) {
    let sources = if found {
        vec![
            fixture_found("lunar", "Lunar Client"),
            fixture_found("badlion", "Badlion Client"),
        ]
    } else {
        Vec::new()
    };
    let view = View {
        sources: Some(sources),
        ..View::default()
    };
    apply(app, shown(&view));
}

/// Puts the import into a fixed state for the screenshot mode: `import-dialog`, `import-importing`,
/// `import-done`, `import-error`, `import-empty` or `import-hint`.
pub fn fixture(app: &AppWindow, name: &str) -> Result<()> {
    let mut view = View {
        sources: Some(vec![
            fixture_found("lunar", "Lunar Client"),
            fixture_found("dawn", "Dawn Client"),
            fixture_found("badlion", "Badlion Client"),
            fixture_found("vanilla", "Minecraft Launcher"),
        ]),
        ..View::default()
    };
    let mut dialog = true;
    match name {
        "import-dialog" => {}
        "import-importing" => {
            view.busy = true;
            view.entries.insert("lunar".into(), Entry::Importing);
        }
        "import-done" => {
            view.entries.insert(
                "lunar".into(),
                Entry::Done {
                    message: imported_message("Lunar Client", 14),
                    summary: "Video 6 · Controls 5 · Servers 3".into(),
                    backup: Some(Backup {
                        id: "backup".into(),
                        source: "lunar".into(),
                        label: "Lunar Client".into(),
                        profile: None,
                        created: String::new(),
                        files: Vec::new(),
                        items: Vec::new(),
                    }),
                },
            );
        }
        "import-error" => {
            view.entries
                .insert("lunar".into(), Entry::Error("Close the game first.".into()));
        }
        "import-empty" => view.sources = Some(Vec::new()),
        "import-hint" => {
            view.hint.source = view.sources.as_ref().and_then(|list| list.first().cloned());
            dialog = false;
        }
        other => bail!("unknown import state {other}"),
    }
    apply(app, shown(&view));
    app.global::<ImportState>().set_dialog_open(dialog);
    app.set_page(Page::Play);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan_less_view() -> View {
        View {
            sources: Some(vec![
                fixture_found("lunar", "Lunar Client"),
                fixture_found("dawn", "Dawn"),
            ]),
            ..View::default()
        }
    }

    #[test]
    fn a_dismissed_client_is_hidden_until_it_has_an_entry() {
        let mut view = plan_less_view();
        assert_eq!(visible_offers(&view).len(), 2);
        view.dismissed.insert("lunar".into());
        assert_eq!(visible_offers(&view).len(), 1);
        view.entries.insert("lunar".into(), Entry::Restored);
        assert_eq!(visible_offers(&view).len(), 2);
    }

    #[test]
    fn a_new_sign_in_or_switch_changes_the_player_key() {
        let signed_out: Result<mako_import::Player> = Err(anyhow::anyhow!("signed out"));
        let alex = Ok(mako_import::Player {
            uuid: Some("1".into()),
            name: "Alex".into(),
        });
        let steve = Ok(mako_import::Player {
            uuid: Some("2".into()),
            name: "Steve".into(),
        });
        assert_eq!(player_key(&signed_out), None);
        assert!(player_changed(&player_key(&signed_out), &player_key(&alex)));
        assert!(player_changed(&player_key(&alex), &player_key(&steve)));
        assert!(!player_changed(&player_key(&alex), &player_key(&alex)));
    }

    #[test]
    fn an_unsupported_client_is_never_offered() {
        let mut view = plan_less_view();
        if let Some(sources) = view.sources.as_mut() {
            sources[0].supported = false;
        }
        let offers = visible_offers(&view);
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0].id, "dawn");
    }

    #[test]
    fn rows_follow_the_entry() {
        let view = plan_less_view();
        let source = &view.sources.as_ref().map(|list| list[0].clone());
        let Some(source) = source else {
            panic!("no source");
        };
        assert_eq!(row(source, None).kind, 0);
        assert_eq!(row(source, Some(&Entry::Importing)).kind, 1);
        assert_eq!(row(source, Some(&Entry::Error("x".into()))).kind, 3);
        assert_eq!(
            row(source, Some(&Entry::Restored)).text,
            "Settings restored"
        );
    }

    #[test]
    fn the_hint_shows_an_offer_then_the_result() {
        let mut view = plan_less_view();
        assert!(!shown(&view).hint_visible);
        view.hint.source = view.sources.as_ref().map(|list| list[0].clone());
        let offer = shown(&view);
        assert!(offer.hint_visible && offer.hint_kind == 0);
        view.hint.closed = true;
        assert!(!shown(&view).hint_visible);
        view.hint.result = Some(("Imported 2 settings from Lunar Client".into(), false));
        let done = shown(&view);
        assert!(done.hint_visible && done.hint_kind == 2 && !done.hint_undo);
        view.hint.result = Some(("Close the game first.".into(), true));
        assert_eq!(shown(&view).hint_kind, 3);
    }

    #[test]
    fn no_clients_found_says_so() {
        let mut view = View::default();
        assert_eq!(shown(&view).empty_text, "Looking for other clients…");
        view.sources = Some(Vec::new());
        assert_eq!(shown(&view).empty_text, "No other clients found.");
        view.sources = Some(vec![fixture_found("lunar", "Lunar Client")]);
        assert_eq!(shown(&view).empty_text, "");
        view.dismissed.insert("lunar".into());
        assert_eq!(shown(&view).empty_text, "Nothing new to import.");
    }

    #[test]
    fn a_client_without_saved_settings_is_named() {
        let report = mako_import::ImportReport {
            client: mako_import::Client::Dawn,
            profile: None,
            minecraft_version: None,
            option_lines: Vec::new(),
            mod_changes: Vec::new(),
            sounds: Vec::new(),
            servers: Vec::new(),
            unmapped: Vec::new(),
            packs: Vec::new(),
            pack_dirs: Default::default(),
        };
        let player = mako_import::Player {
            uuid: None,
            name: "Alex".into(),
        };
        let dir = std::env::temp_dir().join("mako-import-no-settings");
        let Ok(plan) = mako_import::preview(&report, &dir, &player) else {
            panic!("no plan");
        };
        let mut view = View {
            sources: Some(vec![fixture_found("dawn", "Dawn")]),
            ..View::default()
        };
        view.plans.insert("dawn".into(), plan);
        assert_eq!(shown(&view).empty_text, "No saved settings found in Dawn.");
    }

    #[test]
    fn a_missing_logo_stays_none() {
        assert!(decode_logo("data:image/png;base64,AQID").is_none());
        assert!(decode_logo("nope").is_none());
    }

    #[test]
    fn a_small_png_decodes() {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let Ok(mut writer) = encoder.write_header() else {
                panic!("png header");
            };
            assert!(
                writer
                    .write_image_data(&[255, 0, 0, 255, 0, 255, 0, 128])
                    .is_ok()
            );
        }
        let url = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        let Some(buffer) = decode_logo(&url) else {
            panic!("logo not decoded");
        };
        assert_eq!((buffer.width(), buffer.height()), (2, 1));
        assert_eq!(buffer.as_slice()[1].g, 255);
        assert_eq!(buffer.as_slice()[1].a, 128);
    }
}
