//! The Packs page: resource packs for the chosen version from Modrinth. The rules follow the Packs section of
//! `launcher/app.js`; every request, the download from cdn.modrinth.com, the SHA-512 check and the
//! `modrinth-packs.json` manifest are the core crate's `packs` module.
//!
//! Every request runs on a worker thread and its result goes to the event loop. Icons load on their own threads
//! and are cached (see `listing.rs`).

mod logic;

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use mako_launcher_core::download::GameFiles;
use mako_launcher_core::packs::{self, InstalledPack, Places};
use mako_launcher_core::versions;
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel, Weak};

use super::listing::{self, Icons};
use crate::launcher::{self, Handle};
use crate::messages;
use crate::ui::{AppWindow, ListRow, Messages, PacksState, RowTag};
use logic::{Card, View};

const PROGRESS_TIME: Duration = Duration::from_secs(60);

pub const NAME: &str = "packs";

/// How long the search text rests before the search runs.
const SEARCH_DELAY: Duration = Duration::from_millis(350);

struct Controller {
    launcher: Handle,
    window: Weak<AppWindow>,
    data: Mutex<Data>,
    busy: AtomicBool,
    /// Numbers the searches; an answer is used only if no newer search was started.
    request: AtomicU64,
    icons: Arc<Icons>,
}

#[derive(Default)]
struct Data {
    view: Option<View>,
    /// The cards on screen, in the order of the rows: the buttons name a row by its position.
    shown: Vec<Card>,
    /// The offset of the newest search.
    offset: u32,
    version: &'static str,
}

/// Connects the page to the launcher state. Call once, on the main thread, before the event loop starts.
pub fn attach(app: &AppWindow, launcher: Handle) {
    let window = app.as_weak();
    let icons = Icons::start(move |icons| {
        let _ = window.upgrade_in_event_loop(move |app| {
            listing::apply(&app.global::<PacksState>().get_rows(), &icons);
        });
    });
    let controller = Arc::new(Controller {
        launcher,
        window: app.as_weak(),
        data: Mutex::new(Data::default()),
        busy: AtomicBool::new(false),
        request: AtomicU64::new(0),
        icons,
    });
    let state = app.global::<PacksState>();
    state.on_opened({
        let controller = controller.clone();
        move || controller.opened()
    });
    state.on_query_edited({
        let controller = controller.clone();
        let timer = slint::Timer::default();
        move || {
            let controller = controller.clone();
            timer.start(slint::TimerMode::SingleShot, SEARCH_DELAY, move || {
                controller.search(0)
            });
        }
    });
    state.on_sort_changed({
        let controller = controller.clone();
        move || controller.search(0)
    });
    state.on_show_changed({
        let controller = controller.clone();
        move || controller.render_from_window()
    });
    state.on_previous({
        let controller = controller.clone();
        move || controller.page(false)
    });
    state.on_next({
        let controller = controller.clone();
        move || controller.page(true)
    });
    state.on_action({
        let controller = controller.clone();
        move |index| controller.act(usize::try_from(index).unwrap_or(usize::MAX))
    });
}

impl Controller {
    /// The first time the page opens it searches; after that it keeps what it has.
    fn opened(self: &Arc<Self>) {
        let version = self.game_version();
        if let Some(app) = self.window.upgrade() {
            app.global::<PacksState>().set_game_version(version.into());
        }
        let offset = match self.data.lock() {
            Ok(data) if data.view.is_none() => data.offset,
            Ok(data) if data.version != version => 0,
            _ => return,
        };
        self.search(offset);
    }

    fn page(self: &Arc<Self>, forward: bool) {
        let offset = self.data.lock().ok().and_then(|data| {
            data.view.as_ref().map(|view| {
                let info = logic::page_info(view);
                if forward {
                    info.next_offset
                } else {
                    info.prev_offset
                }
            })
        });
        if let Some(offset) = offset {
            self.search(offset);
        }
    }

    /// Searches Modrinth in the background and shows the answer, unless a newer search was started meanwhile.
    /// Main thread: it reads the search box and the sort.
    fn search(self: &Arc<Self>, offset: u32) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let state = app.global::<PacksState>();
        let query = state.get_query().to_string();
        let sort = logic::sort_for(state.get_sort_index());
        let request = self.request.fetch_add(1, Ordering::SeqCst) + 1;
        let version = self.game_version();
        if let Ok(mut data) = self.data.lock() {
            data.offset = offset;
            data.version = version;
        }
        let controller = self.clone();
        std::thread::spawn(move || {
            let view = controller.run_search(&query, sort, offset);
            if controller.request.load(Ordering::SeqCst) != request {
                return;
            }
            if let Ok(mut data) = controller.data.lock() {
                data.view = Some(view);
            }
            let again = controller.clone();
            let _ = controller
                .window
                .upgrade_in_event_loop(move |app| again.render(&app));
        });
    }

    fn run_search(&self, query: &str, sort: &str, offset: u32) -> View {
        let places = self.places();
        match packs::Http::new() {
            Ok(http) => View::from_page(packs::search(&http, &places, query, sort, offset)),
            Err(_) => View::failed(offset, self.installed_packs()),
        }
    }

    fn installed_packs(&self) -> Vec<InstalledPack> {
        self.data
            .lock()
            .ok()
            .and_then(|data| data.view.as_ref().map(|view| view.installed.clone()))
            .unwrap_or_default()
    }

    fn places(&self) -> Places {
        let own_dir = launcher::lock(&self.launcher)
            .map(|launcher| launcher.minecraft_dir())
            .unwrap_or_default();
        resolve_pack_places(&own_dir, self.game_version())
    }

    fn game_version(&self) -> &'static str {
        launcher::lock(&self.launcher)
            .ok()
            .and_then(|launcher| versions::playable(&launcher.game_version()))
            .map_or(versions::DEFAULT, |version| version.id)
    }

    fn render_from_window(&self) {
        if let Some(app) = self.window.upgrade() {
            self.render(&app);
        }
    }

    fn render(&self, app: &AppWindow) {
        let Ok(mut data) = self.data.lock() else {
            return;
        };
        let shown = match data.view.as_ref() {
            Some(view) => show(app, view, Some(&self.icons)),
            None => return,
        };
        data.shown = shown;
    }

    fn act(self: &Arc<Self>, index: usize) {
        if self.busy.load(Ordering::SeqCst) {
            return;
        }
        let Some(card) = self
            .data
            .lock()
            .ok()
            .and_then(|data| data.shown.get(index).cloned())
        else {
            return;
        };
        if logic::is_installed(&card) {
            self.task(move |places| {
                packs::remove(places, &card.id)?;
                Ok(format!("{} removed.", card.title))
            });
            return;
        }
        if let Some(app) = self.window.upgrade() {
            let rows = app.global::<PacksState>().get_rows();
            if let Some(mut row) = rows.row_data(index) {
                row.action_label = "Installing...".into();
                rows.set_row_data(index, row);
            }
        }
        let window = self.window.clone();
        self.task(move |places| {
            let title = card.title.clone();
            let shown = Cell::new(u64::MAX);
            let http = packs::Http::new()?.reporting(move |done, total| {
                let Some(percent) = (done * 100).checked_div(total) else {
                    return;
                };
                if shown.replace(percent) != percent {
                    let size = total.div_ceil(1024 * 1024);
                    messages::post(
                        &window,
                        &format!("Downloading {title}: {percent}% of {size} MB"),
                        PROGRESS_TIME,
                    );
                }
            });
            let file = packs::install(&http, places, &card.id, &card.title, &card.license_id)?;
            Ok(format!(
                "{file} installed. Turn it on in the game under Options, Resource Packs."
            ))
        });
    }

    /// Runs one change (install, remove) off the UI thread, one at a time, then searches again.
    fn task(self: &Arc<Self>, work: impl FnOnce(&Places) -> Result<String> + Send + 'static) {
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let controller = self.clone();
        let _ = self
            .window
            .upgrade_in_event_loop(|app| app.global::<PacksState>().set_busy(true));
        std::thread::spawn(move || {
            match work(&controller.places()) {
                Ok(message) => {
                    messages::post(&controller.window, &message, messages::TIME);
                    let again = controller.clone();
                    let offset = controller.data.lock().map_or(0, |data| data.offset);
                    let _ = controller
                        .window
                        .upgrade_in_event_loop(move |_| again.search(offset));
                }
                Err(error) => {
                    messages::post(
                        &controller.window,
                        &format!("{error:#}"),
                        messages::ERROR_TIME,
                    );
                    // The button said "Installing..."; show the rows as they are.
                    let again = controller.clone();
                    let _ = controller
                        .window
                        .upgrade_in_event_loop(move |app| again.render(&app));
                }
            }
            controller.busy.store(false, Ordering::SeqCst);
            let _ = controller
                .window
                .upgrade_in_event_loop(|app| app.global::<PacksState>().set_busy(false));
        });
    }
}

/// The launcher's pack record sits beside its own Minecraft folder; packs go where the game will read them.
fn resolve_pack_places(own_dir: &Path, version: &'static str) -> Places {
    let game_dir: PathBuf = match launcher::resolve_game_files(own_dir, version) {
        GameFiles::Existing => mako_assets::MinecraftDir::locate()
            .map(|dir| dir.root().to_path_buf())
            .unwrap_or_else(|_| own_dir.to_path_buf()),
        GameFiles::Own(dir) => dir,
        GameFiles::Missing => own_dir.to_path_buf(),
    };
    Places {
        manifest: own_dir.with_file_name("modrinth-packs.json"),
        pack_dir: mako_assets::MinecraftDir::at(game_dir).resource_pack_dir(),
        game_version: version,
    }
}

/// Puts a search result on the page and returns the cards in the order of the rows.
fn show(app: &AppWindow, view: &View, icons: Option<&Icons>) -> Vec<Card> {
    let state = app.global::<PacksState>();
    let installed_view = state.get_show_index() == 1;
    let query = state.get_query();
    let cards = logic::cards_for(view, installed_view);
    let rows: Vec<ListRow> = cards.iter().map(|card| row(card, icons)).collect();
    state.set_rows(ModelRc::new(VecModel::from(rows)));
    state.set_count_text(
        logic::count_text(view, installed_view, state.get_game_version().as_str()).into(),
    );
    state.set_note(
        logic::empty_note(view, installed_view, query.as_str())
            .unwrap_or_default()
            .into(),
    );
    state.set_search_enabled(!installed_view);
    let info = logic::page_info(view);
    state.set_pager_visible(!installed_view && info.pages > 1);
    state.set_page_text(logic::page_text(view).into());
    state.set_has_prev(info.has_prev);
    state.set_has_next(info.has_next);
    cards
}

fn row(card: &Card, icons: Option<&Icons>) -> ListRow {
    let installed = logic::is_installed(card);
    let mut tags = vec![RowTag {
        label: logic::license_text(card).into(),
        title: card.license_id.as_str().into(),
        category: false,
    }];
    if let Some(downloads) = card.downloads {
        tags.push(RowTag {
            label: logic::downloads_text(downloads).into(),
            title: SharedString::new(),
            category: false,
        });
    }
    let by = if card.author.is_empty() {
        String::new()
    } else {
        format!("by {}", card.author)
    };
    let mut row = ListRow {
        title: card.title.as_str().into(),
        by: by.into(),
        summary: card.description.as_str().into(),
        tags: ModelRc::new(VecModel::from(tags)),
        state_text: logic::installed_text(card).into(),
        state_kind: 1,
        action_label: if installed { "Remove" } else { "Install" }.into(),
        action_enabled: true,
        action_accent: !installed,
        letter: listing::letter(if card.title.is_empty() {
            "?"
        } else {
            &card.title
        })
        .into(),
        icon: Image::default(),
        has_icon: false,
        icon_key: SharedString::new(),
    };
    if let Some(url) = &card.icon_url {
        if let Some(icons) = icons
            && let Some(pixels) = icons.get(url, || {
                let url = url.clone();
                listing::job(move || packs::icon(&packs::Http::new().ok()?, &url))
            })
        {
            row.icon = Image::from_rgba8(pixels);
            row.has_icon = true;
        }
        row.icon_key = url.as_str().into();
    }
    row
}

/// Puts the page into a fixed state for the screenshot mode.
pub fn fixture(app: &AppWindow, name: &str) -> Result<()> {
    let card = |id: &str,
                title: &str,
                author: &str,
                text: &str,
                downloads: u64,
                license: &str,
                license_id: &str| Card {
        id: id.into(),
        title: title.into(),
        author: author.into(),
        description: text.into(),
        downloads: Some(downloads),
        license: license.into(),
        license_id: license_id.into(),
        icon_url: None,
        installed: None,
    };
    let mut faithful = card(
        "faithful",
        "Faithful 32x",
        "faithful",
        "A higher-resolution take on the default look.",
        2_400_000,
        "All rights reserved",
        "LicenseRef-All-Rights-Reserved",
    );
    faithful.installed = Some("Faithful 32x.zip".into());
    let clean = card(
        "clean-pvp",
        "Clean PvP",
        "someone",
        "Short swords and clear particles.",
        18_200,
        "CC BY-NC-SA 4.0",
        "CC-BY-NC-SA-4.0",
    );
    let mut view = View {
        unavailable: false,
        packs: vec![faithful, clean],
        total: 42,
        offset: 0,
        limit: 20,
        installed: vec![InstalledPack {
            id: "faithful".into(),
            title: "Faithful 32x".into(),
            file: "Faithful 32x.zip".into(),
            dir: PathBuf::new(),
            version: "1.8.9".into(),
            license: "All rights reserved".into(),
            license_id: "LicenseRef-All-Rights-Reserved".into(),
        }],
    };
    let state = app.global::<PacksState>();
    match name {
        "list" => {}
        "installed" => state.set_show_index(1),
        "offline" => {
            view.unavailable = true;
            view.packs.clear();
            view.total = 0;
        }
        "empty" => {
            view.packs.clear();
            view.total = 0;
            view.installed.clear();
        }
        "toast" => app
            .global::<Messages>()
            .set_toast("Faithful 32x removed.".into()),
        other => anyhow::bail!(
            "unknown packs state {other}, use one of list, installed, offline, empty, toast"
        ),
    }
    show(app, &view, None);
    Ok(())
}
