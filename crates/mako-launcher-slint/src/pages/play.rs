//! The Play page: wires the Slint `PlayState` to the launcher state.
//!
//! Slint's event loop stays on the main thread. Every action that can block (starting the client, saving a
//! preference, the sign-in check) runs on a worker thread and sends its result back with `upgrade_in_event_loop`.

mod accounts;
mod files;
mod model;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use mako_launcher_core::account;
use mako_launcher_core::download::Progress;
use mako_launcher_core::process::{self, Session, WindowControl};
use mako_launcher_core::versions;
use slint::{ComponentHandle, Image, ModelRc, VecModel, Weak};

use super::{awake, listing};
use crate::launcher::{self, Files, Handle, Snapshot};
use crate::messages;
use crate::ui::{AccountState, AppWindow, LaunchPhase, Messages, Page, PlayState, VersionCard};
use model::{Model, Pending, Phase, Ui};

pub const NAME: &str = "play";

const POLL: Duration = Duration::from_millis(500);
/// Twice the size of a version card, for screens with 200 percent scaling.
const PICTURE_SIDE: u32 = 1080;

pub fn init(_app: &AppWindow) {}

/// The launcher window as `process::close_until_exit` sees it: hidden while the game runs, shown again when it
/// exits. Hiding destroys the native window and its GL context; the event loop keeps running.
pub struct Window(pub Weak<AppWindow>);

impl WindowControl for Window {
    fn close(&self) {
        let _ = self.0.upgrade_in_event_loop(|app| hide(&app));
    }

    fn show(&self) {
        GAME_WATCHED.store(false, Ordering::SeqCst);
        let _ = self.0.upgrade_in_event_loop(|app| show(&app));
    }
}

pub fn hide(app: &AppWindow) {
    app.global::<PlayState>().set_scene_awake(false);
    if app.hide().is_ok() {
        awake::set_hidden(true);
        if awake::idle_pause() {
            crate::ui_sound::window_hidden(true);
        }
    }
}

/// Shows the window again and puts it in front.
pub fn show(app: &AppWindow) {
    awake::set_hidden(false);
    crate::ui_sound::window_hidden(false);
    crate::appearance::game_exited();
    app.global::<PlayState>().set_scene_awake(true);
    // After a game not every system tells the window that it has the focus.
    warm_sign_in();
    #[cfg(target_os = "macos")]
    crate::macos::unhide_app();
    if app.show().is_ok() {
        crate::front::raise(app);
    }
}

/// Puts the window in front when a sign-in comes back from the browser, unless the player is in the game by then.
/// Any thread but the one that holds the launcher's lock.
pub fn return_from_browser(window: &Weak<AppWindow>, launcher: &Handle) {
    let playing = launcher::lock(launcher).is_ok_and(|mut launcher| launcher.busy());
    if !playing {
        let _ = window.upgrade_in_event_loop(|app| show(&app));
    }
}

/// Whether a thread waits for the running game to end and then decides about the window.
static GAME_WATCHED: AtomicBool = AtomicBool::new(false);

/// The player closed the launcher while the game runs. With "Launcher while playing: keep open" nothing else waits
/// for the game, and the launcher would stay as a process nobody sees. It ends with the game, or comes back when
/// the game crashed.
pub fn closed_during_play(window: Weak<AppWindow>, launcher: Handle) {
    if GAME_WATCHED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let ended_well = launcher::wait_for_game(&launcher, POLL);
        GAME_WATCHED.store(false, Ordering::SeqCst);
        let _ = window.upgrade_in_event_loop(move |app| {
            // The player has opened the window again since then.
            if !awake::hidden() {
                return;
            }
            if ended_well {
                let _ = slint::quit_event_loop();
            } else {
                show(&app);
            }
        });
    });
}

static CONTROLLER: OnceLock<Arc<Controller>> = OnceLock::new();

/// Starts the game from another page with the Play page's steps: game files first, sign-in first when nobody is
/// signed in, then the start itself. Does nothing when the Play button would be disabled.
pub fn launch(start: process::Start) {
    if let Some(controller) = CONTROLLER.get()
        && controller.can_launch()
    {
        controller.launch(start);
    }
}

/// Checks the sign-in again in the background when the last check is a few minutes old, so that Play does not have
/// to wait for it. Called each time the player comes to the launcher.
pub fn warm_sign_in() {
    let Some(controller) = CONTROLLER.get() else {
        return;
    };
    let launcher = controller.launcher.clone();
    std::thread::spawn(move || {
        let accounts = launcher::lock(&launcher).map(|launcher| launcher.accounts());
        if let Ok(accounts) = accounts {
            accounts.warm_session();
        }
    });
}

fn keep_sign_in_warm(launcher: Handle) {
    std::thread::spawn(move || {
        loop {
            awake::wait(account::KEEP_WARM_EVERY);
            let accounts = launcher::lock(&launcher).map(|launcher| launcher.accounts());
            if let Ok(accounts) = accounts {
                accounts.keep_session_warm();
            }
        }
    });
}

/// Play was pressed and the files were missing: the game starts when the download finishes.
#[derive(Default)]
struct Wish {
    start: Option<process::Start>,
    downloaded: bool,
}

struct Controller {
    launcher: Handle,
    window: Weak<AppWindow>,
    ui: Mutex<Ui>,
    last: Mutex<Option<Snapshot>>,
    shown: Mutex<Option<Model>>,
    speed: Mutex<files::Speed>,
    wish: Mutex<Wish>,
    /// The last start the player asked for. A sign-in or a new try of the download goes on with it.
    asked: Mutex<process::Start>,
}

/// Connects the page to the launcher state. Call once, on the main thread, before the event loop starts.
pub fn attach(app: &AppWindow, launcher: Handle) {
    let controller = Arc::new(Controller {
        launcher,
        window: app.as_weak(),
        ui: Mutex::new(Ui::default()),
        last: Mutex::new(None),
        shown: Mutex::new(None),
        speed: Mutex::new(files::Speed::default()),
        wish: Mutex::new(Wish::default()),
        asked: Mutex::new(process::Start::Multiplayer),
    });
    let _ = CONTROLLER.set(controller.clone());
    crate::theme_particles::watch_awake(app);
    let state = app.global::<PlayState>();
    state.on_launch({
        let controller = controller.clone();
        move || controller.launch(process::Start::Multiplayer)
    });
    state.on_stop({
        let controller = controller.clone();
        move || controller.stop()
    });
    state.on_pick_version({
        let controller = controller.clone();
        move |id| controller.pick_version(id.as_str().to_owned())
    });
    state.on_choose_version({
        let launcher = controller.launcher.clone();
        move || launcher::refresh_offers(&launcher)
    });
    state.on_leave_safe_mode({
        let controller = controller.clone();
        move || controller.leave_safe_mode()
    });
    state.on_recheck_beta({
        let controller = controller.clone();
        move || controller.recheck_beta()
    });
    state.on_open_settings({
        let window = app.as_weak();
        move || {
            if let Some(app) = window.upgrade() {
                app.set_page(Page::Settings);
            }
        }
    });
    state.on_cancel_download({
        let controller = controller.clone();
        move || controller.cancel_download()
    });
    state.on_retry_download({
        let controller = controller.clone();
        move || {
            if controller.can_launch() {
                controller.resume_launch();
            }
        }
    });
    accounts::attach(&controller, app);
    launcher::refresh_offers(&controller.launcher);
    controller.watch();
    keep_sign_in_warm(controller.launcher.clone());
}

impl Controller {
    /// Reads the state twice a second and shows what changed. This is also how a game that ends, crashes or is
    /// stopped by the player reaches the page.
    fn watch(self: &Arc<Self>) {
        let controller = self.clone();
        std::thread::spawn(move || {
            loop {
                controller.refresh();
                awake::wait(POLL);
            }
        });
    }

    fn update(self: &Arc<Self>, snapshot: Snapshot) {
        let before = self
            .last
            .lock()
            .ok()
            .and_then(|mut last| last.replace(snapshot.clone()));
        let speed = self.speed.lock().map_or(0.0, |mut speed| {
            speed.update(&snapshot.files.progress, Instant::now())
        });
        if let Ok(mut ui) = self.ui.lock() {
            ui.files_speed = speed as u64;
        }
        self.render();
        self.follow_sign_in(before.as_ref(), &snapshot);
        self.follow_download(before.as_ref(), &snapshot);
    }

    /// Starts the game when the download Play asked for has finished, as soon as no other action is pending; drops
    /// the wish when the download ended any other way.
    fn follow_download(self: &Arc<Self>, before: Option<&Snapshot>, now: &Snapshot) {
        let ended = before.is_some_and(|before| files::running(&before.files.progress))
            && !files::running(&now.files.progress);
        let start = {
            let Ok(mut wish) = self.wish.lock() else {
                return;
            };
            if ended {
                if matches!(now.files.progress, Progress::Finished(_)) {
                    wish.downloaded = true;
                } else {
                    *wish = Wish::default();
                }
            }
            match &wish.start {
                Some(start) if wish.downloaded => start.clone(),
                _ => return,
            }
        };
        if !self.is_busy() {
            self.launch(start);
        }
    }

    fn clear_wish(&self) {
        if let Ok(mut wish) = self.wish.lock() {
            *wish = Wish::default();
        }
    }

    fn is_busy(&self) -> bool {
        self.ui
            .lock()
            .is_ok_and(|ui| ui.pending != Pending::Nothing)
    }

    /// The rules of the Play button: enabled and not hidden behind the beta gate.
    fn can_launch(&self) -> bool {
        let (Ok(last), Ok(ui)) = (self.last.lock(), self.ui.lock()) else {
            return false;
        };
        last.as_ref().is_some_and(|snapshot| {
            let model = Model::build(snapshot, &ui);
            model.can_launch && model.beta_locked.is_none()
        })
    }

    /// Goes on with the start the player asked for, after a sign-in or a download that had failed.
    pub(super) fn resume_launch(self: &Arc<Self>) {
        self.launch(self.asked());
    }

    fn asked(&self) -> process::Start {
        self.asked
            .lock()
            .map_or(process::Start::Multiplayer, |start| start.clone())
    }

    fn render(&self) {
        let (Ok(last), Ok(ui)) = (self.last.lock(), self.ui.lock()) else {
            return;
        };
        let Some(snapshot) = last.as_ref() else {
            return;
        };
        let model = Model::build(snapshot, &ui);
        drop((last, ui));
        let Ok(mut shown) = self.shown.lock() else {
            return;
        };
        if shown.as_ref() == Some(&model) {
            return;
        }
        *shown = Some(model.clone());
        drop(shown);
        let _ = self
            .window
            .upgrade_in_event_loop(move |app| apply(&app, &model));
    }

    fn set_ui(&self, change: impl FnOnce(&mut Ui)) {
        if let Ok(mut ui) = self.ui.lock() {
            change(&mut ui);
        }
        self.render();
    }

    /// Marks an action as running. False when another one is, so a second click does nothing.
    fn begin(&self, pending: Pending) -> bool {
        let Ok(mut ui) = self.ui.lock() else {
            return false;
        };
        if ui.pending != Pending::Nothing {
            return false;
        }
        ui.pending = pending;
        ui.error = None;
        drop(ui);
        self.render();
        true
    }

    fn finish(&self, result: Result<Option<String>>) {
        self.set_ui(|ui| {
            ui.pending = Pending::Nothing;
            if let Err(error) = &result {
                ui.error = Some(format!("{error:#}"));
            }
        });
        if let Ok(Some(message)) = result {
            self.toast(&message);
        }
    }

    fn toast(&self, text: &str) {
        messages::post(&self.window, text, messages::TIME);
    }

    fn work(
        self: &Arc<Self>,
        pending: Pending,
        job: impl FnOnce(&Handle) -> Result<Option<String>> + Send + 'static,
    ) {
        if !self.begin(pending) {
            return;
        }
        let controller = self.clone();
        std::thread::spawn(move || {
            let result = job(&controller.launcher);
            controller.refresh();
            controller.finish(result);
        });
    }

    fn refresh(self: &Arc<Self>) {
        if let Ok(mut launcher) = launcher::lock(&self.launcher)
            && let Ok(snapshot) = launcher.snapshot()
        {
            drop(launcher);
            self.update(snapshot);
        }
    }

    fn launch(self: &Arc<Self>, start: process::Start) {
        if let Ok(mut asked) = self.asked.lock() {
            *asked = start.clone();
        }
        let signed_out = self
            .last
            .lock()
            .ok()
            .and_then(|last| last.as_ref().map(model::needs_sign_in))
            .unwrap_or(false);
        if signed_out {
            self.clear_wish();
            self.sign_in_then_launch();
            return;
        }
        let window = Arc::new(Window(self.window.clone()));
        let watched = self.launcher.clone();
        let controller = self.clone();
        self.work(Pending::Launching, move |handle| {
            // Set first so a download that finishes at once still finds the wish.
            if let Ok(mut wish) = controller.wish.lock() {
                *wish = Wish {
                    start: Some(start.clone()),
                    downloaded: false,
                };
            }
            match launcher::ensure_game_files(handle) {
                Ok(true) => controller.clear_wish(),
                Ok(false) => {
                    let failed = launcher::lock(handle)
                        .and_then(|mut launcher| launcher.snapshot())
                        .is_ok_and(|snapshot| files::failed(&snapshot.files.progress));
                    if failed {
                        controller.clear_wish();
                    }
                    return Ok(None);
                }
                Err(error) => {
                    controller.clear_wish();
                    return Err(error);
                }
            }
            let (_, close) = launcher::start(handle, start)?;
            crate::ui_sound::launch();
            if close {
                GAME_WATCHED.store(true, Ordering::SeqCst);
                process::close_until_exit(window, move || {
                    launcher::lock(&watched).is_ok_and(|mut launcher| launcher.running())
                });
            }
            Ok(None)
        });
    }

    fn cancel_download(self: &Arc<Self>) {
        self.clear_wish();
        let controller = self.clone();
        std::thread::spawn(
            move || match launcher::cancel_download(&controller.launcher) {
                Ok(()) => controller.toast("Download cancelled."),
                Err(error) => controller.set_ui(|ui| ui.error = Some(format!("{error:#}"))),
            },
        );
    }

    fn stop(self: &Arc<Self>) {
        self.work(Pending::Stopping, |handle| {
            launcher::stop(handle)?;
            Ok(Some("Game stopped.".into()))
        });
    }

    fn pick_version(self: &Arc<Self>, id: String) {
        let _ = self.window.upgrade_in_event_loop(|app| {
            app.global::<PlayState>().set_picker_open(false);
        });
        let current = self
            .last
            .lock()
            .ok()
            .and_then(|last| last.as_ref().map(|s| s.preferences.game_version.clone()));
        if current.as_deref() == Some(id.as_str()) {
            return;
        }
        self.work(Pending::Version, move |handle| {
            launcher::lock(handle)?.select_version(&id)?;
            let name = versions::find(&id).map_or(id.as_str(), |version| version.name);
            Ok(Some(format!("{name} selected.")))
        });
    }

    fn leave_safe_mode(self: &Arc<Self>) {
        self.work(Pending::SafeMode, |handle| {
            launcher::lock(handle)?.leave_safe_mode()?;
            Ok(Some("Your mods and graphics settings are back on.".into()))
        });
    }

    fn recheck_beta(self: &Arc<Self>) {
        let controller = self.clone();
        std::thread::spawn(move || {
            if let Ok(launcher) = launcher::lock(&controller.launcher) {
                launcher.recheck_beta();
                controller.toast("Checking your beta access again.");
            }
        });
    }
}

fn phase(phase: Phase) -> LaunchPhase {
    match phase {
        Phase::Idle => LaunchPhase::Idle,
        Phase::Starting => LaunchPhase::Starting,
        Phase::Running => LaunchPhase::Running,
    }
}

thread_local! {
    /// The version pictures by file, so that a new model does not decode them again.
    static PICTURES: RefCell<HashMap<PathBuf, Image>> = RefCell::default();
}

/// An empty picture lets the card show our own art.
fn picture(file: Option<&Path>) -> Image {
    let Some(file) = file else {
        return Image::default();
    };
    PICTURES.with_borrow_mut(|known| {
        known
            .entry(file.to_path_buf())
            .or_insert_with(|| {
                std::fs::read(file)
                    .ok()
                    .and_then(|bytes| listing::pixels(bytes, PICTURE_SIDE))
                    .map(Image::from_rgba8)
                    .unwrap_or_default()
            })
            .clone()
    })
}

/// Copies a model into the Slint properties. Runs on the main thread.
fn apply(app: &AppWindow, model: &Model) {
    let state = app.global::<PlayState>();
    state.set_phase(phase(model.phase));
    state.set_label(model.label.as_str().into());
    state.set_version(model.version.as_str().into());
    state.set_can_launch(model.can_launch);
    state.set_can_pick_version(model.can_pick_version);
    state.set_status_text(model.status.as_str().into());
    state.set_stop_enabled(model.stop_enabled);
    let (notice, error) = model
        .notice
        .as_ref()
        .map_or(("", false), |(text, error)| (text.as_str(), *error));
    state.set_notice(notice.into());
    state.set_notice_error(error);
    state.set_safe_mode(model.safe_mode);
    state.set_safe_mode_enabled(model.safe_mode_enabled);
    state.set_beta_locked(model.beta_locked.is_some());
    state.set_beta_text(model.beta_locked.as_deref().unwrap_or_default().into());
    match &model.files {
        Some(line) => {
            state.set_files_visible(true);
            state.set_files_text(line.title.as_str().into());
            state.set_files_detail(line.detail.as_str().into());
            state.set_files_left(line.left.as_str().into());
            state.set_files_percent(line.percent.map_or(-1.0, f32::from));
            state.set_files_failed(line.failed);
        }
        None => state.set_files_visible(false),
    }
    let cards: Vec<VersionCard> = model
        .cards
        .iter()
        .map(|card| VersionCard {
            id: card.id.as_str().into(),
            name: card.name.as_str().into(),
            summary: card.summary.as_str().into(),
            art: card.art,
            picture: picture(card.picture.as_deref()),
            ready: card.ready,
            selected: card.selected,
        })
        .collect();
    state.set_versions(ModelRc::new(VecModel::from(cards)));
    accounts::apply(app, &model.account);
    crate::startup::page_ready(app);
}

/// A fixed state for `--screenshot --page play --state <name>`.
/// Shows the release badge (BETA before 1.0) as the real top bar does, for screenshots of any page.
pub fn show_env_badge(app: &AppWindow) {
    if let Some((badge, dev)) = accounts::env_badge(crate::VERSION, false) {
        let state = app.global::<AccountState>();
        state.set_env_badge(badge.into());
        state.set_env_dev(dev);
    }
}

pub fn fixture(app: &AppWindow, name: &str) -> Result<()> {
    use mako_launcher_core::account::Phase as AccountPhase;
    use mako_launcher_core::beta;
    use mako_launcher_core::download::DownloadPhase;
    use mako_launcher_core::preferences::Preferences;

    let mut snapshot = Snapshot {
        preferences: Preferences::default(),
        client_available: true,
        session: Session::default(),
        warning: None,
        account: accounts::fixture_view(&["MakoPlayer"]),
        files: Files {
            ready: true,
            progress: Progress::Idle,
        },
        offers: mako_launcher_core::version_offers::View::default(),
    };
    let mut ui = Ui::default();
    let state = app.global::<PlayState>();
    match name {
        "idle" => {}
        "starting" => ui.pending = Pending::Launching,
        "running" => snapshot.session.running = true,
        "safe-mode" => {
            snapshot.preferences.safe_mode = true;
            snapshot.warning = Some("The game crashed twice in a row, so Mako is in safe mode. All mods are off and graphics are on default settings. Nothing was deleted. Press Turn them back on when you are ready.".into());
        }
        "crashed" => {
            snapshot.session.failed = true;
            snapshot.session.exit_code = Some(1);
        }
        "no-client" => snapshot.client_available = false,
        "beta-locked" => snapshot.account.beta.state = beta::State::Locked,
        "signed-out" => snapshot.account = accounts::fixture_view(&[]),
        "signed-in" => {}
        "account-menu-open" => app.global::<AccountState>().set_menu_open(true),
        "several-accounts" => {
            snapshot.account = accounts::fixture_view(&["MakoPlayer", "BlueShark", "Reef_Runner"]);
            app.global::<AccountState>().set_menu_open(true);
        }
        "signed-out-known" => {
            snapshot.account = accounts::fixture_view(&["MakoPlayer", "BlueShark"]);
            snapshot.account.phase = AccountPhase::SignedOut;
            app.global::<AccountState>().set_menu_open(true);
        }
        "no-head" => {
            snapshot.account = accounts::fixture_view(&["MakoPlayer"]);
            snapshot.account.accounts[0].head = None;
            if let AccountPhase::SignedIn { head, .. } = &mut snapshot.account.phase {
                *head = None;
            }
        }
        "sign-in-dialog" => {
            snapshot.account = accounts::fixture_view(&[]);
            app.global::<AccountState>().set_dialog_open(true);
        }
        "sign-in-browser" => {
            snapshot.account = accounts::fixture_view(&[]);
            snapshot.account.phase = AccountPhase::Browser;
            app.global::<AccountState>().set_dialog_open(true);
        }
        "sign-in-waiting" => {
            snapshot.account = accounts::fixture_view(&[]);
            snapshot.account.phase = AccountPhase::Waiting {
                user_code: "ABCD-1234".into(),
                verification_uri: "https://www.microsoft.com/link".into(),
            };
            app.global::<AccountState>().set_dialog_open(true);
        }
        "sign-in-failed" => {
            snapshot.account = accounts::fixture_view(&[]);
            snapshot.account.phase = AccountPhase::Failed {
                message: "Your Microsoft sign-in expired. Sign in again.".into(),
            };
        }
        "dev" => {
            snapshot.account = accounts::fixture_view(&[]);
            snapshot.account.dev_build = true;
            snapshot.account.available = false;
        }
        "downloading" | "download-started" => {
            snapshot.files = Files {
                ready: false,
                progress: Progress::Running {
                    version: "1.8.9".into(),
                    phase: if name == "downloading" {
                        DownloadPhase::AssetObjects
                    } else {
                        DownloadPhase::Manifest
                    },
                    done: 420,
                    total: 726,
                    bytes_done: 44_040_192,
                    bytes_total: 104_857_600,
                    percent: if name == "downloading" { 45 } else { 0 },
                },
            };
            if name == "downloading" {
                ui.files_speed = 2_411_724;
            }
        }
        "download-failed" => {
            snapshot.files = Files {
                ready: false,
                progress: Progress::Failed {
                    version: "1.8.9".into(),
                    message: "network error while downloading: connection refused".into(),
                },
            };
        }
        "download-cancelled" => {
            snapshot.files.progress = Progress::Cancelled;
            app.global::<Messages>()
                .set_toast("Download cancelled.".into());
        }
        "picker" => {
            snapshot.offers.open.insert("1.21".into(), true);
            state.set_picker_open(true);
        }
        "picker-closed" => state.set_picker_open(true),
        // With what our server told the launcher on this computer.
        "picker-kept" => {
            snapshot.offers = launcher::kept_offers(&launcher::Folders::for_user()?).view();
            state.set_picker_open(true);
        }
        "toast" => app.global::<Messages>().set_toast("Game stopped.".into()),
        other => bail!(
            "unknown play state {other}, use one of idle, starting, running, safe-mode, crashed, no-client, beta-locked, signed-out, signed-in, account-menu-open, several-accounts, signed-out-known, no-head, sign-in-dialog, sign-in-browser, sign-in-waiting, sign-in-failed, dev, downloading, download-started, download-failed, download-cancelled, picker, picker-closed, picker-kept, toast"
        ),
    }
    apply(app, &Model::build(&snapshot, &ui));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_try_still_knows_the_server() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let launcher = launcher::tests::launcher(dir.path(), dir.path().join("none"))?;
        let controller = Arc::new(Controller {
            launcher: Arc::new(Mutex::new(launcher)),
            window: Weak::default(),
            // Another action is still running, so nothing really starts.
            ui: Mutex::new(Ui {
                pending: Pending::Stopping,
                ..Ui::default()
            }),
            last: Mutex::new(None),
            shown: Mutex::new(None),
            speed: Mutex::new(files::Speed::default()),
            wish: Mutex::new(Wish::default()),
            asked: Mutex::new(process::Start::Multiplayer),
        });
        let server = process::Start::Join("play.example.org".into());
        controller.launch(server.clone());
        assert_eq!(controller.asked(), server);
        Ok(())
    }
}
