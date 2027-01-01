//! Launcher updates and crash reports: the update pill in the footer, the notices about updates, the install
//! and the crash dialog.
//!
//! The rules follow `statusView` in `launcher/update-status.js`, `renderUpdate` in `launcher/app.js` and the
//! Tauri commands `check_for_updates`, `install_update`, `read_crash_report` and `open_crash_report`. The work
//! is `mako_launcher_core::update` (the state machine) and `update_feed` (check, download, verify, install), the
//! same verified path for every update; nothing here fetches, checks a signature or writes an installer.
//!
//! One thread ticks once a second. It starts the scheduled checks, installs a ready update after the notice was
//! shown, and looks for a new crash report. The core's emitter calls `Updater::on_view` from the checking and
//! downloading threads; that never takes the launcher lock, because a check can start while the scheduler holds
//! it. The core only emits when the percent changes, so a download causes at most 100 UI updates, and the pill is
//! sent to the event loop only when it differs from what it already shows.

use std::cell::RefCell;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, Weak as ArcWeak};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
#[cfg(target_os = "macos")]
use mako_launcher_core::app_bundle::{self, AppBundle};
use mako_launcher_core::update::{self, InstallKind, Installed, Phase, Updates, View};
use mako_launcher_core::{account, crash, delta, update_feed};
use slint::{ComponentHandle, Weak};

use crate::launcher::{self, Handle};
use crate::messages;
use crate::ui::{AppWindow, CrashState, Page, PillKind, UpdateState};

const TICK: Duration = Duration::from_secs(1);
const HIDDEN_TICK: Duration = Duration::from_secs(15);
const UP_TO_DATE_TIME: Duration = Duration::from_secs(5);

const SHARED: &str = "The error text and stack trace are sent to us at the next start, because Send crash reports automatically is on in Settings. We receive no name, account or IP address.";
const NOT_SHARED: &str =
    "This report is not sent to us. You can turn on Send crash reports automatically in Settings.";

/// What the pill's action button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// "Install": a manual check that also downloads.
    Install,
    Retry,
    /// "Restart to update".
    Restart,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub act: Act,
    pub label: &'static str,
    pub disabled: bool,
    pub title: &'static str,
}

/// What the footer shows for an update state (`statusView`).
#[derive(Clone, Debug, PartialEq)]
pub struct Pill {
    pub kind: PillKind,
    pub text: String,
    pub title: String,
    /// Percent while the size of the download is known.
    pub progress: Option<u8>,
    pub action: Option<Action>,
}

/// What `statusView` takes besides the update state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Context {
    pub auto: bool,
    /// The game starts or runs.
    pub running: bool,
    /// A pill action is running: its button stays off.
    pub busy: bool,
    /// "Up to date" has been shown for five seconds.
    pub up_to_date_expired: bool,
}

impl Pill {
    fn new(kind: PillKind, text: String) -> Self {
        Self {
            kind,
            text,
            title: String::new(),
            progress: None,
            action: None,
        }
    }

    fn hidden() -> Self {
        Self::new(PillKind::Hidden, String::new())
    }

    fn with_action(mut self, act: Act, label: &'static str) -> Self {
        self.action = Some(Action {
            act,
            label,
            disabled: false,
            title: "",
        });
        self
    }
}

pub fn pill(view: &View, ctx: &Context) -> Pill {
    if !view.enabled {
        return Pill::hidden();
    }
    let mut pill = match &view.phase {
        Phase::Idle => Pill::hidden(),
        Phase::Checking => Pill::new(PillKind::Checking, "Checking for updates…".into()),
        Phase::UpToDate if ctx.up_to_date_expired => Pill::hidden(),
        Phase::UpToDate => Pill::new(
            PillKind::UpToDate,
            format!("Up to date ({})", view.current_version),
        ),
        Phase::Available { version } if !view.can_install => {
            let mut pill = Pill::new(
                PillKind::Available,
                format!("Version {version} is available"),
            );
            pill.title = cannot_update_text().into();
            pill
        }
        Phase::Available { version } => {
            Pill::new(PillKind::Available, format!("Update {version} available"))
                .with_action(Act::Install, "Install")
        }
        Phase::Downloading { version, .. } => {
            let done = view.phase.percent();
            let text = match done {
                Some(100) => format!("Verifying {version}…"),
                Some(done) => format!("Downloading {version}… {done}%"),
                None => format!("Downloading {version}…"),
            };
            let mut pill = Pill::new(PillKind::Downloading, text);
            pill.progress = done;
            pill
        }
        Phase::Ready { version } if ctx.running => {
            let mut pill = Pill::new(
                PillKind::Ready,
                "Update ready after you close the game".into(),
            );
            pill.title =
                format!("Update {version} is downloaded. It installs when the game is closed.");
            if !ctx.auto {
                pill = pill.with_action(Act::Restart, "Restart to update");
                if let Some(action) = pill.action.as_mut() {
                    action.disabled = true;
                    action.title = "Close the game first.";
                }
            }
            pill
        }
        Phase::Ready { version } if ctx.auto => Pill::new(
            PillKind::Ready,
            format!("Restarting to update to {version}…"),
        ),
        Phase::Ready { version } => Pill::new(PillKind::Ready, format!("Update {version} ready"))
            .with_action(Act::Restart, "Restart to update"),
        Phase::Installing { version } => {
            Pill::new(PillKind::Installing, format!("Installing {version}…"))
        }
        Phase::Failed { message } => {
            let text = if message == update::BLOCKED_BY_WINDOWS {
                "Windows blocked the update"
            } else {
                "Update failed"
            };
            let mut pill =
                Pill::new(PillKind::Failed, text.into()).with_action(Act::Retry, "Retry");
            pill.title.clone_from(message);
            pill
        }
        Phase::Offline => {
            let mut pill = Pill::new(PillKind::Offline, "Can't check for updates".into());
            pill.title = "No connection to the update server.".into();
            pill
        }
    };
    if ctx.busy
        && let Some(action) = pill.action.as_mut()
    {
        action.disabled = true;
    }
    pill
}

/// On macOS this is an app on the disk image or in a folder the player may not change.
fn cannot_update_text() -> &'static str {
    if cfg!(target_os = "macos") {
        "Mako Client cannot update itself from here. Move it to the Applications folder and open it from there."
    } else {
        "This install cannot update itself. Download the new version."
    }
}

/// The notice at the top of the window (`renderUpdate`): the web page shows it on every page but Settings.
pub fn notice(view: &View, ctx: &Context) -> Option<String> {
    if !view.enabled {
        return None;
    }
    match &view.phase {
        Phase::Ready { version } if ctx.auto && !ctx.running => {
            Some(format!("Update {version} ready. Restarting shortly…"))
        }
        Phase::Installing { .. } => Some("Installing update. Mako Launcher will reopen.".into()),
        _ => None,
    }
}

fn apply_pill(app: &AppWindow, pill: &Pill) {
    let state = app.global::<UpdateState>();
    state.set_kind(pill.kind);
    state.set_text(pill.text.as_str().into());
    state.set_title(pill.title.as_str().into());
    state.set_progress(pill.progress.map_or(-1.0, f32::from));
    match &pill.action {
        Some(action) => {
            state.set_action_label(action.label.into());
            state.set_action_enabled(!action.disabled);
            state.set_action_title(action.title.into());
        }
        None => {
            state.set_action_label("".into());
            state.set_action_enabled(true);
            state.set_action_title("".into());
        }
    }
}

thread_local! {
    static NOTICE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Shows an update notice once per change, and never on the Settings page (there the status line says it).
fn show_notice(app: &AppWindow, notice: Option<String>) {
    let message = notice.filter(|_| app.get_page() != Page::Settings);
    let changed = NOTICE.with_borrow_mut(|last| {
        let changed = *last != message;
        if changed {
            last.clone_from(&message);
        }
        changed
    });
    if changed && let Some(message) = message {
        messages::show(app, &message, messages::NOTICE_TIME);
    }
}

// ---- Start-up -----------------------------------------------------------------------------------------------

/// What the start has to do before the launcher window opens.
#[derive(Debug, PartialEq, Eq)]
pub enum Start {
    Run,
    /// A delta update is being finished by its helper: this launcher is not the one to run.
    Exit,
    /// An update was undone in place: start again from the restored files.
    Restart,
}

pub struct Boot {
    pub updates: Arc<Updates>,
    /// The version the launcher has just updated to.
    pub updated_to: Option<String>,
    pub start: Start,
}

fn settings() -> Option<update::Settings> {
    if account::DEV_BUILD {
        return None;
    }
    // Only a test build (`tools/test-launcher-updates.py`) talks to a plain http feed.
    let allow_insecure = option_env!("MAKO_UPDATE_ALLOW_INSECURE") == Some("1");
    match update::Settings::parse(
        option_env!("MAKO_UPDATE_ENDPOINT"),
        option_env!("MAKO_UPDATE_PUBKEY"),
        allow_insecure,
    ) {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("Updates are off: {error}");
            None
        }
    }
}

/// The updater's state and the delta update start protocol, as the Tauri launcher's `setup` does them: confirm a
/// finished update, finish or undo an interrupted delta update, and detect how this install can update itself.
pub fn boot(config_dir: &Path) -> Result<Boot> {
    let version = crate::VERSION.to_owned();
    let marker = config_dir.join(update::INSTALL_MARKER);
    let updated_to = update::take_install_confirmation(&marker, &version);
    let failed_install = update::failed_install(&marker, &version);
    if let Some(target) = &failed_install {
        crate::startup::note(&format!("the update to {target} did not install"));
    }
    let kind = InstallKind::detect();
    let appimage = std::env::var_os("APPIMAGE")
        .is_some_and(|image| update::appimage_replaceable(image.as_ref()));
    let can_self_update = update::can_self_update(kind, appimage);
    let exe = std::env::current_exe().context("find the launcher file")?;
    let delta_dir = update::delta_install_dir(kind, can_self_update, &exe);
    let mut start = Start::Run;
    if let Some(dir) = &delta_dir {
        match delta::resume(dir, &version) {
            Ok(delta::Resumed::Busy) => start = Start::Exit,
            Ok(delta::Resumed::RollBack) => {
                match delta::hand_off(dir, &exe, delta::HelperMode::RollBack) {
                    Ok(()) => start = Start::Exit,
                    Err(error) => {
                        eprintln!("Could not start the delta rollback helper: {error}");
                        match delta::roll_back(dir) {
                            Ok(files) => eprintln!(
                                "Undid an unfinished delta update ({} files).",
                                files.len()
                            ),
                            Err(error) => eprintln!("Could not undo the delta update: {error}"),
                        }
                        start = Start::Restart;
                    }
                }
            }
            Ok(_) => {}
            Err(error) => eprintln!("Could not check the last delta update: {error}"),
        }
    }
    let updates = Updates::new(settings(), can_self_update, version).with_delta_dir(delta_dir);
    #[cfg(target_os = "macos")]
    let updates = resume_app(updates, &mut start);
    let updates = updates.with_failed_install(failed_install);
    Ok(Boot {
        updates: Arc::new(updates),
        updated_to,
        start,
    })
}

/// The start protocol of an update that replaced the whole app: undo it when its first start never got to the
/// window, and keep the old app until this one does.
#[cfg(target_os = "macos")]
fn resume_app(updates: Updates, start: &mut Start) -> Updates {
    let Some(app) = AppBundle::current().filter(AppBundle::replaceable) else {
        return updates;
    };
    match app.resume(updates.current_version()) {
        Ok(app_bundle::Resumed::RolledBack) => *start = Start::Restart,
        Ok(_) => {}
        Err(error) => eprintln!("Could not check the last update: {error}"),
    }
    let version = updates.current_version().to_owned();
    updates.with_rollback(
        app.failed_version(),
        Box::new(move || {
            if let Err(error) = app.confirm(&version) {
                eprintln!("Could not remove the app from before the update: {error}");
            }
        }),
    )
}

const EXIT_RESTART: u8 = 1;
const EXIT_HANDED_OFF: u8 = 2;
static EXIT: AtomicU8 = AtomicU8::new(0);

fn finish_with(code: u8) {
    EXIT.store(code, Ordering::Relaxed);
    let _ = slint::quit_event_loop();
}

/// Starts the launcher again, from the file that was just replaced (the AppImage, not its mount).
pub fn restart() -> Result<()> {
    #[cfg(target_os = "macos")]
    if let Some(app) = AppBundle::current() {
        return reopen(&app);
    }
    let exe = std::env::var_os("APPIMAGE")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .map_or_else(std::env::current_exe, Ok)
        .context("find the launcher file")?;
    std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .spawn()
        .context("start the updated launcher")?;
    Ok(())
}

/// Opens the app from its own place, which is not where a translocated launcher runs from. When macOS refuses to
/// open an updated app, the old one comes back.
#[cfg(target_os = "macos")]
fn reopen(app: &AppBundle) -> Result<()> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let Err(error) = app.open(&args) else {
        return Ok(());
    };
    eprintln!("macOS could not open the updated launcher: {error}");
    app.undo().context("put the old launcher back")?;
    app.open(&args).context("open the launcher again")
}

/// Runs after the event loop ended and the single-instance name is free: an installed update restarts the
/// launcher. On Windows the NSIS installer starts it itself, and a delta update's helper does.
pub fn after_loop() -> Result<()> {
    if EXIT.load(Ordering::Relaxed) == EXIT_RESTART && !cfg!(windows) {
        restart()?;
    }
    Ok(())
}

// ---- The updater ----------------------------------------------------------------------------------------------

#[derive(Default)]
struct State {
    view: Option<View>,
    auto: bool,
    running: bool,
    action_busy: bool,
    up_to_date_since: Option<Instant>,
    shown: Option<Pill>,
    crash_open: bool,
    crash_seen: Option<String>,
    /// `AppWindow.player-busy`.
    player_busy: bool,
}

struct Updater {
    launcher: Handle,
    window: Weak<AppWindow>,
    kind: InstallKind,
    state: Mutex<State>,
}

/// Connects the footer pill, the notices and the crash dialog to the launcher state. Call once, on the main
/// thread, before the event loop starts.
pub fn attach(app: &AppWindow, launcher: Handle) {
    let (updates, updated_to) = match launcher::lock(&launcher) {
        Ok(mut launcher) => (launcher.updates(), launcher.take_updated_to()),
        Err(_) => return,
    };
    let updater = Arc::new(Updater {
        launcher,
        window: app.as_weak(),
        kind: InstallKind::detect(),
        state: Mutex::new(State {
            view: Some(updates.view()),
            player_busy: app.get_player_busy(),
            ..State::default()
        }),
    });
    let weak = Arc::downgrade(&updater);
    updates.set_emitter(Box::new(move |view| {
        if let Some(updater) = weak.upgrade() {
            updater.on_view(view);
        }
    }));
    let state = app.global::<UpdateState>();
    state.on_action({
        let updater = updater.clone();
        move || updater.run_action()
    });
    state.on_check({
        let updater = updater.clone();
        move || updater.check_now()
    });
    state.on_player_busy_changed({
        let updater = updater.clone();
        move |busy| {
            if let Some(mut state) = updater.lock() {
                state.player_busy = busy;
            }
        }
    });
    let crash = app.global::<CrashState>();
    crash.on_close({
        let updater = updater.clone();
        move || updater.close_crash()
    });
    crash.on_open_report({
        let updater = updater.clone();
        move || updater.open_crash_report()
    });
    crash.on_copied({
        let updater = updater.clone();
        move || updater.crash_status("Crash report copied.".into())
    });
    // The window has shown its state once the event loop runs: the delta update protocol may now commit.
    let confirmed = updates.clone();
    let _ = slint::invoke_from_event_loop(move || confirmed.confirm_start());
    if let Some(version) = updated_to {
        updater.toast(&format!("Updated to Mako Launcher {version}."));
    }
    if cfg!(target_os = "macos") && updates.enabled() && !updates.can_install() {
        updater.toast(cannot_update_text());
    }
    std::thread::spawn(move || updater.run());
}

impl Updater {
    fn toast(&self, text: &str) {
        messages::post(&self.window, text, messages::NOTICE_TIME);
    }

    fn lock(&self) -> Option<std::sync::MutexGuard<'_, State>> {
        self.state.lock().ok()
    }

    /// The core changed the update state (from a checking or downloading thread).
    fn on_view(self: &Arc<Self>, view: View) {
        let Some(mut state) = self.lock() else {
            return;
        };
        let expiring = self.track_up_to_date(&mut state, &view);
        state.view = Some(view);
        drop(state);
        self.render();
        if expiring {
            let updater = self.clone();
            std::thread::spawn(move || {
                std::thread::sleep(UP_TO_DATE_TIME + Duration::from_millis(50));
                updater.render();
            });
        }
    }

    /// Starts the five second clock of "Up to date". True when it just started.
    fn track_up_to_date(&self, state: &mut State, view: &View) -> bool {
        if view.phase != Phase::UpToDate {
            state.up_to_date_since = None;
            return false;
        }
        if state.up_to_date_since.is_some() {
            return false;
        }
        state.up_to_date_since = Some(Instant::now());
        true
    }

    fn context(state: &State) -> Context {
        Context {
            auto: state.auto,
            running: state.running,
            busy: state.action_busy,
            up_to_date_expired: state
                .up_to_date_since
                .is_some_and(|since| since.elapsed() >= UP_TO_DATE_TIME),
        }
    }

    /// Sends the pill to the window when it changed. Cheap enough to call on every tick.
    fn render(&self) {
        let Some(mut state) = self.lock() else {
            return;
        };
        let Some(view) = state.view.as_ref() else {
            return;
        };
        let ctx = Self::context(&state);
        let next = pill(view, &ctx);
        let notice = notice(view, &ctx);
        let changed = state.shown.as_ref() != Some(&next);
        if !changed && notice.is_none() {
            return;
        }
        if changed {
            state.shown = Some(next.clone());
        }
        drop(state);
        let _ = self.window.upgrade_in_event_loop(move |app| {
            if changed {
                apply_pill(&app, &next);
            }
            show_notice(&app, notice);
        });
    }

    fn start_check(
        &self,
        updates: &Arc<Updates>,
        channel: update::Channel,
        auto: bool,
        manual: bool,
    ) -> bool {
        if !updates.begin_check() {
            return false;
        }
        let updates = updates.clone();
        let kind = self.kind;
        std::thread::spawn(move || update_feed::run_check(&updates, kind, channel, auto, manual));
        true
    }

    /// Stages nothing itself: the staged update was downloaded and verified by the core. This hands it to the
    /// installer after a short pause, so the "Installing" state shows first.
    fn install(&self) -> Result<()> {
        let (updates, staged, marker) = {
            let mut launcher = launcher::lock(&self.launcher)?;
            let updates = launcher.updates();
            let (staged, marker) = launcher
                .begin_update_install()
                .map_err(anyhow::Error::msg)?;
            (updates, staged, marker)
        };
        std::thread::spawn(move || {
            std::thread::sleep(update::INSTALL_HANDOFF_DELAY);
            let launcher = std::env::current_exe().unwrap_or_default();
            match updates.finish_install(staged, &marker, &launcher) {
                Some(Installed::Restart) => finish_with(EXIT_RESTART),
                Some(Installed::HandedOff) => finish_with(EXIT_HANDED_OFF),
                None => {}
            }
        });
        Ok(())
    }

    /// The pill's button: check and download, or restart to install.
    fn run_action(self: &Arc<Self>) {
        let act = {
            let Some(mut state) = self.lock() else {
                return;
            };
            let Some(action) = state.shown.as_ref().and_then(|pill| pill.action.as_ref()) else {
                return;
            };
            if action.disabled || state.action_busy {
                return;
            }
            let act = action.act;
            state.action_busy = true;
            act
        };
        self.render();
        let updater = self.clone();
        std::thread::spawn(move || {
            let result = updater.perform(act);
            if let Some(mut state) = updater.lock() {
                state.action_busy = false;
            }
            updater.render();
            if let Err(error) = result {
                updater.toast(&format!("{error:#}"));
            }
        });
    }

    /// Settings -> Updates -> "Check for updates": the same manual check as the pill's Retry.
    fn check_now(self: &Arc<Self>) {
        let updater = self.clone();
        std::thread::spawn(move || {
            if let Err(error) = updater.perform(Act::Retry) {
                updater.toast(&format!("{error:#}"));
            }
        });
    }

    fn perform(&self, act: Act) -> Result<()> {
        let (updates, channel, auto) = {
            let launcher = launcher::lock(&self.launcher)?;
            let (channel, auto) = launcher.update_prefs();
            (launcher.updates(), channel, auto)
        };
        match act {
            Act::Install | Act::Retry => {
                self.start_check(&updates, channel, auto, true);
                Ok(())
            }
            Act::Restart => self.install(),
        }
    }

    /// Once a second: scheduled checks, the automatic install, the pill's inputs and new crash reports.
    fn run(self: Arc<Self>) {
        let mut last_check: Option<Instant> = None;
        let mut last_updates: ArcWeak<Updates> = ArcWeak::new();
        let mut ready_since = None;
        loop {
            let Ok(mut launcher) = launcher::lock(&self.launcher) else {
                break;
            };
            let updates = launcher.updates();
            let (channel, auto) = launcher.update_prefs();
            let busy = launcher.game_busy();
            let signing_in = launcher.accounts().signing_in();
            let crashed = launcher.session().ok().and_then(|session| session.crash);
            drop(launcher);

            let swapped = !ArcWeak::ptr_eq(&last_updates, &Arc::downgrade(&updates));
            if swapped {
                // A channel change gave the launcher a fresh updater: forget the old schedule and state.
                last_check = None;
                ready_since = None;
                last_updates = Arc::downgrade(&updates);
            }
            if let Some(mut state) = self.lock() {
                state.auto = auto;
                state.running = busy;
                if swapped {
                    state.view = Some(updates.view());
                    state.up_to_date_since = None;
                }
            }
            self.render();

            if updates.enabled() {
                self.schedule(
                    &updates,
                    (channel, auto),
                    busy || signing_in,
                    &mut last_check,
                    &mut ready_since,
                );
            }
            self.show_crash(crashed);
            // Downloads go on while the game runs, so the schedule only slows down.
            crate::pages::awake::wait_at_most(TICK, HIDDEN_TICK);
        }
    }

    fn schedule(
        &self,
        updates: &Arc<Updates>,
        (channel, auto): (update::Channel, bool),
        busy: bool,
        last_check: &mut Option<Instant>,
        ready_since: &mut Option<Instant>,
    ) {
        let (presented, dialog) = self.lock().map_or((false, false), |state| {
            (
                state
                    .shown
                    .as_ref()
                    .is_some_and(|pill| pill.kind == PillKind::Ready),
                state.crash_open || state.player_busy,
            )
        });
        // The automatic install waits until the player has seen "Update ready" with nothing in front of it. It restarts
        // the launcher, so a dialog or a sign-in that starts after that holds it back too.
        let busy = busy || dialog;
        if presented
            && auto
            && !busy
            && let Phase::Ready { version } = updates.view().phase
        {
            updates.acknowledge_ready(&version);
        }
        let now = Instant::now();
        if update::auto_install_due(auto, updates.ready_notice_shown(), busy, now, ready_since) {
            *last_check = Some(now);
            if let Err(error) = self.install() {
                eprintln!("Automatic update failed: {error:#}");
            }
        }
        if update::check_due(
            auto,
            last_check.map(|at| now.duration_since(at)),
            updates.failed(),
        ) && self.start_check(updates, channel, auto, false)
        {
            *last_check = Some(now);
        }
    }

    // ---- Crashes ---------------------------------------------------------------------------------------------

    /// Opens the crash dialog for a report that has not been shown yet (`maybeShowCrash`).
    fn show_crash(&self, name: Option<String>) {
        let Some(name) = name else {
            return;
        };
        {
            let Some(mut state) = self.lock() else {
                return;
            };
            if state.crash_open || state.crash_seen.as_deref() == Some(name.as_str()) {
                return;
            }
            state.crash_seen = Some(name.clone());
            state.crash_open = true;
        }
        match self.read_crash() {
            Ok((text, sharing)) => {
                let _ = self.window.upgrade_in_event_loop(move |app| {
                    open_crash(&app, &name, &text, sharing);
                });
            }
            Err(error) => {
                if let Some(mut state) = self.lock() {
                    state.crash_open = false;
                }
                self.toast(&format!("{error:#}"));
            }
        }
    }

    fn read_crash(&self) -> Result<(String, bool)> {
        let (path, sharing) = launcher::lock(&self.launcher)?.crash_report()?;
        let text = crash::read_report(&path).context("Could not read the crash report.")?;
        Ok((text, sharing))
    }

    fn close_crash(&self) {
        if let Some(mut state) = self.lock() {
            state.crash_open = false;
        }
        let _ = self.window.upgrade_in_event_loop(|app| {
            let dialog = app.global::<CrashState>();
            dialog.set_open(false);
            dialog.set_report("".into());
        });
    }

    fn crash_status(&self, text: String) {
        let _ = self
            .window
            .upgrade_in_event_loop(move |app| app.global::<CrashState>().set_status(text.into()));
    }

    fn open_crash_report(self: &Arc<Self>) {
        let updater = self.clone();
        std::thread::spawn(move || {
            let opened = launcher::lock(&updater.launcher)
                .and_then(|launcher| launcher.crash_report())
                .and_then(|(path, _)| {
                    crash::open_report(&path).context("Could not open the crash report.")
                });
            updater.crash_status(match opened {
                Ok(()) => "Crash report opened.".into(),
                Err(error) => format!("{error:#}"),
            });
        });
    }
}

fn sharing_text(sharing: bool) -> &'static str {
    if sharing { SHARED } else { NOT_SHARED }
}

fn open_crash(app: &AppWindow, name: &str, text: &str, sharing: bool) {
    let dialog = app.global::<CrashState>();
    dialog.set_file(format!("Report: {name}").into());
    dialog.set_sharing(sharing_text(sharing).into());
    dialog.set_status("".into());
    dialog.set_report(text.into());
    dialog.set_open(true);
}

// ---- Screenshots ----------------------------------------------------------------------------------------------

/// A fixed update or crash state for `--screenshot --state <name>`; `None` when the name is not one of theirs.
pub fn fixture(app: &AppWindow, name: &str) -> Option<Result<()>> {
    let version = || "0.1.5".to_owned();
    let mut ctx = Context {
        auto: false,
        running: false,
        busy: false,
        up_to_date_expired: false,
    };
    let mut can_install = true;
    let phase = match name {
        "update-checking" => Phase::Checking,
        "update-up-to-date" => Phase::UpToDate,
        "update-available" => Phase::Available { version: version() },
        "update-available-portable" => {
            can_install = false;
            Phase::Available { version: version() }
        }
        "update-downloading" => Phase::Downloading {
            version: version(),
            downloaded: 47_185_920,
            total: Some(104_857_600),
        },
        "update-downloading-unknown" => Phase::Downloading {
            version: version(),
            downloaded: 0,
            total: None,
        },
        "update-verifying" => Phase::Downloading {
            version: version(),
            downloaded: 104_857_600,
            total: Some(104_857_600),
        },
        "update-ready" => Phase::Ready { version: version() },
        "update-ready-auto" | "update-toast-ready" => {
            ctx.auto = true;
            Phase::Ready { version: version() }
        }
        "update-ready-running" => {
            ctx.running = true;
            Phase::Ready { version: version() }
        }
        "update-installing" | "update-toast-installing" => Phase::Installing { version: version() },
        "update-failed" => Phase::Failed {
            message: "Could not reach the update server.".into(),
        },
        "update-offline" => Phase::Offline,
        "update-toast-updated" => {
            messages::show(
                app,
                "Updated to Mako Launcher 0.1.5.",
                messages::NOTICE_TIME,
            );
            return Some(Ok(()));
        }
        "crash-dialog" | "crash-dialog-shared" | "crash-dialog-copied" => {
            open_crash(
                app,
                "crash-2026-11-18_12.00.00-client.txt",
                "---- Mako Client crash report ----\nMessage: preview",
                name != "crash-dialog",
            );
            if name == "crash-dialog-copied" {
                app.global::<CrashState>()
                    .set_status("Crash report copied.".into());
            }
            return Some(Ok(()));
        }
        _ => return None,
    };
    let view = View {
        enabled: true,
        can_install,
        current_version: "0.1.4".into(),
        phase,
    };
    apply_pill(app, &pill(&view, &ctx));
    if name.starts_with("update-toast")
        && let Some(text) = notice(&view, &ctx)
    {
        messages::show(app, &text, messages::NOTICE_TIME);
    }
    Some(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(phase: Phase) -> View {
        View {
            enabled: true,
            can_install: true,
            current_version: "0.1.4".into(),
            phase,
        }
    }

    fn ctx() -> Context {
        Context {
            auto: true,
            running: false,
            busy: false,
            up_to_date_expired: false,
        }
    }

    fn version() -> String {
        "0.1.5".into()
    }

    fn shows(phase: Phase, ctx: &Context) -> (PillKind, String, Option<(Act, bool)>) {
        let pill = pill(&view(phase), ctx);
        (
            pill.kind,
            pill.text,
            pill.action.map(|action| (action.act, action.disabled)),
        )
    }

    #[test]
    fn nothing_shows_while_updates_are_off_or_idle() {
        let mut off = view(Phase::Checking);
        off.enabled = false;
        assert_eq!(pill(&off, &ctx()).kind, PillKind::Hidden);
        assert_eq!(pill(&view(Phase::Idle), &ctx()).kind, PillKind::Hidden);
        assert_eq!(notice(&off, &ctx()), None);
    }

    #[test]
    fn checking_and_up_to_date() {
        assert_eq!(
            shows(Phase::Checking, &ctx()),
            (PillKind::Checking, "Checking for updates…".into(), None)
        );
        assert_eq!(
            shows(Phase::UpToDate, &ctx()),
            (PillKind::UpToDate, "Up to date (0.1.4)".into(), None)
        );
        let expired = Context {
            up_to_date_expired: true,
            ..ctx()
        };
        assert_eq!(
            pill(&view(Phase::UpToDate), &expired).kind,
            PillKind::Hidden
        );
    }

    #[test]
    fn an_available_update_installs_only_where_the_install_can_update_itself() {
        let available = Phase::Available { version: version() };
        assert_eq!(
            shows(available.clone(), &ctx()),
            (
                PillKind::Available,
                "Update 0.1.5 available".into(),
                Some((Act::Install, false))
            )
        );
        let mut portable = view(available);
        portable.can_install = false;
        let pill = pill(&portable, &ctx());
        assert_eq!(pill.text, "Version 0.1.5 is available");
        assert_eq!(pill.action, None);
        assert!(pill.title.contains("cannot update itself"));
    }

    #[test]
    fn a_download_shows_its_percent_then_verifying() {
        let downloading = |downloaded, total| Phase::Downloading {
            version: version(),
            downloaded,
            total,
        };
        let half = pill(&view(downloading(45, Some(100))), &ctx());
        assert_eq!(half.text, "Downloading 0.1.5… 45%");
        assert_eq!(half.progress, Some(45));
        let unknown = pill(&view(downloading(10, None)), &ctx());
        assert_eq!(unknown.text, "Downloading 0.1.5…");
        assert_eq!(unknown.progress, None);
        let done = pill(&view(downloading(100, Some(100))), &ctx());
        assert_eq!(done.text, "Verifying 0.1.5…");
        assert_eq!(done.progress, Some(100));
        assert_eq!(pill(&view(downloading(5, Some(0))), &ctx()).progress, None);
    }

    #[test]
    fn a_ready_update_waits_for_the_game_or_restarts() {
        let ready = Phase::Ready { version: version() };
        assert_eq!(
            shows(ready.clone(), &ctx()),
            (
                PillKind::Ready,
                "Restarting to update to 0.1.5…".into(),
                None
            )
        );
        let manual = Context {
            auto: false,
            ..ctx()
        };
        assert_eq!(
            shows(ready.clone(), &manual),
            (
                PillKind::Ready,
                "Update 0.1.5 ready".into(),
                Some((Act::Restart, false))
            )
        );
        let playing = Context {
            running: true,
            ..manual
        };
        assert_eq!(
            shows(ready.clone(), &playing),
            (
                PillKind::Ready,
                "Update ready after you close the game".into(),
                Some((Act::Restart, true))
            )
        );
        let auto_playing = Context {
            running: true,
            ..ctx()
        };
        assert_eq!(
            shows(ready, &auto_playing),
            (
                PillKind::Ready,
                "Update ready after you close the game".into(),
                None
            )
        );
    }

    #[test]
    fn installing_failed_and_offline() {
        assert_eq!(
            shows(Phase::Installing { version: version() }, &ctx()),
            (PillKind::Installing, "Installing 0.1.5…".into(), None)
        );
        let failed = pill(
            &view(Phase::Failed {
                message: "Could not reach the update server.".into(),
            }),
            &ctx(),
        );
        assert_eq!(failed.text, "Update failed");
        assert_eq!(failed.title, "Could not reach the update server.");
        assert_eq!(failed.action.map(|action| action.act), Some(Act::Retry));
        let blocked = pill(
            &view(Phase::Failed {
                message: update::BLOCKED_BY_WINDOWS.into(),
            }),
            &ctx(),
        );
        assert_eq!(blocked.text, "Windows blocked the update");
        let offline = pill(&view(Phase::Offline), &ctx());
        assert_eq!(offline.text, "Can't check for updates");
        assert_eq!(offline.title, "No connection to the update server.");
        assert_eq!(offline.action, None);
    }

    #[test]
    fn a_running_action_switches_its_button_off() {
        let busy = Context {
            busy: true,
            ..ctx()
        };
        let failed = Phase::Failed {
            message: String::new(),
        };
        assert_eq!(shows(failed, &busy).2, Some((Act::Retry, true)));
    }

    #[test]
    fn notices_for_a_ready_automatic_update_and_an_install() {
        let ready = view(Phase::Ready { version: version() });
        assert_eq!(
            notice(&ready, &ctx()).as_deref(),
            Some("Update 0.1.5 ready. Restarting shortly…")
        );
        let playing = Context {
            running: true,
            ..ctx()
        };
        assert_eq!(notice(&ready, &playing), None);
        let manual = Context {
            auto: false,
            ..ctx()
        };
        assert_eq!(notice(&ready, &manual), None);
        assert_eq!(
            notice(&view(Phase::Installing { version: version() }), &manual).as_deref(),
            Some("Installing update. Mako Launcher will reopen.")
        );
        assert_eq!(notice(&view(Phase::Checking), &ctx()), None);
    }

    struct NoInstaller;

    impl update::FullInstall for NoInstaller {
        fn install(self: Box<Self>) -> Result<(), String> {
            Err("There is no installer in a test.".into())
        }
    }

    #[test]
    fn the_automatic_install_waits_while_a_dialog_is_open_or_a_sign_in_runs() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let launcher = launcher::tests::launcher(dir.path(), dir.path().join("none"))?;
        let updates = launcher.updates();
        updates.stage(update::Staged::full(version(), Box::new(NoInstaller)));
        let updater = Updater {
            launcher: Arc::new(Mutex::new(launcher)),
            window: Weak::default(),
            kind: InstallKind::Other,
            state: Mutex::new(State {
                shown: Some(pill(&view(Phase::Ready { version: version() }), &ctx())),
                ..State::default()
            }),
        };
        // The player has seen "Update ready" for a minute.
        let installs = |player_busy, busy| {
            if let Some(mut state) = updater.lock() {
                state.player_busy = player_busy;
            }
            let mut last_check = Some(Instant::now());
            let mut ready_since = Instant::now().checked_sub(Duration::from_secs(60));
            updater.schedule(
                &updates,
                (update::Channel::Stable, true),
                busy,
                &mut last_check,
                &mut ready_since,
            );
            updates.installing()
        };
        assert!(!installs(true, false));
        assert!(
            !updates.ready_notice_shown(),
            "a dialog was in front of the notice"
        );
        updates.acknowledge_ready(&version());
        assert!(!installs(true, false), "a dialog opened after the notice");
        assert!(!installs(false, true));
        assert!(installs(false, false));
        Ok(())
    }

    #[test]
    fn every_crash_dialog_text_names_consent() {
        assert!(sharing_text(true).contains("are sent to us"));
        assert!(sharing_text(false).contains("is not sent to us"));
    }
}
