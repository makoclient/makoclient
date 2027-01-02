//! What the Play page shows for a given launcher state. Pure data in, pure data out, so every state is testable
//! without a window. The rules follow `updateSession`, `launchLabel`, `exitMessage` and `betaState` in
//! `launcher/app.js`.

use std::path::{Path, PathBuf};

use mako_launcher_core::account::Phase as AccountPhase;
use mako_launcher_core::beta;
use mako_launcher_core::version_offers;
use mako_launcher_core::versions::{self, GameVersion};

use crate::launcher::{Files, Snapshot};

use super::files;

/// The exit code the client uses when the Minecraft files are missing.
const MISSING_FILES_EXIT_CODE: i32 = 78;
const GRAPHICS_FAILED_EXIT_CODE: i32 = 79;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pending {
    #[default]
    Nothing,
    Launching,
    Version,
    Stopping,
    SafeMode,
    SignIn,
    CancelSignIn,
    Account,
}

/// What only the Play page knows: an action in flight and the last error an action raised.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ui {
    pub pending: Pending,
    pub error: Option<String>,
    /// Play was pressed while signed out: the game starts when the sign-in finishes.
    pub launch_after_sign_in: bool,
    /// Bytes a second the files download reaches, measured by the page between polls.
    pub files_speed: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Starting,
    Running,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub art: i32,
    /// The picture from our server, once it is on this computer.
    pub picture: Option<PathBuf>,
    pub ready: bool,
    pub selected: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Model {
    pub phase: Phase,
    pub label: String,
    pub version: String,
    pub can_launch: bool,
    pub can_pick_version: bool,
    pub status: String,
    pub stop_enabled: bool,
    /// The notice line and whether it is an error.
    pub notice: Option<(String, bool)>,
    pub safe_mode: bool,
    pub safe_mode_enabled: bool,
    /// The note that replaces the Play button while the beta gate is closed.
    pub beta_locked: Option<String>,
    /// The download line in the corner: running, or failed and not yet retried.
    pub files: Option<files::View>,
    pub cards: Vec<Card>,
    pub account: super::accounts::Model,
}

fn signed_in(snapshot: &Snapshot) -> bool {
    matches!(snapshot.account.phase, AccountPhase::SignedIn { .. })
}

/// The sign-in state the Play button needs. Account sign-in itself is step 6.
pub fn needs_sign_in(snapshot: &Snapshot) -> bool {
    let account = &snapshot.account;
    !account.dev_build && account.available && !signed_in(snapshot)
}

fn beta_state(snapshot: &Snapshot) -> beta::State {
    if snapshot.account.dev_build || !signed_in(snapshot) {
        beta::State::Open
    } else {
        snapshot.account.beta.state
    }
}

/// The sign-in error a failed background refresh or sign-in leaves, as the web page's renderAccount shows it in the notice.
fn account_error(snapshot: &Snapshot) -> Option<String> {
    match &snapshot.account.phase {
        AccountPhase::Failed { message } => Some(message.clone()),
        _ => snapshot.account.warning.clone(),
    }
}

fn exit_message(snapshot: &Snapshot) -> Option<String> {
    let session = &snapshot.session;
    if session.running {
        return None;
    }
    if session.failed && session.exit_code == Some(MISSING_FILES_EXIT_CODE) {
        return Some("The Minecraft files are missing. Press Play to download them.".to_owned());
    }
    if session.failed && session.exit_code == Some(GRAPHICS_FAILED_EXIT_CODE) {
        return Some("The graphics would not start. Open Client Log for details.".to_owned());
    }
    if session.failed {
        return Some(match session.exit_code {
            Some(code) => format!("Game exited with code {code}. Open Client Log for details."),
            None => "Game stopped unexpectedly. Open Client Log for details.".to_owned(),
        });
    }
    (!snapshot.client_available).then(|| {
        if mako_launcher_core::account::DEV_BUILD {
            "Game executable not found. Built from source? Run: cargo build --release -p mako-client"
                .to_owned()
        } else {
            "The game files are missing. Reinstall Mako Client from makoclient.com/download.".to_owned()
        }
    })
}

fn art_of(line: &str) -> i32 {
    match line {
        "1.8" => 0,
        "1.21" => 1,
        "26" => 2,
        _ => 3,
    }
}

fn line_key(line: &str) -> (u32, u32) {
    let mut parts = line.split('.').map(|part| part.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// One card for each version family, oldest on the left (1.8, then 1.21.x, then 26.x).
pub fn cards(all: &[GameVersion], selected: &str, offers: &version_offers::View) -> Vec<Card> {
    let mut lines: Vec<(&str, Vec<&GameVersion>)> = Vec::new();
    for version in all {
        let line = versions::line(version.id);
        match lines.iter_mut().find(|(name, _)| *name == line) {
            Some((_, versions)) => versions.push(version),
            None => lines.push((line, vec![version])),
        }
    }
    lines.sort_by_key(|(line, _)| line_key(line));
    let selected_line = versions::line(selected);
    lines
        .into_iter()
        .map(|(line, versions)| {
            let playable: Vec<_> = versions
                .iter()
                .copied()
                .filter(|version| version.available && offers.is_open(version.id))
                .collect();
            let pick = playable
                .iter()
                .find(|version| version.id == selected)
                .or(playable.first());
            // A family with one version, or with one that can be played, is called like that version.
            let (name, summary) = match (versions.as_slice(), playable.as_slice()) {
                ([only], _) | (_, [only]) => (only.id.to_owned(), only.summary.to_owned()),
                _ => (format!("{line}.x"), format!("{} versions", versions.len())),
            };
            Card {
                id: pick
                    .map(|version| version.id.to_owned())
                    .unwrap_or_default(),
                name: format!("Mako {name}"),
                summary,
                art: art_of(line),
                picture: offers.picture(line).map(Path::to_path_buf),
                ready: pick.is_some(),
                selected: line == selected_line,
            }
        })
        .collect()
}

/// The download line shows while the files download and after a failure, until Play is pressed again or the
/// game runs (`renderGameFiles`).
fn files_line(files: &Files, game_running: bool, speed: u64) -> Option<files::View> {
    let failed = files::failed(&files.progress) && !files.ready && !game_running;
    (files::running(&files.progress) || failed)
        .then(|| files::view(&files.progress, speed as f64))
        .flatten()
}

impl Model {
    pub fn build(snapshot: &Snapshot, ui: &Ui) -> Self {
        let running = snapshot.session.running;
        let busy = ui.pending != Pending::Nothing;
        let gate = beta_state(snapshot);
        let version = snapshot.preferences.game_version.clone();
        let downloading = files::running(&snapshot.files.progress);
        let download_label = files::label(&snapshot.files.progress);
        let (phase, label) = if running {
            (Phase::Running, "Running")
        } else if let Some(label) = download_label.as_deref() {
            (Phase::Starting, label)
        } else if gate == beta::State::Checking {
            (Phase::Starting, "Checking beta access...")
        } else if ui.pending == Pending::Launching {
            (Phase::Starting, "Launching...")
        } else {
            (Phase::Idle, "Play")
        };
        let notice = ui
            .error
            .clone()
            .or_else(|| account_error(snapshot))
            .or_else(|| exit_message(snapshot))
            .or_else(|| snapshot.warning.clone())
            .map(|text| (text, true));
        Self {
            phase,
            label: label.to_owned(),
            status: format!("Running • {version}"),
            can_launch: !busy
                && snapshot.client_available
                && !running
                && !downloading
                && gate != beta::State::Checking,
            can_pick_version: !busy && !running && !downloading,
            stop_enabled: !busy,
            notice,
            safe_mode: snapshot.preferences.safe_mode,
            safe_mode_enabled: !busy && !running,
            beta_locked: (gate == beta::State::Locked).then(|| {
                if snapshot.account.beta.offline {
                    "Could not reach the beta server. Check your connection.".to_owned()
                } else {
                    "Mako is not open for your account right now. Check again later.".to_owned()
                }
            }),
            files: files_line(&snapshot.files, running, ui.files_speed),
            cards: cards(versions::VERSIONS, &version, &snapshot.offers),
            account: super::accounts::Model::build(snapshot, ui.pending),
            version,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use mako_launcher_core::account::View;
    use mako_launcher_core::download::{DownloadPhase, Progress};
    use mako_launcher_core::preferences::Preferences;
    use mako_launcher_core::process::Session;

    use super::*;

    pub fn snapshot() -> Snapshot {
        Snapshot {
            preferences: Preferences::default(),
            client_available: true,
            session: Session::default(),
            warning: None,
            account: View {
                available: true,
                accounts: Vec::new(),
                dev_build: false,
                warning: None,
                beta: beta::View {
                    state: beta::State::Open,
                    offline: false,
                },
                phase: AccountPhase::SignedOut,
            },
            files: Files {
                ready: true,
                progress: Progress::Idle,
            },
            offers: version_offers::View::default(),
        }
    }

    fn sign_in(snapshot: &mut Snapshot) {
        snapshot.account.phase = AccountPhase::SignedIn {
            name: "Player".into(),
            uuid: "u".into(),
            head: None,
        };
    }

    fn notice_text(state: &Snapshot) -> Option<String> {
        Model::build(state, &Ui::default())
            .notice
            .map(|(text, _)| text)
    }

    #[test]
    fn idle_is_ready_to_play() {
        let model = Model::build(&snapshot(), &Ui::default());
        assert_eq!(model.phase, Phase::Idle);
        assert_eq!(model.label, "Play");
        assert_eq!(model.version, "1.8.9");
        assert!(model.can_launch && model.can_pick_version);
        assert_eq!(model.notice, None);
        assert_eq!(model.beta_locked, None);
    }

    #[test]
    fn running_shows_the_state_and_locks_play_and_the_picker() {
        let mut state = snapshot();
        state.session.running = true;
        let model = Model::build(&state, &Ui::default());
        assert_eq!(model.phase, Phase::Running);
        assert_eq!(model.label, "Running");
        assert_eq!(model.status, "Running • 1.8.9");
        assert!(!model.can_launch && !model.can_pick_version && model.stop_enabled);
    }

    #[test]
    fn an_action_in_flight_disables_everything_and_says_launching() {
        let ui = Ui {
            pending: Pending::Launching,
            ..Ui::default()
        };
        let model = Model::build(&snapshot(), &ui);
        assert_eq!(
            (model.phase, model.label.as_str()),
            (Phase::Starting, "Launching...")
        );
        assert!(!model.can_launch && !model.can_pick_version && !model.stop_enabled);
    }

    #[test]
    fn a_missing_client_disables_play_and_explains() {
        let mut state = snapshot();
        state.client_available = false;
        assert!(!Model::build(&state, &Ui::default()).can_launch);
        assert!(notice_text(&state).is_some_and(|text| text.contains("missing")));
    }

    #[test]
    fn exit_notices_name_the_cause() {
        let mut state = snapshot();
        state.session.failed = true;
        state.session.exit_code = Some(3);
        assert_eq!(
            notice_text(&state).as_deref(),
            Some("Game exited with code 3. Open Client Log for details.")
        );
        state.session.exit_code = None;
        assert!(notice_text(&state).is_some_and(|text| text.contains("stopped unexpectedly")));
        state.session.exit_code = Some(MISSING_FILES_EXIT_CODE);
        assert!(notice_text(&state).is_some_and(|text| text.contains("files are missing")));
        state.session.running = true;
        assert_eq!(notice_text(&state), None);
    }

    #[test]
    fn an_action_error_wins_over_the_warning() {
        let mut state = snapshot();
        state.warning = Some("warning".into());
        let ui = Ui {
            error: Some("error".into()),
            ..Ui::default()
        };
        assert_eq!(
            Model::build(&state, &ui).notice,
            Some(("error".into(), true))
        );
        assert_eq!(notice_text(&state).as_deref(), Some("warning"));
    }

    #[test]
    fn safe_mode_shows_the_notice_and_the_leave_button_follows_the_game() {
        let mut state = snapshot();
        state.preferences.safe_mode = true;
        let model = Model::build(&state, &Ui::default());
        assert!(model.safe_mode && model.safe_mode_enabled);
        state.session.running = true;
        assert!(!Model::build(&state, &Ui::default()).safe_mode_enabled);
    }

    #[test]
    fn the_beta_gate_only_counts_for_a_signed_in_player() {
        let mut state = snapshot();
        state.account.beta.state = beta::State::Locked;
        assert_eq!(Model::build(&state, &Ui::default()).beta_locked, None);
        sign_in(&mut state);
        let model = Model::build(&state, &Ui::default());
        assert!(
            model
                .beta_locked
                .is_some_and(|text| text.contains("not open"))
        );
        state.account.beta.offline = true;
        assert!(
            Model::build(&state, &Ui::default())
                .beta_locked
                .is_some_and(|text| text.contains("beta server"))
        );
        state.account.beta.state = beta::State::Checking;
        let model = Model::build(&state, &Ui::default());
        assert_eq!(model.label, "Checking beta access...");
        assert!(!model.can_launch);
        state.account.dev_build = true;
        assert_eq!(Model::build(&state, &Ui::default()).phase, Phase::Idle);
    }

    #[test]
    fn sign_in_is_needed_only_when_accounts_exist_and_nobody_is_signed_in() {
        let mut state = snapshot();
        assert!(needs_sign_in(&state));
        sign_in(&mut state);
        assert!(!needs_sign_in(&state));
        let mut dev = snapshot();
        dev.account.dev_build = true;
        assert!(!needs_sign_in(&dev));
    }

    #[test]
    fn version_cards_group_the_families_oldest_first() {
        let mut offers = version_offers::View::default();
        offers.open.insert("1.21".into(), true);
        let cards = cards(versions::VERSIONS, "1.8.9", &offers);
        let names: Vec<_> = cards.iter().map(|card| card.name.as_str()).collect();
        assert_eq!(names, ["Mako 1.8.9", "Mako 1.21.11", "Mako 26.x"]);
        assert!(cards[0].ready && cards[0].selected);
        assert_eq!(cards[0].id, "1.8.9");
        assert_eq!(cards[0].summary, "Legacy PvP");
        assert_eq!(cards[1].id, "1.21.11");
        assert_eq!(cards[1].summary, "Modern SMP");
        assert_eq!(cards[0].art, 0);
        assert_eq!((cards[1].art, cards[2].art), (1, 2));
        assert!(!cards[2].ready && !cards[2].selected);
        assert_eq!(cards[2].summary, "5 versions");
    }

    #[test]
    fn the_server_opens_a_card_and_gives_it_a_picture() {
        let mut state = snapshot();
        let before = &Model::build(&state, &Ui::default()).cards[1];
        assert_eq!(before.ready, mako_launcher_core::account::DEV_BUILD);
        assert_eq!(before.picture, None);
        state.offers.open.insert("1.21".into(), true);
        state.offers.pictures.insert("1.21".into(), "a.jpg".into());
        let cards = Model::build(&state, &Ui::default()).cards;
        assert!(cards[1].ready);
        assert_eq!(cards[1].picture.as_deref(), Some(Path::new("a.jpg")));
        assert!(cards[0].ready && cards[0].picture.is_none());
        assert_eq!(art_of("27"), 3);
    }

    fn downloading(state: &mut Snapshot) {
        state.files = Files {
            ready: false,
            progress: Progress::Running {
                version: "1.8.9".into(),
                phase: DownloadPhase::AssetObjects,
                done: 420,
                total: 726,
                bytes_done: 44_040_192,
                bytes_total: 104_857_600,
                percent: 45,
            },
        };
    }

    #[test]
    fn a_download_locks_play_and_the_picker_and_shows_the_line() {
        let mut state = snapshot();
        downloading(&mut state);
        let model = Model::build(&state, &Ui::default());
        assert_eq!(
            (model.phase, model.label.as_str()),
            (Phase::Starting, "Downloading… 45%")
        );
        assert!(!model.can_launch && !model.can_pick_version);
        assert!(model.files.is_some_and(|line| !line.failed));
    }

    #[test]
    fn a_failed_download_shows_the_line_until_the_game_runs_or_the_files_are_ready() {
        let mut state = snapshot();
        state.files = Files {
            ready: false,
            progress: Progress::Failed {
                version: "1.8.9".into(),
                message: "offline".into(),
            },
        };
        let model = Model::build(&state, &Ui::default());
        assert!(model.files.is_some_and(|line| line.failed));
        assert!(model.can_launch);
        state.session.running = true;
        assert_eq!(Model::build(&state, &Ui::default()).files, None);
        state.session.running = false;
        state.files.ready = true;
        assert_eq!(Model::build(&state, &Ui::default()).files, None);
    }

    #[test]
    fn a_cancelled_or_finished_download_shows_nothing() {
        let mut state = snapshot();
        state.files.progress = Progress::Cancelled;
        let model = Model::build(&state, &Ui::default());
        assert_eq!((model.files, model.label.as_str()), (None, "Play"));
    }
}
