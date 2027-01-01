use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use mako_auth::channel::{AccountInfo, AddProgress};
use mako_auth::{Account, Auth, AuthError, Endpoints, GameSession};
use serde::Serialize;

use crate::beta::{self, Beta};
use crate::keychain::TokenStore;
use crate::roster::Roster;

pub const DEFAULT_CLIENT_ID: &str = "da60a994-91b6-429f-b875-ae0dbd7a5baa";
const REFRESH_MARGIN: Duration = Duration::from_secs(60 * 60);
const OWNER_FRESH: Duration = Duration::from_secs(15 * 60);
const WARM_AFTER: Duration = Duration::from_secs(3 * 60);
const KEEP_WARM_AFTER: Duration = Duration::from_secs(12 * 60);
/// How often an open launcher calls [`Accounts::keep_session_warm`].
pub const KEEP_WARM_EVERY: Duration = Duration::from_secs(2 * 60);
const MAX_SKIN_BYTES: u64 = 256 * 1024;
const NO_SIGN_IN: &str =
    "This build of the launcher has no Microsoft sign-in, so it cannot start the game.";
const BETA_REQUIRED: &str = "Mako is not open for your account right now. Check again later.";
const BETA_CHECKING: &str = "Checking your beta access. Try again in a moment.";
const KEYCHAIN_REMOVE: &str = "The saved sign-in could not be removed from the system keychain.";
const NOT_LISTED: &str = "That account is not in the list.";
const LIST_FULL: &str = "The account list is full. Remove an account before adding another.";
const SIGN_IN_CANCELLED: &str = "Sign-in was cancelled.";
const BETA_WAIT: Duration = Duration::from_secs(15);
const SIGN_IN_TO_PLAY: &str =
    "Sign in with a Microsoft account that owns Minecraft: Java Edition to play.";

fn valid_client_id(id: &str) -> bool {
    let groups: Vec<&str> = id.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(group, len)| group.len() == len && group.bytes().all(|c| c.is_ascii_hexdigit()))
}

pub fn client_id(built_in: Option<&str>, runtime: Option<&str>) -> Option<String> {
    let id = match runtime.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => id,
        None => built_in.map_or(DEFAULT_CLIENT_ID, str::trim),
    };
    valid_client_id(id).then(|| id.to_ascii_lowercase())
}

pub const DEV_BUILD: bool = cfg!(feature = "dev");

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Phase {
    SignedOut,
    Starting,
    Browser,
    Waiting {
        user_code: String,
        verification_uri: String,
    },
    Checking,
    SignedIn {
        name: String,
        uuid: String,
        head: Option<String>,
    },
    Failed {
        message: String,
    },
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Listed {
    pub uuid: String,
    pub name: String,
    pub active: bool,
    pub head: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct View {
    pub available: bool,
    pub accounts: Vec<Listed>,
    pub dev_build: bool,
    pub warning: Option<String>,
    pub beta: beta::View,
    #[serde(flatten)]
    pub phase: Phase,
}

/// What a new try of the saved sign-in brought.
#[derive(Debug, PartialEq, Eq)]
pub enum Saved {
    Works,
    /// It could not be checked now, for this reason. Nothing says that it is no longer good.
    Later(String),
    /// Only a new sign-in helps.
    SignInAgain,
}

/// Why there is no session for a launch.
enum Refused {
    Here(&'static str),
    Auth(AuthError),
}

impl Refused {
    fn text(&self) -> String {
        match self {
            Self::Here(text) => (*text).into(),
            Self::Auth(AuthError::NotConfigured) => SIGN_IN_TO_PLAY.into(),
            Self::Auth(AuthError::Offline) => format!("{} {SIGN_IN_TO_PLAY}", AuthError::Offline),
            Self::Auth(error) => error.to_string(),
        }
    }
}

/// Whether the same request can work a little later: no connection, or a server that is busy or broken.
fn passes(error: &AuthError) -> bool {
    match error {
        AuthError::Offline | AuthError::RateLimited | AuthError::Setup => true,
        AuthError::Status { status, .. } => *status == 429 || *status >= 500,
        _ => false,
    }
}

struct Inner {
    phase: Phase,
    account: Option<Account>,
    verified: Option<Instant>,
    attempt: u64,
    cancel: Arc<AtomicBool>,
    warning: Option<String>,
    /// Why the last try to add an account failed, while the account from before stays signed in.
    add_failed: Option<String>,
    roster: Roster,
}

pub struct Accounts {
    client_id: Option<String>,
    dev_build: bool,
    endpoints: Endpoints,
    store: TokenStore,
    skin_cache: Option<PathBuf>,
    roster_path: Option<PathBuf>,
    beta: Arc<Beta>,
    verify: Mutex<()>,
    /// The heads of the listed accounts by skin hash.
    heads: Mutex<HashMap<String, String>>,
    inner: Mutex<Inner>,
}

fn read_cached_skin(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_SKIN_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_SKIN_BYTES).then_some(bytes)
}

fn cache_skin(path: &Path, skin: &[u8]) {
    if skin.len() as u64 > MAX_SKIN_BYTES {
        return;
    }
    if let Some(parent) = path.parent()
        && std::fs::create_dir_all(parent).is_ok()
    {
        let _ = std::fs::write(path, skin);
    }
}

fn head_data_url(skin: &[u8]) -> Option<String> {
    // As the game shows it: old skins without transparency have a solid black hat layer that must not be drawn.
    let image = mako_assets::player_skin(skin).ok()?;
    let pixel = |x: usize, y: usize| {
        let at = (y * 64 + x) * 4;
        image.rgba.get(at..at + 4)
    };
    let mut rgba = Vec::with_capacity(8 * 8 * 4);
    for y in 0..8 {
        for x in 0..8 {
            let face = pixel(8 + x, 8 + y)?;
            let hat = pixel(40 + x, 8 + y)?;
            rgba.extend_from_slice(if hat[3] > 0 { hat } else { face });
        }
    }
    for alpha in rgba.iter_mut().skip(3).step_by(4) {
        *alpha = 255;
    }
    let png = mako_assets::encode_png(&mako_assets::Image {
        width: 8,
        height: 8,
        rgba,
    })
    .ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    ))
}

fn open_microsoft(url: &str) -> Result<(), AuthError> {
    let url = url::Url::parse(url).map_err(|_| AuthError::BrowserUnavailable)?;
    let microsoft = matches!(
        (url.host_str(), url.path()),
        (
            Some("login.microsoftonline.com"),
            "/consumers/oauth2/v2.0/authorize"
        ) | (
            Some("www.microsoft.com" | "microsoft.com"),
            "/link" | "/devicelogin"
        ) | (Some("aka.ms"), "/devicelogin")
    );
    if !microsoft
        || url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return Err(AuthError::BrowserUnavailable);
    }
    spawn_browser(url.as_str())
}

pub(crate) fn spawn_browser(url: &str) -> Result<(), AuthError> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    let mut child = command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| AuthError::BrowserUnavailable)?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

impl Accounts {
    pub fn new(
        client_id: Option<String>,
        dev_build: bool,
        endpoints: Endpoints,
        store: TokenStore,
        skin_cache: Option<PathBuf>,
        roster_path: Option<PathBuf>,
        beta_path: Option<PathBuf>,
    ) -> Self {
        let roster = roster_path.as_deref().map(Roster::load).unwrap_or_default();
        Self {
            client_id,
            dev_build,
            beta: Arc::new(Beta::new(endpoints.clone(), beta_path)),
            endpoints,
            store,
            skin_cache,
            roster_path,
            verify: Mutex::new(()),
            heads: Mutex::default(),
            inner: Mutex::new(Inner {
                phase: Phase::SignedOut,
                account: None,
                verified: None,
                attempt: 0,
                cancel: Arc::new(AtomicBool::new(false)),
                warning: None,
                add_failed: None,
                roster,
            }),
        }
    }

    fn persist_roster(&self) {
        if let (Some(path), Some(roster)) = (
            self.roster_path.as_deref(),
            self.with(|inner| inner.roster.clone()),
        ) {
            let _ = roster.save(path);
        }
    }

    fn active_id(&self) -> Option<String> {
        self.with(|inner| inner.roster.active().map(str::to_string))
            .flatten()
    }

    fn with<T>(&self, action: impl FnOnce(&mut Inner) -> T) -> Option<T> {
        self.inner.lock().ok().map(|mut inner| action(&mut inner))
    }

    pub fn view(&self) -> View {
        let (phase, warning, roster) = self
            .with(|inner| {
                (
                    inner.phase.clone(),
                    inner.add_failed.clone().or_else(|| inner.warning.clone()),
                    inner.roster.clone(),
                )
            })
            .unwrap_or((Phase::SignedOut, None, Roster::default()));
        let accounts = roster
            .entries()
            .iter()
            .map(|entry| Listed {
                uuid: entry.uuid.clone(),
                name: entry.name.clone(),
                active: roster.active() == Some(entry.uuid.as_str()),
                head: entry.skin.as_deref().and_then(|hash| self.known_head(hash)),
            })
            .collect();
        View {
            available: self.client_id.is_some(),
            accounts,
            dev_build: self.dev_build,
            warning,
            beta: if self.dev_build {
                beta::View {
                    state: beta::State::Open,
                    offline: false,
                }
            } else {
                self.beta.view()
            },
            phase,
        }
    }

    pub fn launch_session(&self) -> Result<Option<GameSession>, String> {
        self.with(|inner| inner.add_failed = None);
        if self.dev_build
            && !self
                .with(|inner| matches!(inner.phase, Phase::SignedIn { .. }))
                .unwrap_or(false)
        {
            return Ok(None);
        }
        if !self.dev_build {
            drop(self.verify.lock());
            match self.beta.view().state {
                beta::State::Open => {}
                beta::State::Checking => self.wait_for_beta()?,
                beta::State::Locked => return Err(BETA_REQUIRED.into()),
            }
        }
        self.session_for_launch().map(Some)
    }

    fn auth(&self) -> Result<Auth, AuthError> {
        Auth::new(self.endpoints.clone())
    }

    fn cached_head(&self, hash: &str) -> Option<String> {
        let path = self.skin_cache.as_ref()?.join(format!("{hash}.png"));
        head_data_url(&read_cached_skin(&path)?)
    }

    /// [`Self::cached_head`] for every view: the file is read once.
    fn known_head(&self, hash: &str) -> Option<String> {
        let mut heads = self.heads.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(head) = heads.get(hash) {
            return Some(head.clone());
        }
        let head = self.cached_head(hash)?;
        heads.insert(hash.to_owned(), head.clone());
        Some(head)
    }

    fn head(&self, skin_url: &str) -> Option<String> {
        let hash = mako_auth::texture_hash(skin_url)?;
        let cached = self
            .skin_cache
            .as_ref()
            .map(|dir| dir.join(format!("{hash}.png")));
        if let Some(head) = self.cached_head(hash) {
            return Some(head);
        }
        let skin = self.auth().ok()?.fetch_skin(skin_url).ok()?;
        let head = head_data_url(&skin)?;
        if let Some(path) = cached {
            cache_skin(&path, &skin);
        }
        Some(head)
    }

    fn next_attempt(&self, phase: Phase) -> Option<(u64, Arc<AtomicBool>)> {
        self.with(|inner| {
            inner.cancel.store(true, Ordering::SeqCst);
            inner.cancel = Arc::new(AtomicBool::new(false));
            inner.attempt += 1;
            inner.phase = phase;
            inner.add_failed = None;
            (inner.attempt, inner.cancel.clone())
        })
    }

    fn set_phase(&self, attempt: u64, phase: Phase) -> bool {
        self.with(|inner| {
            if inner.attempt != attempt {
                return false;
            }
            inner.phase = phase;
            true
        })
        .unwrap_or(false)
    }

    fn signed_in(&self, attempt: u64, account: Account, migrate: bool) {
        if self.with(|inner| inner.attempt != attempt).unwrap_or(true) {
            return;
        }
        let uuid = account.profile.uuid.clone();
        let listed = self
            .with(|inner| {
                (inner.attempt == attempt).then(|| inner.roster.add(&uuid, &account.profile.name))
            })
            .flatten();
        let Some(listed) = listed else {
            return;
        };
        if !listed {
            if self.keep_signed_in(attempt, LIST_FULL) {
                return;
            }
            self.with(|inner| {
                if inner.attempt == attempt {
                    inner.account = None;
                    inner.phase = Phase::Failed {
                        message: LIST_FULL.into(),
                    };
                }
            });
            return;
        }
        self.persist_roster();
        let saved = self.store.save(Some(&uuid), &account.refresh_token);
        if migrate && saved.is_ok() {
            let _ = self.store.delete(None);
        }
        let warning = saved
            .err()
            .map(|_| "Your sign-in could not be saved in the system keychain, so you will need to sign in again next time.".to_string());
        let skin_url = account.profile.skin_url.as_deref();
        let head = skin_url.and_then(|url| self.head(url));
        let skin = skin_url.and_then(mako_auth::texture_hash);
        if self
            .with(|inner| inner.roster.set_skin(&uuid, skin))
            .unwrap_or(false)
        {
            self.persist_roster();
        }
        let session = GameSession::from_account(&account);
        let current = self
            .with(|inner| {
                if inner.attempt != attempt {
                    return false;
                }
                inner.phase = Phase::SignedIn {
                    name: account.profile.name.clone(),
                    uuid: account.profile.uuid.clone(),
                    head,
                };
                inner.account = Some(account);
                inner.verified = Some(Instant::now());
                inner.warning = warning;
                true
            })
            .unwrap_or(false);
        if current && !self.dev_build {
            self.beta.start(session, false);
        }
    }

    fn failed(&self, attempt: u64, error: &AuthError, account: Option<&str>) {
        if *error == AuthError::SignInExpired
            && let Some(uuid) = account
        {
            let _ = self.store.delete(Some(uuid));
            if self
                .with(|inner| inner.roster.remove(uuid))
                .unwrap_or(false)
            {
                self.persist_roster();
            }
        }
        self.with(|inner| {
            if inner.attempt == attempt {
                inner.account = None;
                inner.phase = if *error == AuthError::Cancelled {
                    Phase::SignedOut
                } else {
                    Phase::Failed {
                        message: error.to_string(),
                    }
                };
            }
        });
    }

    /// A new sign-in failed. The account that was signed in before stays that; false when there is none.
    fn keep_signed_in(&self, attempt: u64, message: &str) -> bool {
        let Some(before) = self.saved_phase() else {
            return false;
        };
        let Phase::SignedIn { uuid, .. } = &before else {
            return false;
        };
        let active = uuid.clone();
        self.with(|inner| {
            let signed_in = inner
                .account
                .as_ref()
                .is_some_and(|account| account.profile.uuid.eq_ignore_ascii_case(&active));
            if inner.attempt == attempt && signed_in {
                inner.phase = before;
                inner.add_failed = Some(message.into());
            }
            signed_in
        })
        .unwrap_or(false)
    }

    pub fn sign_in(
        self: &Arc<Self>,
        via_link: bool,
        returned: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        self.sign_in_with(via_link, open_microsoft, returned)
    }

    fn sign_in_with(
        self: &Arc<Self>,
        via_link: bool,
        open: impl FnOnce(&str) -> Result<(), AuthError> + Send + 'static,
        returned: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        let client_id = self.client_id.clone().ok_or(NO_SIGN_IN)?;
        let (attempt, cancel) = self
            .next_attempt(Phase::Starting)
            .ok_or("Sign-in state is unavailable.")?;
        let accounts = self.clone();
        std::thread::spawn(move || {
            let run = || -> Result<Account, AuthError> {
                let auth = accounts.auth()?;
                let cancelled = || cancel.load(Ordering::SeqCst);
                let tokens = if via_link {
                    let code = auth.start_device_code(&client_id)?;
                    if !accounts.set_phase(
                        attempt,
                        Phase::Waiting {
                            user_code: code.user_code.clone(),
                            verification_uri: code.verification_uri.clone(),
                        },
                    ) {
                        return Err(AuthError::Cancelled);
                    }
                    let _ = open(&code.verification_uri);
                    auth.wait_for_device_code(&client_id, &code, &cancelled)?
                } else {
                    let sign_in = auth.start_browser_sign_in(&client_id)?;
                    if !accounts.set_phase(attempt, Phase::Browser) {
                        return Err(AuthError::Cancelled);
                    }
                    open(sign_in.authorization_url().as_str())?;
                    auth.finish_browser_sign_in(&client_id, sign_in, &cancelled)?
                };
                accounts.set_phase(attempt, Phase::Checking);
                returned();
                auth.complete_sign_in(tokens)
            };
            match run() {
                Ok(account) => {
                    accounts.signed_in(attempt, account, false);
                }
                Err(error) => {
                    if !accounts.keep_signed_in(attempt, &error.to_string()) {
                        accounts.failed(attempt, &error, None);
                    }
                }
            }
        });
        Ok(())
    }

    /// Whether a sign-in waits for the player or for the servers.
    pub fn signing_in(&self) -> bool {
        self.with(|inner| {
            matches!(
                inner.phase,
                Phase::Starting | Phase::Browser | Phase::Waiting { .. } | Phase::Checking
            )
        })
        .unwrap_or(true)
    }

    pub fn cancel_sign_in(self: &Arc<Self>) {
        let cancelled = self
            .with(|inner| {
                if matches!(
                    inner.phase,
                    Phase::Starting | Phase::Browser | Phase::Waiting { .. }
                ) {
                    inner.cancel.store(true, Ordering::SeqCst);
                    inner.attempt += 1;
                    inner.phase = Phase::SignedOut;
                    return true;
                }
                false
            })
            .unwrap_or(false);
        if cancelled && self.active_id().is_some() {
            self.restore();
        }
    }

    pub fn recheck_beta(&self) {
        if self.dev_build {
            return;
        }
        let session = self
            .with(|inner| inner.account.as_ref().map(GameSession::from_account))
            .flatten();
        if let Some(session) = session {
            self.beta.start(session, true);
        }
    }

    pub fn active_player(&self) -> Option<(String, String)> {
        self.with(|inner| match &inner.phase {
            Phase::SignedIn { name, uuid, .. } => Some((uuid.clone(), name.clone())),
            _ => None,
        })
        .flatten()
    }

    pub fn sign_out(self: &Arc<Self>) -> Result<(), String> {
        self.beta.forget();
        match self.active_id() {
            Some(uuid) => self.remove_account(&uuid),
            None => {
                self.next_attempt(Phase::SignedOut);
                self.with(|inner| {
                    inner.account = None;
                    inner.warning = None;
                });
                self.store.delete(None).map_err(|_| KEYCHAIN_REMOVE.into())
            }
        }
    }

    pub fn remove_account(self: &Arc<Self>, uuid: &str) -> Result<(), String> {
        let (removed, was_active) = self
            .with(|inner| {
                let was_active = inner.roster.active() == Some(uuid);
                (inner.roster.remove(uuid), was_active)
            })
            .unwrap_or((false, false));
        if !removed {
            return Err(NOT_LISTED.into());
        }
        self.persist_roster();
        let deleted = self.store.delete(Some(uuid));
        if was_active {
            self.beta.forget();
            self.next_attempt(Phase::SignedOut);
            self.with(|inner| {
                inner.account = None;
                inner.warning = None;
            });
            if self.active_id().is_some() {
                self.restore();
            }
        }
        deleted.map_err(|_| KEYCHAIN_REMOVE.into())
    }

    pub fn switch_account(self: &Arc<Self>, uuid: &str) -> Result<(), String> {
        let switched = self
            .with(|inner| {
                let switched = inner.roster.switch(uuid);
                if switched {
                    inner.account = None;
                    inner.warning = None;
                }
                switched
            })
            .unwrap_or(false);
        if !switched {
            return Err(NOT_LISTED.into());
        }
        self.persist_roster();
        self.beta.forget();
        self.restore();
        Ok(())
    }

    pub fn session_for_game(&self, uuid: &str) -> Result<GameSession, String> {
        if self.client_id.is_none() {
            return Err(NO_SIGN_IN.into());
        }
        if self.active_id().as_deref() != Some(uuid) {
            let switched = self
                .with(|inner| {
                    let switched = inner.roster.switch(uuid);
                    if switched {
                        inner.account = None;
                        inner.warning = None;
                    }
                    switched
                })
                .unwrap_or(false);
            if !switched {
                return Err(NOT_LISTED.into());
            }
            self.persist_roster();
            self.beta.forget();
            self.next_attempt(Phase::SignedOut);
        }
        let session = self.session_for_launch()?;
        if !self.dev_build {
            self.wait_for_beta()?;
        }
        Ok(session)
    }

    fn wait_for_beta(&self) -> Result<(), String> {
        let deadline = Instant::now() + BETA_WAIT;
        loop {
            match self.beta.view().state {
                beta::State::Open => return Ok(()),
                beta::State::Locked => return Err(BETA_REQUIRED.into()),
                beta::State::Checking if Instant::now() >= deadline => {
                    return Err(BETA_CHECKING.into());
                }
                beta::State::Checking => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }

    fn saved_phase(&self) -> Option<Phase> {
        self.with(|inner| inner.roster.active_entry().cloned())
            .flatten()
            .map(|entry| Phase::SignedIn {
                head: entry
                    .skin
                    .as_deref()
                    .and_then(|hash| self.cached_head(hash)),
                name: entry.name,
                uuid: entry.uuid,
            })
    }

    /// [`Self::restore`] without waiting for the system keychain, which can take long or ask to be unlocked:
    /// the saved account shows at once and the token is read on a worker thread.
    pub fn restore_in_background(self: &Arc<Self>) {
        if self.client_id.is_none() {
            return;
        }
        let Some(attempt) = self.with(|inner| inner.attempt) else {
            return;
        };
        if let Some(phase) = self.saved_phase() {
            self.set_phase(attempt, phase);
        }
        let accounts = self.clone();
        std::thread::spawn(move || accounts.restore_unless_changed(Some(attempt)));
    }

    pub fn restore(self: &Arc<Self>) {
        self.restore_unless_changed(None);
    }

    /// `expected` is the attempt a background restore started at; a sign-in or switch since then wins.
    fn restore_unless_changed(self: &Arc<Self>, expected: Option<u64>) {
        let Some(client_id) = self.client_id.clone() else {
            return;
        };
        let active = self.active_id();
        let token = self.store.load(active.as_deref());
        if let Some(expected) = expected {
            let stale = self
                .with(|inner| inner.attempt != expected || inner.account.is_some())
                .unwrap_or(true);
            if stale {
                return;
            }
        }
        let Ok(Some(token)) = token else {
            match expected {
                Some(expected) => {
                    self.set_phase(expected, Phase::SignedOut);
                }
                // Nothing may keep showing the account that was active before.
                None => {
                    self.next_attempt(Phase::SignedOut);
                }
            }
            return;
        };
        let shown = self.saved_phase();
        let Some((attempt, _)) = self.next_attempt(shown.unwrap_or(Phase::Checking)) else {
            return;
        };
        let accounts = self.clone();
        std::thread::spawn(move || {
            let _only_one = accounts.verify.lock().unwrap_or_else(|e| e.into_inner());
            if accounts
                .with(|inner| inner.attempt != attempt || inner.account.is_some())
                .unwrap_or(true)
            {
                return;
            }
            match accounts
                .auth()
                .and_then(|auth| auth.refresh_account(&client_id, &token))
            {
                Ok(account) => {
                    accounts.signed_in(attempt, account, active.is_none());
                }
                Err(error) => {
                    if active.is_none() && error == AuthError::SignInExpired {
                        let _ = accounts.store.delete(None);
                    }
                    accounts.failed(attempt, &error, active.as_deref());
                }
            }
        });
    }

    fn session_for_launch(&self) -> Result<GameSession, String> {
        self.verified_session(true, OWNER_FRESH)
            .map_err(|refused| refused.text())
    }

    /// Checks the saved sign-in of the active account again, for a Play after a start without internet.
    pub fn retry_saved(&self) -> Saved {
        match self.verified_session(true, OWNER_FRESH) {
            Ok(_) => Saved::Works,
            Err(Refused::Here(text)) => Saved::Later(text.into()),
            Err(Refused::Auth(error)) if passes(&error) => Saved::Later(error.to_string()),
            Err(Refused::Auth(_)) => Saved::SignInAgain,
        }
    }

    /// The signed-in player, checked with Mojang like before a launch.
    pub fn verified_player(&self) -> Result<GameSession, String> {
        self.session_for_launch()
    }

    pub fn warm_session(&self) {
        self.check_again_after(WARM_AFTER);
    }

    /// Like [`Self::warm_session`] for a launcher that stays open: it checks again shortly before Play would have
    /// to, and not before.
    pub fn keep_session_warm(&self) {
        self.check_again_after(KEEP_WARM_AFTER);
    }

    fn check_again_after(&self, max_age: Duration) {
        // Without an account the saved one is still being read and checked, which this would only do a second time.
        let stale = self
            .with(|inner| {
                matches!(inner.phase, Phase::SignedIn { .. })
                    && inner.account.is_some()
                    && inner.verified.is_none_or(|at| at.elapsed() >= max_age)
            })
            .unwrap_or(false);
        if stale {
            let _ = self.verified_session(false, max_age);
        }
    }

    fn verified_session(&self, report: bool, max_age: Duration) -> Result<GameSession, Refused> {
        let client_id = self.client_id.clone().ok_or(Refused::Here(NO_SIGN_IN))?;
        let _only_one = self.verify.lock().unwrap_or_else(|e| e.into_inner());
        if self.signing_in() {
            return Err(Refused::Here("Finish signing in first."));
        }
        let (attempt, current, verified) = self
            .with(|inner| (inner.attempt, inner.account.clone(), inner.verified))
            .ok_or(Refused::Here("Sign-in state is unavailable."))?;
        let active = self.active_id();
        let current = current.filter(|account| {
            active
                .as_deref()
                .is_none_or(|id| id.eq_ignore_ascii_case(&account.profile.uuid))
        });
        let result = (|| -> Result<(Account, bool), AuthError> {
            match current {
                Some(account) if !account.expires_within(REFRESH_MARGIN) => {
                    if verified.is_some_and(|at| at.elapsed() < max_age) {
                        return Ok((account, false));
                    }
                    let profile = self.auth()?.check_owner(&account.minecraft_token)?;
                    Ok((Account { profile, ..account }, true))
                }
                Some(account) => Ok((
                    self.auth()?
                        .refresh_account(&client_id, &account.refresh_token)?,
                    true,
                )),
                None => {
                    let token = self
                        .store
                        .load(active.as_deref())
                        .ok()
                        .flatten()
                        .ok_or(AuthError::NotConfigured)?;
                    Ok((self.auth()?.refresh_account(&client_id, &token)?, true))
                }
            }
        })();
        match result {
            Ok((account, checked)) => {
                let session = GameSession::from_account(&account);
                let rotated = self
                    .with(|inner| inner.account.as_ref().map(|a| a.refresh_token.clone()))
                    .flatten()
                    .is_none_or(|old| old != account.refresh_token);
                if rotated {
                    self.signed_in(attempt, account, false);
                } else {
                    self.with(|inner| {
                        if inner.attempt == attempt {
                            inner.account = Some(account);
                            if checked {
                                inner.verified = Some(Instant::now());
                            }
                        }
                    });
                }
                Ok(session)
            }
            Err(error) => {
                if report && !matches!(error, AuthError::NotConfigured | AuthError::Offline) {
                    self.failed(attempt, &error, active.as_deref());
                }
                Err(Refused::Auth(error))
            }
        }
    }
}

impl crate::link::Provider for Arc<Accounts> {
    fn accounts(&self) -> Vec<AccountInfo> {
        self.view()
            .accounts
            .into_iter()
            .map(|listed| AccountInfo {
                uuid: listed.uuid,
                name: listed.name,
                active: listed.active,
            })
            .collect()
    }

    fn session(&self, uuid: &str) -> Result<GameSession, String> {
        self.session_for_game(uuid)
    }

    fn add_account(&self, code: bool) -> Result<(), String> {
        self.sign_in(code, || {})
    }

    fn add_progress(&self) -> Result<AddProgress, String> {
        if let Some(message) = self.with(|inner| inner.add_failed.clone()).flatten() {
            return Err(message);
        }
        match self.view().phase {
            Phase::Starting => Ok(AddProgress::Starting),
            Phase::Browser => Ok(AddProgress::Browser),
            Phase::Waiting {
                user_code,
                verification_uri,
            } => Ok(AddProgress::Code {
                user_code,
                verification_uri,
            }),
            Phase::Checking => Ok(AddProgress::Checking),
            Phase::SignedIn { .. } => Ok(AddProgress::Done),
            Phase::Failed { message } => Err(message),
            Phase::SignedOut => Err(SIGN_IN_CANCELLED.into()),
        }
    }

    fn cancel_add(&self) {
        self.cancel_sign_in();
    }

    fn remove_account(&self, uuid: &str) -> Result<(), String> {
        Accounts::remove_account(self, uuid)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use serde_json::json;

    use super::*;
    use crate::keychain::tests::MemoryItems;

    #[test]
    fn client_id_defaults_to_ours_and_can_be_overridden_or_disabled() {
        assert_eq!(client_id(None, None).as_deref(), Some(DEFAULT_CLIENT_ID));
        assert_eq!(client_id(Some(""), None), None);
        assert_eq!(client_id(Some("not-a-guid"), None), None);
        assert_eq!(
            client_id(None, Some("11111111-2222-3333-4444-555555555555")).as_deref(),
            Some("11111111-2222-3333-4444-555555555555")
        );
        assert_eq!(client_id(Some(""), Some("  ")), None);
        assert_eq!(
            client_id(None, Some("")).as_deref(),
            Some(DEFAULT_CLIENT_ID)
        );
        assert_eq!(client_id(None, Some("x")), None);
    }

    #[test]
    fn only_dev_builds_start_the_game_without_an_owner() {
        assert_eq!(DEV_BUILD, cfg!(feature = "dev"));
        let store = || TokenStore::new(Box::new(MemoryItems::default()));
        let normal = Accounts::new(None, false, Endpoints::default(), store(), None, None, None);
        assert_eq!(normal.launch_session(), Err(NO_SIGN_IN.to_string()));
        assert!(!normal.view().dev_build);
        let signed_out = Accounts::new(
            Some(DEFAULT_CLIENT_ID.into()),
            false,
            Endpoints::default(),
            store(),
            None,
            None,
            None,
        );
        assert_eq!(
            signed_out.launch_session(),
            Err(SIGN_IN_TO_PLAY.to_string())
        );
        let dev = Accounts::new(None, true, Endpoints::default(), store(), None, None, None);
        assert_eq!(dev.launch_session(), Ok(None));
        assert!(dev.view().dev_build);
    }

    fn png(width: u32, height: u32, color: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
        let mut rgba = Vec::new();
        for y in 0..height as usize {
            for x in 0..width as usize {
                rgba.extend_from_slice(&color(x, y));
            }
        }
        mako_assets::encode_png(&mako_assets::Image {
            width,
            height,
            rgba,
        })
        .unwrap()
    }

    #[test]
    fn skin_head_uses_the_face_with_the_hat_layer_on_top() {
        let skin = png(64, 64, |x, y| match (x, y) {
            (40, 8) => [1, 2, 3, 255],
            (8..16, 8..16) => [200, 100, 50, 255],
            _ => [0, 0, 0, 0],
        });
        let url = head_data_url(&skin).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(url.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        let head = mako_assets::decode_png(&bytes).unwrap();
        assert_eq!((head.width, head.height), (8, 8));
        assert_eq!(&head.rgba[..4], &[1, 2, 3, 255]);
        assert_eq!(&head.rgba[4..8], &[200, 100, 50, 255]);
        assert!(head_data_url(&png(32, 32, |_, _| [0; 4])).is_none());
        assert!(head_data_url(b"not a png").is_none());
    }

    #[test]
    fn an_old_skin_without_transparency_has_a_face_and_no_black_hat() {
        let skin = png(64, 32, |x, y| match (x, y) {
            (32.., 0..16) => [0, 0, 0, 255],
            _ => [200, 100, 50, 255],
        });
        let url = head_data_url(&skin).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(url.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        let head = mako_assets::decode_png(&bytes).unwrap();
        assert!(
            head.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| *pixel == [200, 100, 50, 255])
        );
    }

    fn skin(face: [u8; 4]) -> Vec<u8> {
        png(64, 64, |x, y| match (x, y) {
            (8..16, 8..16) => face,
            _ => [0, 0, 0, 0],
        })
    }

    fn head_color(head: &str) -> [u8; 4] {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(head.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        let image = mako_assets::decode_png(&bytes).unwrap();
        image.rgba[..4].try_into().unwrap()
    }

    #[test]
    fn skins_are_cached_by_texture_hash_and_reused_without_a_download() {
        let mock = mock(true);
        let cache = std::env::temp_dir().join(format!("mako-skin-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let accounts = Accounts::new(
            None,
            false,
            Endpoints::local(&mock.base),
            TokenStore::new(Box::new(MemoryItems::default())),
            Some(cache.clone()),
            None,
            None,
        );
        let fetched = accounts
            .head("https://textures.minecraft.net/texture/abc123")
            .unwrap();
        assert_eq!(head_color(&fetched), [9, 8, 7, 255]);
        assert_eq!(
            std::fs::read(cache.join("abc123.png")).unwrap(),
            skin([9, 8, 7, 255])
        );
        std::fs::write(cache.join("cafe.png"), skin([1, 1, 1, 255])).unwrap();
        let cached = accounts
            .head("https://textures.minecraft.net/texture/cafe")
            .unwrap();
        assert_eq!(head_color(&cached), [1, 1, 1, 255]);
        assert!(
            accounts
                .head("https://textures.minecraft.net/texture/beef")
                .is_none()
        );
        assert!(!cache.join("beef.png").exists());
        assert!(
            accounts
                .head("https://evil.example/texture/abc123")
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&cache);
    }

    struct Mock {
        base: String,
        requests: Arc<std::sync::atomic::AtomicUsize>,
        refreshes: Arc<std::sync::atomic::AtomicUsize>,
        /// 200 as usual, another status for every answer, or 0 to hang up without one.
        status: Arc<std::sync::atomic::AtomicU16>,
    }

    fn mock(owns: bool) -> Mock {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = requests.clone();
        let refreshes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let refreshed = refreshes.clone();
        let status = Arc::new(std::sync::atomic::AtomicU16::new(200));
        let answers = status.clone();
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Read, Write};
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                // The launcher asks our own service in the background, at any moment after the sign-in.
                if !path.starts_with("/v1/") {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:")
                    {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let status = answers.load(Ordering::SeqCst);
                if status == 0 {
                    continue;
                }
                if path == "/oauth2/v2.0/token" {
                    refreshed.fetch_add(1, Ordering::SeqCst);
                }
                let reply = match path.as_str() {
                    "/oauth2/v2.0/devicecode" => {
                        json!({"device_code": "D", "user_code": "ABCD", "verification_uri": "https://www.microsoft.com/link", "expires_in": 60, "interval": 0})
                    }
                    "/oauth2/v2.0/token" => {
                        json!({"access_token": "MS", "refresh_token": format!("R{}", body.len())})
                    }
                    "/user/authenticate" | "/xsts/authorize" => {
                        json!({"Token": "X", "DisplayClaims": {"xui": [{"uhs": "U"}]}})
                    }
                    "/authentication/login_with_xbox" => {
                        json!({"access_token": "MC", "expires_in": 86400})
                    }
                    "/entitlements/mcstore" if owns => {
                        json!({"items": [{"name": "game_minecraft"}]})
                    }
                    "/entitlements/mcstore" => json!({"items": []}),
                    _ => {
                        json!({"id": "069a79f444e94726a5befca90e38aaf5", "name": "Notch", "skins": []})
                    }
                };
                let body = if path == "/texture/abc123" {
                    skin([9, 8, 7, 255])
                } else {
                    reply.to_string().into_bytes()
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
            }
        });
        Mock {
            base,
            requests,
            refreshes,
            status,
        }
    }

    fn accounts_with(
        mock: &Mock,
        items: &MemoryItems,
        client: Option<&str>,
        roster: Option<&Path>,
    ) -> Arc<Accounts> {
        Arc::new(Accounts::new(
            client.map(str::to_string),
            false,
            Endpoints::local(&mock.base),
            TokenStore::new(Box::new(items.clone())),
            None,
            roster.map(Path::to_path_buf),
            None,
        ))
    }

    fn accounts(mock: &Mock, items: &MemoryItems, client: Option<&str>) -> Arc<Accounts> {
        accounts_with(mock, items, client, None)
    }

    fn wait_for(accounts: &Accounts, done: impl Fn(&Phase) -> bool) -> Phase {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let phase = accounts.view().phase;
            if done(&phase) || Instant::now() > deadline {
                return phase;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn sign_in_saves_only_the_refresh_token_and_launch_gets_a_session() {
        let mock = mock(true);
        let items = MemoryItems::default();
        let path = temp_roster("sign-in");
        let accounts = accounts_with(&mock, &items, Some(DEFAULT_CLIENT_ID), Some(&path));
        assert!(accounts.session_for_launch().is_err());
        let returned = Arc::new(AtomicBool::new(false));
        let flag = returned.clone();
        accounts
            .sign_in_with(true, |_| Ok(()), move || flag.store(true, Ordering::SeqCst))
            .unwrap();
        let phase = wait_for(&accounts, |p| {
            matches!(p, Phase::SignedIn { .. } | Phase::Failed { .. })
        });
        assert_eq!(
            phase,
            Phase::SignedIn {
                name: "Notch".into(),
                uuid: "069a79f444e94726a5befca90e38aaf5".into(),
                head: None
            }
        );
        assert!(returned.load(Ordering::SeqCst));
        let stored = items.0.lock().unwrap().clone();
        assert_eq!(stored.len(), 1);
        assert!(stored.values().all(|v| v.starts_with(b"R")));
        let session = accounts.session_for_launch().unwrap();
        assert_eq!(session.name, "Notch");
        assert_eq!(session.access_token.expose(), "MC");
        let view = serde_json::to_string(&accounts.view()).unwrap();
        assert!(!view.contains("\"MC\"") && !view.contains("\"R"));

        let restored = accounts_with(&mock, &items, Some(DEFAULT_CLIENT_ID), Some(&path));
        restored.restore();
        assert!(matches!(
            restored.view().phase,
            Phase::SignedIn { ref name, .. } if name == "Notch"
        ));
        wait_for_account(&restored);
        restored.sign_out().unwrap();
        assert!(items.0.lock().unwrap().is_empty());
        assert_eq!(restored.view().phase, Phase::SignedOut);
        assert!(restored.session_for_launch().is_err());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    fn wait_for_account(accounts: &Accounts) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while accounts
            .with(|inner| inner.account.is_none())
            .unwrap_or(false)
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn saved_account(mock: &Mock, name: &str) -> (Arc<Accounts>, MemoryItems, PathBuf) {
        let items = MemoryItems::default();
        let path = temp_roster(name);
        let cache = path.parent().unwrap().join("skins");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("cafe.png"), skin([1, 1, 1, 255])).unwrap();
        let mut roster = Roster::default();
        roster.add(NOTCH, "Notch");
        roster.set_skin(NOTCH, Some("cafe"));
        roster.save(&path).unwrap();
        items
            .0
            .lock()
            .unwrap()
            .insert(format!("microsoft-refresh-token.{NOTCH}"), b"R1".to_vec());
        let accounts = Arc::new(Accounts::new(
            Some(DEFAULT_CLIENT_ID.into()),
            false,
            Endpoints::local(&mock.base),
            TokenStore::new(Box::new(items.clone())),
            Some(cache),
            Some(path.clone()),
            None,
        ));
        (accounts, items, path)
    }

    #[test]
    fn a_saved_account_is_shown_at_once_and_refreshed_in_the_background() {
        let mock = mock(true);
        let (accounts, _items, path) = saved_account(&mock, "instant");
        let hold = accounts.verify.lock().unwrap();
        accounts.restore();
        match accounts.view().phase {
            Phase::SignedIn { name, uuid, head } => {
                assert_eq!((name.as_str(), uuid.as_str()), ("Notch", NOTCH));
                assert_eq!(head_color(&head.unwrap()), [1, 1, 1, 255]);
            }
            other => panic!("the saved account was not shown: {other:?}"),
        }
        assert_eq!(mock.requests.load(Ordering::SeqCst), 0, "no refresh yet");
        drop(hold);

        let session = accounts.session_for_launch().unwrap();
        assert_eq!(session.name, "Notch");
        assert_eq!(session.access_token.expose(), "MC");
        let after_launch = quiet(&mock);
        assert_eq!(
            mock.refreshes.load(Ordering::SeqCst),
            1,
            "Play and the background refresh share one refresh"
        );
        accounts.session_for_launch().unwrap();
        assert_eq!(mock.requests.load(Ordering::SeqCst), after_launch);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_background_restore_shows_the_saved_account_before_the_keychain_answers() {
        let mock = mock(true);
        let (accounts, _items, path) = saved_account(&mock, "background");
        accounts.restore_in_background();
        assert!(matches!(accounts.view().phase, Phase::SignedIn { .. }));
        assert_eq!(accounts.session_for_launch().unwrap().name, "Notch");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn an_account_whose_sign_in_was_not_saved_stays_known_with_its_head() {
        let mock = mock(true);
        let (accounts, items, path) = saved_account(&mock, "known");
        items.0.lock().unwrap().clear();
        accounts.restore_in_background();
        let phase = wait_for(&accounts, |p| *p == Phase::SignedOut);
        assert_eq!(phase, Phase::SignedOut);
        let known = accounts.view().accounts;
        assert_eq!((known.len(), known[0].name.as_str()), (1, "Notch"));
        assert!(known[0].active);
        let head = known[0].head.as_deref().expect("the head is in the cache");
        assert_eq!(head_color(head), [1, 1, 1, 255]);
        assert_eq!(mock.requests.load(Ordering::SeqCst), 0);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn switching_to_an_account_without_a_saved_sign_in_does_not_keep_the_old_one_shown() {
        let mock = mock(true);
        let (accounts, items, path) = saved_account(&mock, "switch-unsaved");
        accounts.with(|inner| {
            inner.roster.add("bbbb", "Other");
            inner.roster.switch(NOTCH)
        });
        accounts.session_for_launch().unwrap();
        items
            .0
            .lock()
            .unwrap()
            .remove("microsoft-refresh-token.bbbb");
        accounts.switch_account("bbbb").unwrap();
        assert_eq!(accounts.view().phase, Phase::SignedOut);
        assert_eq!(accounts.active_player(), None);
        assert!(accounts.view().accounts[1].active);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_failed_background_refresh_shows_the_sign_in_problem() {
        let mock = mock(false);
        let (accounts, _items, path) = saved_account(&mock, "instant-failed");
        accounts.restore();
        assert!(matches!(
            wait_for(&accounts, |p| matches!(p, Phase::Failed { .. })),
            Phase::Failed { .. }
        ));
        assert!(accounts.session_for_launch().is_err());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_saved_sign_in_that_could_not_be_checked_works_again_when_the_connection_is_back() {
        let mock = mock(true);
        let (accounts, items, path) = saved_account(&mock, "retry-saved");
        for status in [0, 429, 503] {
            mock.status.store(status, Ordering::SeqCst);
            accounts.restore();
            wait_for(&accounts, |p| matches!(p, Phase::Failed { .. }));
            assert!(
                matches!(accounts.retry_saved(), Saved::Later(text) if !text.is_empty()),
                "{status}"
            );
            assert_eq!(items.0.lock().unwrap().len(), 1, "the sign-in is kept");
        }
        mock.status.store(200, Ordering::SeqCst);
        assert_eq!(accounts.retry_saved(), Saved::Works);
        assert!(matches!(
            accounts.view().phase,
            Phase::SignedIn { ref name, .. } if name == "Notch"
        ));
        assert_eq!(accounts.session_for_launch().unwrap().name, "Notch");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_saved_sign_in_that_is_no_longer_good_asks_for_a_new_one() {
        let mock = mock(false);
        let (accounts, items, path) = saved_account(&mock, "retry-refused");
        accounts.restore();
        wait_for(&accounts, |p| matches!(p, Phase::Failed { .. }));
        assert_eq!(accounts.retry_saved(), Saved::SignInAgain, "no licence");
        items.0.lock().unwrap().clear();
        assert_eq!(accounts.retry_saved(), Saved::SignInAgain, "no saved token");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn an_account_that_could_not_be_added_leaves_the_active_one_signed_in() {
        use crate::link::Provider;
        let mock = mock(true);
        let (accounts, _items, path) = saved_account(&mock, "add-failed");
        accounts.restore();
        wait_for_account(&accounts);
        let decline = || {
            accounts
                .sign_in_with(false, |_| Err(AuthError::BrowserUnavailable), || {})
                .unwrap();
            wait_for(&accounts, |p| matches!(p, Phase::SignedIn { .. }))
        };
        let text = AuthError::BrowserUnavailable.to_string();
        assert!(matches!(decline(), Phase::SignedIn { ref name, .. } if name == "Notch"));
        assert_eq!(accounts.view().warning, Some(text.clone()));
        // The game asks how the sign-in went. The account from before is not the answer.
        assert_eq!(Provider::add_progress(&accounts), Err(text));
        assert_eq!(accounts.session_for_launch().unwrap().name, "Notch");

        let _ = accounts.launch_session();
        assert_eq!(accounts.view().warning, None, "Play clears the message");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    fn quiet(mock: &Mock) -> usize {
        let mut last = mock.requests.load(Ordering::SeqCst);
        loop {
            std::thread::sleep(Duration::from_millis(150));
            let now = mock.requests.load(Ordering::SeqCst);
            if now == last {
                return now;
            }
            last = now;
        }
    }

    #[test]
    fn a_recent_ownership_check_is_not_repeated_at_launch() {
        let mock = mock(true);
        let items = MemoryItems::default();
        let accounts = accounts(&mock, &items, Some(DEFAULT_CLIENT_ID));
        accounts.sign_in_with(true, |_| Ok(()), || {}).unwrap();
        wait_for(&accounts, |p| matches!(p, Phase::SignedIn { .. }));
        let requests = || mock.requests.load(Ordering::SeqCst);
        let after_sign_in = quiet(&mock);

        let session = accounts.session_for_launch().unwrap();
        assert_eq!(session.name, "Notch");
        assert_eq!(session.access_token.expose(), "MC");
        accounts.warm_session();
        assert_eq!(requests(), after_sign_in, "a fresh check needs no request");

        accounts.with(|inner| {
            inner.verified = Instant::now().checked_sub(OWNER_FRESH + Duration::from_secs(1));
        });
        let session = accounts.session_for_launch().unwrap();
        assert_eq!(session.name, "Notch");
        assert_eq!(
            requests(),
            after_sign_in + 2,
            "an old check asks for the entitlements and the profile again"
        );
        accounts.session_for_launch().unwrap();
        assert_eq!(requests(), after_sign_in + 2, "the new check is reused");
    }

    #[test]
    fn warming_checks_again_only_when_the_last_check_is_a_few_minutes_old() {
        let mock = mock(true);
        let items = MemoryItems::default();
        let accounts = accounts(&mock, &items, Some(DEFAULT_CLIENT_ID));
        accounts.warm_session();
        assert_eq!(mock.requests.load(Ordering::SeqCst), 0, "signed out");
        accounts.sign_in_with(true, |_| Ok(()), || {}).unwrap();
        wait_for(&accounts, |p| matches!(p, Phase::SignedIn { .. }));
        let after_sign_in = quiet(&mock);
        accounts.warm_session();
        assert_eq!(mock.requests.load(Ordering::SeqCst), after_sign_in);
        accounts.with(|inner| {
            inner.verified = Instant::now().checked_sub(WARM_AFTER + Duration::from_secs(1));
        });
        accounts.warm_session();
        assert_eq!(mock.requests.load(Ordering::SeqCst), after_sign_in + 2);
        accounts.with(|inner| {
            inner.verified = Instant::now().checked_sub(WARM_AFTER + Duration::from_secs(1));
        });
        accounts.keep_session_warm();
        assert_eq!(mock.requests.load(Ordering::SeqCst), after_sign_in + 2);
        accounts.with(|inner| {
            inner.verified = Instant::now().checked_sub(KEEP_WARM_AFTER + Duration::from_secs(1));
        });
        accounts.keep_session_warm();
        assert_eq!(mock.requests.load(Ordering::SeqCst), after_sign_in + 4);
        accounts.with(|inner| (inner.account, inner.verified) = (None, None));
        accounts.warm_session();
        assert_eq!(
            mock.requests.load(Ordering::SeqCst),
            after_sign_in + 4,
            "the saved account is still being checked"
        );
    }

    #[test]
    fn signed_in_dev_launches_with_a_session() {
        let mock = mock(true);
        let dev = Arc::new(Accounts::new(
            Some(DEFAULT_CLIENT_ID.into()),
            true,
            Endpoints::local(&mock.base),
            TokenStore::new(Box::new(MemoryItems::default())),
            None,
            None,
            None,
        ));
        assert_eq!(dev.launch_session(), Ok(None));
        dev.sign_in_with(true, |_| Ok(()), || {}).unwrap();
        assert!(matches!(
            wait_for(&dev, |p| matches!(
                p,
                Phase::SignedIn { .. } | Phase::Failed { .. }
            )),
            Phase::SignedIn { .. }
        ));
        assert_eq!(dev.launch_session().unwrap().unwrap().name, "Notch");
    }

    #[test]
    fn accounts_without_the_game_or_builds_without_an_id_cannot_play() {
        let mock = mock(false);
        let items = MemoryItems::default();
        let accounts = accounts(&mock, &items, Some(DEFAULT_CLIENT_ID));
        accounts.sign_in_with(true, |_| Ok(()), || {}).unwrap();
        let phase = wait_for(&accounts, |p| {
            matches!(p, Phase::SignedIn { .. } | Phase::Failed { .. })
        });
        assert_eq!(
            phase,
            Phase::Failed {
                message: AuthError::NoLicence.to_string()
            }
        );
        assert!(accounts.session_for_launch().is_err());
        assert!(items.0.lock().unwrap().is_empty());

        let none = self::accounts(&mock, &items, None);
        assert!(!none.view().available);
        assert_eq!(none.sign_in(false, || {}), Err(NO_SIGN_IN.to_string()));
        assert_eq!(none.session_for_launch(), Err(NO_SIGN_IN.to_string()));
    }

    #[test]
    fn cancelling_returns_to_signed_out() {
        let mock = mock(true);
        let items = MemoryItems::default();
        let accounts = accounts(&mock, &items, Some(DEFAULT_CLIENT_ID));
        accounts.sign_in_with(true, |_| Ok(()), || {}).unwrap();
        accounts.cancel_sign_in();
        assert_eq!(accounts.view().phase, Phase::SignedOut);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(accounts.view().phase, Phase::SignedOut);
        assert!(items.0.lock().unwrap().is_empty());
    }

    const NOTCH: &str = "069a79f444e94726a5befca90e38aaf5";

    fn temp_roster(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("mako-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        directory.join("accounts.json")
    }

    fn token_keys(items: &MemoryItems) -> Vec<String> {
        let mut keys: Vec<String> = items.0.lock().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    }

    #[test]
    fn the_old_single_sign_in_moves_to_a_per_profile_entry() {
        let mock = mock(true);
        let items = MemoryItems::default();
        items
            .0
            .lock()
            .unwrap()
            .insert("microsoft-refresh-token".into(), b"Rold".to_vec());
        let path = temp_roster("migrate");
        let accounts = accounts_with(&mock, &items, Some(DEFAULT_CLIENT_ID), Some(&path));
        accounts.restore();
        assert!(matches!(
            wait_for(&accounts, |p| matches!(
                p,
                Phase::SignedIn { .. } | Phase::Failed { .. }
            )),
            Phase::SignedIn { .. }
        ));
        assert_eq!(
            token_keys(&items),
            vec![format!("microsoft-refresh-token.{NOTCH}")]
        );
        let listed = accounts.view().accounts;
        assert_eq!(listed.len(), 1);
        assert!(listed[0].active && listed[0].uuid == NOTCH);
        assert_eq!(Roster::load(&path).active(), Some(NOTCH));
        let again = accounts_with(&mock, &items, Some(DEFAULT_CLIENT_ID), Some(&path));
        assert_eq!(again.view().accounts, listed);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn accounts_can_be_switched_and_removed_and_each_token_has_its_own_entry() {
        let mock = mock(true);
        let items = MemoryItems::default();
        let path = temp_roster("switch");
        let mut roster = Roster::default();
        roster.add(NOTCH, "Notch");
        roster.add("bbbb", "Other");
        roster.save(&path).unwrap();
        for id in [NOTCH, "bbbb"] {
            items
                .0
                .lock()
                .unwrap()
                .insert(format!("microsoft-refresh-token.{id}"), b"R1".to_vec());
        }
        let accounts = accounts_with(&mock, &items, Some(DEFAULT_CLIENT_ID), Some(&path));
        let view = accounts.view();
        assert_eq!(view.accounts.len(), 2);
        assert!(view.accounts[1].active);
        assert!(accounts.switch_account("cccc").is_err());
        accounts.switch_account(NOTCH).unwrap();
        assert!(matches!(
            wait_for(&accounts, |p| matches!(
                p,
                Phase::SignedIn { .. } | Phase::Failed { .. }
            )),
            Phase::SignedIn { .. }
        ));
        assert!(accounts.view().accounts[0].active);
        assert_eq!(Roster::load(&path).active(), Some(NOTCH));
        assert_eq!(accounts.session_for_launch().unwrap().name, "Notch");

        accounts.remove_account("bbbb").unwrap();
        assert_eq!(
            token_keys(&items),
            vec![format!("microsoft-refresh-token.{NOTCH}")]
        );
        assert_eq!(accounts.view().accounts.len(), 1);
        assert!(matches!(accounts.view().phase, Phase::SignedIn { .. }));
        assert!(accounts.remove_account("bbbb").is_err());

        accounts.remove_account(NOTCH).unwrap();
        assert!(items.0.lock().unwrap().is_empty());
        assert!(accounts.view().accounts.is_empty());
        assert_eq!(accounts.view().phase, Phase::SignedOut);
        assert!(Roster::load(&path).entries().is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn the_game_sees_sign_in_progress_of_the_launcher() {
        use crate::link::Provider;
        use mako_auth::channel::AddProgress;
        let mock = mock(true);
        let accounts = accounts(&mock, &MemoryItems::default(), Some(DEFAULT_CLIENT_ID));
        let progress = |phase: Phase| {
            accounts.with(|inner| inner.phase = phase);
            Provider::add_progress(&accounts)
        };
        assert_eq!(
            progress(Phase::SignedOut),
            Err(SIGN_IN_CANCELLED.to_string())
        );
        assert_eq!(progress(Phase::Starting), Ok(AddProgress::Starting));
        assert_eq!(progress(Phase::Browser), Ok(AddProgress::Browser));
        assert_eq!(progress(Phase::Checking), Ok(AddProgress::Checking));
        assert!(accounts.signing_in());
        assert_eq!(
            progress(Phase::Waiting {
                user_code: "AB12".into(),
                verification_uri: "https://www.microsoft.com/link".into(),
            }),
            Ok(AddProgress::Code {
                user_code: "AB12".into(),
                verification_uri: "https://www.microsoft.com/link".into(),
            })
        );
        assert_eq!(
            progress(Phase::SignedIn {
                name: "Notch".into(),
                uuid: NOTCH.into(),
                head: None,
            }),
            Ok(AddProgress::Done)
        );
        assert_eq!(
            progress(Phase::Failed {
                message: "Sign-in failed.".into()
            }),
            Err("Sign-in failed.".to_string())
        );
        assert!(!accounts.signing_in());
    }
    #[test]
    fn the_game_can_list_accounts_and_get_a_session_for_another_one() {
        use crate::link::Provider;
        let mock = mock(true);
        let items = MemoryItems::default();
        let path = temp_roster("game-switch");
        let mut roster = Roster::default();
        roster.add(NOTCH, "Notch");
        roster.add("853c80ef3c3749fdaa49938b674adae6", "jeb_");
        roster.save(&path).unwrap();
        items
            .0
            .lock()
            .unwrap()
            .insert(format!("microsoft-refresh-token.{NOTCH}"), b"R1".to_vec());
        let accounts = Arc::new(Accounts::new(
            Some(DEFAULT_CLIENT_ID.into()),
            true,
            Endpoints::local(&mock.base),
            TokenStore::new(Box::new(items.clone())),
            None,
            Some(path.clone()),
            None,
        ));
        let listed = Provider::accounts(&accounts);
        assert_eq!(
            listed
                .iter()
                .map(|a| (a.name.as_str(), a.active))
                .collect::<Vec<_>>(),
            [("Notch", false), ("jeb_", true)]
        );
        assert_eq!(
            accounts.session_for_game("ffffffffffffffffffffffffffffffff"),
            Err(NOT_LISTED.to_string())
        );
        let session = Provider::session(&accounts, NOTCH).unwrap();
        assert_eq!(
            (session.name.as_str(), session.uuid.as_str()),
            ("Notch", NOTCH)
        );
        assert_eq!(Roster::load(&path).active(), Some(NOTCH));
        assert!(Provider::accounts(&accounts)[0].active);
        assert_eq!(accounts.session_for_game(NOTCH).unwrap().name, "Notch");
        assert!(!format!("{session:?}").contains(session.access_token.expose()));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn the_game_always_gets_the_session_of_the_selected_account() {
        use crate::link::Provider;
        const JEB: &str = "853c80ef3c3749fdaa49938b674adae6";
        let mock = mock(true);
        let items = MemoryItems::default();
        let path = temp_roster("selected-session");
        let mut roster = Roster::default();
        roster.add(NOTCH, "Notch");
        roster.add(JEB, "jeb_");
        roster.save(&path).unwrap();
        items
            .0
            .lock()
            .unwrap()
            .insert(format!("microsoft-refresh-token.{NOTCH}"), b"R1".to_vec());
        let accounts = Arc::new(Accounts::new(
            Some(DEFAULT_CLIENT_ID.into()),
            true,
            Endpoints::local(&mock.base),
            TokenStore::new(Box::new(items.clone())),
            None,
            Some(path.clone()),
            None,
        ));
        let jeb = || Account {
            profile: mako_auth::Profile {
                uuid: JEB.into(),
                name: "jeb_".into(),
                skin_url: None,
            },
            minecraft_token: mako_auth::Secret::new("OTHER-SECRET".into()),
            expires_at: Instant::now() + Duration::from_secs(24 * 60 * 60),
            refresh_token: mako_auth::Secret::new("OTHER-REFRESH".into()),
        };
        let selected = |session: &GameSession| {
            session.name == "Notch"
                && session.uuid == NOTCH
                && session.access_token.expose() == "MC"
        };

        let stale = accounts
            .with(|inner| {
                inner.account = Some(jeb());
                inner.verified = Some(Instant::now());
                assert!(inner.roster.switch(NOTCH));
                inner.attempt
            })
            .unwrap();
        let session = accounts.session_for_launch().unwrap();
        assert!(selected(&session), "Play used the previous account");

        accounts.with(|inner| inner.attempt += 1);
        accounts.signed_in(stale, jeb(), false);
        assert_eq!(accounts.active_id().as_deref(), Some(NOTCH));
        assert_eq!(Roster::load(&path).active(), Some(NOTCH));
        assert_eq!(
            token_keys(&items),
            vec![format!("microsoft-refresh-token.{NOTCH}")]
        );

        accounts.with(|inner| {
            inner.account = Some(jeb());
            inner.verified = Some(Instant::now());
        });
        let session = Provider::session(&accounts, NOTCH).unwrap();
        assert!(selected(&session), "the game got the previous account");
        let session = accounts.launch_session().unwrap().unwrap();
        assert!(selected(&session), "Play used the previous account");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    fn two_account_mock() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Read, Write};
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let (mut length, mut jeb) = (0, false);
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header.trim().is_empty() {
                        break;
                    }
                    let header = header.to_ascii_lowercase();
                    jeb |= header.starts_with("authorization:") && header.contains("jeb");
                    if let Some(value) = header.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                jeb |= String::from_utf8_lossy(&body).contains("JEB");
                let tag = if jeb { "JEB" } else { "NOTCH" };
                let reply = match path.as_str() {
                    "/oauth2/v2.0/token" => {
                        json!({"access_token": format!("MS{tag}"), "refresh_token": format!("R{tag}")})
                    }
                    "/user/authenticate" | "/xsts/authorize" => {
                        json!({"Token": format!("X{tag}"), "DisplayClaims": {"xui": [{"uhs": "U"}]}})
                    }
                    "/authentication/login_with_xbox" => {
                        json!({"access_token": format!("MC{tag}"), "expires_in": 86400})
                    }
                    "/entitlements/mcstore" => json!({"items": [{"name": "game_minecraft"}]}),
                    _ if jeb => json!({"id": JEB, "name": "jeb_", "skins": []}),
                    _ => json!({"id": NOTCH, "name": "Notch", "skins": []}),
                };
                let body = reply.to_string().into_bytes();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
            }
        });
        base
    }

    const JEB: &str = "853c80ef3c3749fdaa49938b674adae6";

    #[test]
    fn switching_in_game_hands_the_game_the_picked_account() {
        use mako_auth::channel::{Reply, Request};
        let base = two_account_mock();
        let items = MemoryItems::default();
        let path = temp_roster("in-game-switch");
        let mut roster = Roster::default();
        roster.add(JEB, "jeb_");
        roster.add(NOTCH, "Notch");
        roster.save(&path).unwrap();
        for (id, token) in [(NOTCH, "RNOTCH"), (JEB, "RJEB")] {
            items.0.lock().unwrap().insert(
                format!("microsoft-refresh-token.{id}"),
                token.as_bytes().to_vec(),
            );
        }
        let accounts = Arc::new(Accounts::new(
            Some(DEFAULT_CLIENT_ID.into()),
            false,
            Endpoints::local(&base),
            TokenStore::new(Box::new(items.clone())),
            None,
            Some(path.clone()),
            None,
        ));
        let played = accounts.launch_session().unwrap().unwrap();
        assert!(
            played.uuid == NOTCH && played.access_token.expose() == "MCNOTCH",
            "Play did not start with the selected account"
        );

        for (id, uuid, name, token) in [
            (1, JEB, "jeb_", "MCJEB"),
            (2, NOTCH, "Notch", "MCNOTCH"),
            (3, JEB, "jeb_", "MCJEB"),
        ] {
            let reply = crate::link::answer(
                &accounts,
                Request::Switch {
                    id,
                    uuid: uuid.into(),
                },
            );
            let Reply::Session {
                id: answered,
                session,
            } = reply
            else {
                panic!("switch {id} to {name} did not return a session");
            };
            assert_eq!(answered, id);
            assert!(
                session.uuid == uuid
                    && session.name == name
                    && session.access_token.expose() == token,
                "switch {id} to {name} returned another account"
            );
            assert_eq!(Roster::load(&path).active(), Some(uuid));
        }
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
