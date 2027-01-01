use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use semver::Version;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::delta::{self, DeltaError, Prepared};

pub const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
pub const RETRY_INTERVAL: Duration = Duration::from_secs(2 * 60);
pub const SCHEDULER_TICK: Duration = Duration::from_secs(2);
pub const INSTALL_HANDOFF_DELAY: Duration = Duration::from_secs(2);
pub const INSTALL_MARKER: &str = "update-target";
const AUTO_INSTALL_DELAY: Duration = Duration::from_secs(4);
const CHANNEL_TOKEN: &str = "{channel}";
pub const BLOCKED_BY_WINDOWS: &str = "Windows app control, for example Smart App Control, blocked the installer because Mako is not code signed yet. You can keep playing this version.";

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[default]
    Stable,
    Experimental,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Experimental => "experimental",
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SettingsError {
    #[error("The update endpoint is not a valid URL.")]
    InvalidEndpoint,
    #[error("The update endpoint must use https.")]
    InsecureEndpoint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    endpoint: String,
    pub pubkey: String,
    pub allow_insecure: bool,
}

impl Settings {
    pub fn parse(
        endpoint: Option<&str>,
        pubkey: Option<&str>,
        allow_insecure: bool,
    ) -> Result<Option<Self>, SettingsError> {
        let (Some(endpoint), Some(pubkey)) = (
            endpoint.map(str::trim).filter(|value| !value.is_empty()),
            pubkey.map(str::trim).filter(|value| !value.is_empty()),
        ) else {
            return Ok(None);
        };
        let settings = Self {
            endpoint: endpoint.to_string(),
            pubkey: pubkey.to_string(),
            allow_insecure,
        };
        for channel in [Channel::Stable, Channel::Experimental] {
            let url = settings.endpoint_for(channel)?;
            match url.scheme() {
                "https" => {}
                "http" if allow_insecure => {}
                "http" => return Err(SettingsError::InsecureEndpoint),
                _ => return Err(SettingsError::InvalidEndpoint),
            }
            if url.host_str().is_none() {
                return Err(SettingsError::InvalidEndpoint);
            }
        }
        Ok(Some(settings))
    }

    pub fn endpoint_for(&self, channel: Channel) -> Result<Url, SettingsError> {
        Url::parse(&self.endpoint.replace(CHANNEL_TOKEN, channel.as_str()))
            .map_err(|_| SettingsError::InvalidEndpoint)
    }

    pub fn endpoints_for(&self, channel: Channel) -> Result<Vec<Url>, SettingsError> {
        let mut endpoints = vec![self.endpoint_for(channel)?];
        if channel == Channel::Experimental {
            let stable = self.endpoint_for(Channel::Stable)?;
            if !endpoints.contains(&stable) {
                endpoints.push(stable);
            }
        }
        Ok(endpoints)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallKind {
    Nsis,
    AppImage,
    /// A macOS `.app` that this user can replace where it is.
    App,
    Other,
}

impl InstallKind {
    pub fn detect() -> Self {
        #[cfg(target_os = "macos")]
        if crate::app_bundle::AppBundle::current().is_some_and(|app| app.replaceable()) {
            return Self::App;
        }
        let exe = std::env::current_exe().ok();
        Self::detect_from(exe.as_deref(), std::env::var_os("APPIMAGE").as_deref())
    }

    pub fn detect_from(exe: Option<&Path>, appimage: Option<&OsStr>) -> Self {
        let uninstaller = exe
            .and_then(Path::parent)
            .map(|dir| dir.join("uninstall.exe"));
        if uninstaller.is_some_and(|path| path.is_file()) {
            return Self::Nsis;
        }
        match appimage {
            Some(path) if !path.is_empty() && Path::new(path).is_file() => Self::AppImage,
            _ => Self::Other,
        }
    }
}

pub fn can_self_update(kind: InstallKind, appimage_env: bool) -> bool {
    match kind {
        InstallKind::Nsis => cfg!(windows),
        InstallKind::AppImage => cfg!(target_os = "linux") && appimage_env,
        InstallKind::App => cfg!(target_os = "macos"),
        InstallKind::Other => false,
    }
}

/// Whether the AppImage can be replaced where it is. An update is written beside it first, so its folder counts, and
/// only a clear No does: a full disk can have room again.
pub fn appimage_replaceable(image: &Path) -> bool {
    let Ok(image) = image.canonicalize() else {
        return true;
    };
    let probe = image.parent().map(tempfile::tempfile_in);
    !matches!(probe, Some(Err(error)) if matches!(
        error.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
    ))
}

pub fn delta_install_dir(kind: InstallKind, can_self_update: bool, exe: &Path) -> Option<PathBuf> {
    match kind {
        InstallKind::Nsis if can_self_update => exe.parent().map(Path::to_path_buf),
        _ => None,
    }
}

pub fn check_due(auto_update: bool, since_last_check: Option<Duration>, last_failed: bool) -> bool {
    let Some(elapsed) = since_last_check else {
        return true;
    };
    let interval = if last_failed {
        RETRY_INTERVAL
    } else {
        CHECK_INTERVAL
    };
    auto_update && elapsed >= interval
}

pub fn should_download(auto_update: bool, manual: bool) -> bool {
    auto_update || manual
}

pub fn should_emit(previous: &Phase, next: &Phase) -> bool {
    match (previous, next) {
        (Phase::Downloading { version: a, .. }, Phase::Downloading { version: b, .. })
            if a == b =>
        {
            previous.percent() != next.percent()
        }
        _ => previous != next,
    }
}

pub fn auto_install_due(
    auto_update: bool,
    notice_shown: bool,
    game_busy: bool,
    now: Instant,
    ready_since: &mut Option<Instant>,
) -> bool {
    if !auto_update || !notice_shown || game_busy {
        *ready_since = None;
        return false;
    }
    now.duration_since(*ready_since.get_or_insert(now)) >= AUTO_INSTALL_DELAY
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
    },
    Downloading {
        version: String,
        downloaded: u64,
        total: Option<u64>,
    },
    Ready {
        version: String,
    },
    Installing {
        version: String,
    },
    Failed {
        message: String,
    },
    Offline,
}

impl Phase {
    pub fn percent(&self) -> Option<u8> {
        let Self::Downloading {
            downloaded,
            total: Some(total),
            ..
        } = self
        else {
            return None;
        };
        if *total == 0 {
            return None;
        }
        Some((u128::from(*downloaded) * 100 / u128::from(*total)).min(100) as u8)
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct View {
    pub enabled: bool,
    pub can_install: bool,
    pub current_version: String,
    #[serde(flatten)]
    pub phase: Phase,
}

pub trait FullInstall: Send {
    fn install(self: Box<Self>) -> Result<(), String>;
}

enum Payload {
    Full(Box<dyn FullInstall>),
    Files(Prepared),
}

pub struct Staged {
    version: String,
    payload: Payload,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Installed {
    Restart,
    HandedOff,
}

fn hand_off(prepared: &Prepared, launcher: &Path) -> Result<(), DeltaError> {
    prepared.begin()?;
    delta::hand_off(prepared.install_dir(), launcher, delta::HelperMode::Finish).map_err(|error| {
        prepared.abandon();
        DeltaError::from(error)
    })
}

impl Staged {
    pub fn full(version: String, installer: Box<dyn FullInstall>) -> Self {
        Self {
            version,
            payload: Payload::Full(installer),
        }
    }

    pub fn files(version: String, prepared: Prepared) -> Self {
        Self {
            version,
            payload: Payload::Files(prepared),
        }
    }

    pub fn install(self, marker: &Path, launcher: &Path) -> Result<Installed, String> {
        if let Err(error) = record_install(marker, &self.version) {
            eprintln!("Could not record the update target: {error}");
        }
        let result = match self.payload {
            Payload::Full(installer) => installer.install().map(|()| Installed::Restart),
            Payload::Files(prepared) => hand_off(&prepared, launcher)
                .map(|()| Installed::HandedOff)
                .map_err(|error| {
                    eprintln!("Delta update could not start: {error}");
                    "The update could not be installed.".to_string()
                }),
        };
        if result
            .as_ref()
            .is_err_and(|message| message != BLOCKED_BY_WINDOWS)
        {
            let _ = fs::remove_file(marker);
        }
        result
    }
}

pub fn delta_platform_keys(target: &str) -> Vec<String> {
    vec![format!("{target}-nsis"), target.to_string()]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retry {
    Skip,
    FullOnly,
    Normal,
}

pub fn retry_plan(failed: Option<&str>, version: &str, manual: bool) -> Retry {
    match (failed == Some(version), manual) {
        (false, _) => Retry::Normal,
        (true, false) => Retry::Skip,
        (true, true) => Retry::FullOnly,
    }
}

pub fn delta_fallback(result: Result<Prepared, DeltaError>) -> Option<Prepared> {
    match result {
        Ok(prepared) => Some(prepared),
        Err(DeltaError::NotPublished) => None,
        Err(error) => {
            eprintln!("Delta update not used, downloading the full update: {error}");
            None
        }
    }
}

fn record_install(path: &Path, version: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, version)
}

fn install_target(path: &Path) -> Option<String> {
    let mut target = String::new();
    File::open(path)
        .ok()?
        .take(256)
        .read_to_string(&mut target)
        .ok()?;
    Some(target)
}

pub fn failed_install(path: &Path, current_version: &str) -> Option<String> {
    let target = install_target(path)?;
    let newer = Version::parse(&target).ok()? > Version::parse(current_version).ok()?;
    newer.then_some(target)
}

pub fn take_install_confirmation(path: &Path, current_version: &str) -> Option<String> {
    let target = install_target(path)?;
    if target != current_version {
        return None;
    }
    let _ = fs::remove_file(path);
    Some(target)
}

pub type Emitter = Box<dyn Fn(View) + Send + Sync>;
/// Runs once, when the launcher has shown its window.
pub type Confirm = Box<dyn Fn() + Send + Sync>;

struct Inner {
    phase: Phase,
    staged: Option<Staged>,
    ready_notice_shown: bool,
    /// The version that did not start or could not be installed. Only the player tries it again.
    failed_version: Option<String>,
    /// The version whose delta update could not be handed over. The next try takes the whole file.
    failed_delta: Option<String>,
}

pub struct Updates {
    settings: Option<Settings>,
    can_install: bool,
    current_version: String,
    delta_dir: Option<PathBuf>,
    confirm: Option<Confirm>,
    start_confirmed: AtomicBool,
    superseded: AtomicBool,
    emitter: Arc<OnceLock<Emitter>>,
    inner: Mutex<Inner>,
}

impl Updates {
    pub fn new(settings: Option<Settings>, can_install: bool, current_version: String) -> Self {
        Self {
            settings,
            can_install,
            current_version,
            delta_dir: None,
            confirm: None,
            start_confirmed: AtomicBool::new(false),
            superseded: AtomicBool::new(false),
            emitter: Arc::new(OnceLock::new()),
            inner: Mutex::new(Inner {
                phase: Phase::Idle,
                staged: None,
                ready_notice_shown: false,
                failed_version: None,
                failed_delta: None,
            }),
        }
    }

    pub fn with_delta_dir(mut self, install_dir: Option<PathBuf>) -> Self {
        let failed = install_dir.as_deref().and_then(delta::failed_version);
        self.with_inner(|inner| inner.failed_version = failed);
        self.delta_dir = install_dir;
        self
    }

    pub fn with_failed_install(self, version: Option<String>) -> Self {
        if version.is_some() {
            self.with_inner(|inner| inner.failed_version = version);
        }
        self
    }

    /// For installs that are replaced as a whole and can go back to the version before (`app_bundle`).
    pub fn with_rollback(mut self, failed_version: Option<String>, confirm: Confirm) -> Self {
        self.with_inner(|inner| inner.failed_version = failed_version);
        self.confirm = Some(confirm);
        self
    }

    pub fn set_emitter(&self, emitter: Emitter) {
        let _ = self.emitter.set(emitter);
    }

    fn emit(&self, phase: Phase) {
        if let Some(emitter) = self.emitter.get() {
            emitter(self.view_with(phase));
        }
    }

    pub fn confirm_start(&self) {
        if self.start_confirmed.swap(true, Ordering::Relaxed) {
            return;
        }
        if let Some(dir) = &self.delta_dir
            && let Err(error) = delta::confirm(dir, &self.current_version)
        {
            eprintln!("Could not confirm the delta update: {error}");
        }
        if let Some(confirm) = &self.confirm {
            confirm();
        }
    }

    pub fn enabled(&self) -> bool {
        self.settings.is_some()
    }

    pub fn current_version(&self) -> &str {
        &self.current_version
    }

    pub fn settings(&self) -> Option<&Settings> {
        self.settings.as_ref()
    }

    pub fn can_install(&self) -> bool {
        self.can_install
    }

    pub fn failed_version(&self) -> Option<String> {
        self.with_inner(|inner| inner.failed_version.clone())
            .flatten()
    }

    pub fn delta_failed(&self, version: &str) -> bool {
        self.with_inner(|inner| inner.failed_delta.as_deref() == Some(version))
            .unwrap_or(false)
    }

    pub fn delta_dir(&self) -> Option<&Path> {
        self.delta_dir.as_deref()
    }

    pub fn superseded(&self) -> bool {
        self.superseded.load(Ordering::Relaxed)
    }

    pub fn view(&self) -> View {
        let phase = self
            .inner
            .lock()
            .map_or(Phase::Idle, |inner| inner.phase.clone());
        self.view_with(phase)
    }

    fn view_with(&self, phase: Phase) -> View {
        View {
            enabled: self.enabled(),
            can_install: self.can_install,
            current_version: self.current_version.clone(),
            phase,
        }
    }

    fn with_inner<T>(&self, action: impl FnOnce(&mut Inner) -> T) -> Option<T> {
        self.inner.lock().ok().map(|mut inner| action(&mut inner))
    }

    pub fn begin_check(&self) -> bool {
        if !self.enabled() {
            return false;
        }
        let started = self
            .with_inner(|inner| {
                if matches!(
                    inner.phase,
                    Phase::Checking
                        | Phase::Downloading { .. }
                        | Phase::Ready { .. }
                        | Phase::Installing { .. }
                ) {
                    return false;
                }
                inner.phase = Phase::Checking;
                true
            })
            .unwrap_or(false);
        if started {
            self.emit(Phase::Checking);
        }
        started
    }

    fn with_live_inner(&self, action: impl FnOnce(&mut Inner)) {
        if self.superseded() {
            return;
        }
        let change = self.with_inner(|inner| {
            let previous = inner.phase.clone();
            action(inner);
            (previous, inner.phase.clone())
        });
        if let Some((previous, next)) = change
            && should_emit(&previous, &next)
        {
            self.emit(next);
        }
    }

    pub fn set_phase(&self, phase: Phase) {
        self.with_live_inner(|inner| inner.phase = phase);
    }

    pub fn fail(&self, message: String) {
        self.set_phase(Phase::Failed { message });
    }

    pub fn for_channel_change(&self) -> Self {
        self.superseded.store(true, Ordering::Relaxed);
        let (failed_version, failed_delta) = self
            .with_inner(|inner| (inner.failed_version.clone(), inner.failed_delta.clone()))
            .unwrap_or_default();
        let mut next = Self::new(
            self.settings.clone(),
            self.can_install,
            self.current_version.clone(),
        )
        .with_delta_dir(self.delta_dir.clone());
        next.with_inner(|inner| {
            inner.failed_version = inner.failed_version.take().or(failed_version);
            inner.failed_delta = failed_delta;
        });
        next.emitter = self.emitter.clone();
        next
    }

    pub fn acknowledge_ready(&self, shown_version: &str) {
        self.with_inner(|inner| {
            if matches!(&inner.phase, Phase::Ready { version } if version == shown_version) {
                inner.ready_notice_shown = true;
            }
        });
    }

    pub fn ready_notice_shown(&self) -> bool {
        self.with_inner(|inner| {
            inner.ready_notice_shown && matches!(inner.phase, Phase::Ready { .. })
        })
        .unwrap_or(false)
    }

    pub fn installing(&self) -> bool {
        self.with_inner(|inner| matches!(inner.phase, Phase::Installing { .. }))
            .unwrap_or(false)
    }

    pub fn failed(&self) -> bool {
        matches!(self.view().phase, Phase::Failed { .. } | Phase::Offline)
    }

    pub fn progress(&self, version: &str, chunk: usize, total: Option<u64>) {
        self.with_live_inner(|inner| {
            let already = match &inner.phase {
                Phase::Downloading { downloaded, .. } => *downloaded,
                _ => 0,
            };
            inner.phase = Phase::Downloading {
                version: version.to_string(),
                downloaded: already.saturating_add(chunk as u64),
                total,
            };
        });
    }

    pub fn restart_progress(&self, version: &str, total: Option<u64>) {
        self.set_phase(Phase::Downloading {
            version: version.to_string(),
            downloaded: 0,
            total,
        });
    }

    pub fn stage(&self, staged: Staged) {
        self.with_live_inner(|inner| {
            inner.phase = Phase::Ready {
                version: staged.version.clone(),
            };
            inner.staged = Some(staged);
            inner.ready_notice_shown = false;
        });
    }

    pub fn begin_install(&self, client_running: bool) -> Result<Staged, String> {
        if client_running {
            return Err("Close the game before updating.".into());
        }
        let staged = self
            .with_inner(|inner| {
                if !matches!(inner.phase, Phase::Ready { .. }) {
                    return None;
                }
                let staged = inner.staged.take()?;
                inner.phase = Phase::Installing {
                    version: staged.version.clone(),
                };
                Some(staged)
            })
            .flatten()
            .ok_or_else(|| "No update is ready to install.".to_string())?;
        self.emit(Phase::Installing {
            version: staged.version.clone(),
        });
        Ok(staged)
    }

    /// Runs the installer of what [`Self::begin_install`] handed out. `None` when that failed. The version is then
    /// remembered, or the automatic check would download the same file again every two minutes.
    pub fn finish_install(
        &self,
        staged: Staged,
        marker: &Path,
        launcher: &Path,
    ) -> Option<Installed> {
        let version = Some(staged.version.clone());
        let delta = matches!(staged.payload, Payload::Files(_));
        match staged.install(marker, launcher) {
            Ok(installed) => Some(installed),
            Err(message) => {
                self.with_inner(|inner| {
                    if delta {
                        inner.failed_delta = version;
                    } else {
                        inner.failed_version = version;
                    }
                });
                self.fail(message);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENDPOINT: &str = "https://updates.example.test/latest.json?target={{target}}&arch={{arch}}&current_version={{current_version}}";

    #[test]
    fn updater_is_off_without_endpoint_or_key() {
        assert_eq!(Settings::parse(None, None, false), Ok(None));
        assert_eq!(Settings::parse(Some(ENDPOINT), None, false), Ok(None));
        assert_eq!(Settings::parse(None, Some("key"), false), Ok(None));
        assert_eq!(Settings::parse(Some("  "), Some("key"), false), Ok(None));
        assert_eq!(Settings::parse(Some(ENDPOINT), Some(" "), false), Ok(None));
        let updates = Updates::new(None, true, "0.1.0".into());
        assert!(!updates.enabled());
        assert!(!updates.begin_check());
        let view = updates.view();
        assert!(!view.enabled);
        assert_eq!(view.phase, Phase::Idle);
    }

    #[test]
    fn endpoint_must_be_https_unless_the_test_override_is_on() {
        let local = "http://127.0.0.1:8080/latest.json";
        assert_eq!(
            Settings::parse(Some(local), Some("key"), false),
            Err(SettingsError::InsecureEndpoint)
        );
        assert!(
            Settings::parse(Some(local), Some("key"), true)
                .is_ok_and(|settings| settings.is_some())
        );
        for endpoint in [
            "ftp://example.test/latest.json",
            "file:///tmp/latest.json",
            "not a url",
            "https://",
        ] {
            assert!(
                Settings::parse(Some(endpoint), Some("key"), true).is_err(),
                "{endpoint}"
            );
        }
        let settings = Settings::parse(Some(ENDPOINT), Some("key"), false);
        assert!(
            settings
                .is_ok_and(|settings| settings.is_some_and(|settings| settings.pubkey == "key"))
        );
    }

    #[test]
    fn install_kind_is_detected_from_the_uninstaller_and_the_appimage_variable() {
        let dir = std::env::temp_dir().join(format!("mako-detect-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("dir");
        let exe = dir.join("mako-launcher.exe");
        let image = dir.join("Mako.AppImage");
        fs::write(&exe, b"exe").expect("exe");
        fs::write(&image, b"image").expect("image");
        let variable = image.as_os_str();

        assert_eq!(InstallKind::detect_from(None, None), InstallKind::Other);
        assert_eq!(
            InstallKind::detect_from(Some(&exe), None),
            InstallKind::Other
        );
        assert_eq!(
            InstallKind::detect_from(Some(&exe), Some(variable)),
            InstallKind::AppImage
        );
        assert_eq!(
            InstallKind::detect_from(Some(&exe), Some(OsStr::new(""))),
            InstallKind::Other
        );
        assert_eq!(
            InstallKind::detect_from(Some(&exe), Some(dir.join("gone").as_os_str())),
            InstallKind::Other
        );
        assert_eq!(
            InstallKind::detect_from(Some(&exe), Some(dir.as_os_str())),
            InstallKind::Other
        );

        fs::write(dir.join("uninstall.exe"), b"uninstaller").expect("uninstaller");
        assert_eq!(
            InstallKind::detect_from(Some(&exe), None),
            InstallKind::Nsis
        );
        assert_eq!(
            InstallKind::detect_from(Some(&exe), Some(variable)),
            InstallKind::Nsis
        );
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn only_known_installs_update_themselves_and_only_on_their_system() {
        assert!(!can_self_update(InstallKind::Other, false));
        assert!(!can_self_update(InstallKind::Other, true));
        assert_eq!(can_self_update(InstallKind::Nsis, false), cfg!(windows));
        assert_eq!(
            can_self_update(InstallKind::AppImage, true),
            cfg!(target_os = "linux")
        );
        assert!(!can_self_update(InstallKind::AppImage, false));
        assert_eq!(
            can_self_update(InstallKind::App, false),
            cfg!(target_os = "macos")
        );
        let exe = Path::new("/Applications/Mako Client.app/Contents/MacOS/mako-launcher");
        assert_eq!(delta_install_dir(InstallKind::App, true, exe), None);
    }

    #[cfg(unix)]
    #[test]
    fn an_appimage_in_a_folder_without_write_access_cannot_be_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("dir");
        let folder = dir.path().join("opt");
        fs::create_dir(&folder).expect("folder");
        let image = folder.join("Mako.AppImage");
        fs::write(&image, b"image").expect("image");
        let link = dir.path().join("link.AppImage");
        std::os::unix::fs::symlink(&image, &link).expect("link");
        assert!(appimage_replaceable(&image) && appimage_replaceable(&link));

        let allow = |mode| {
            fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).expect("permissions");
        };
        allow(0o555);
        // Root may write everywhere.
        let root = File::create(folder.join("probe")).is_ok();
        let replaceable = [&image, &link].map(|path| appimage_replaceable(path));
        allow(0o755);
        assert_eq!(replaceable, [root; 2]);
    }

    #[test]
    fn a_rollback_is_confirmed_once_and_its_version_outlives_a_channel_change() {
        let count = Arc::new(Mutex::new(0));
        let sink = count.clone();
        let updates = enabled().with_rollback(
            Some("0.2.0".into()),
            Box::new(move || {
                if let Ok(mut count) = sink.lock() {
                    *count += 1;
                }
            }),
        );
        updates.confirm_start();
        updates.confirm_start();
        assert_eq!(count.lock().map(|count| *count).ok(), Some(1));
        let next = updates.for_channel_change();
        assert_eq!(next.failed_version().as_deref(), Some("0.2.0"));
    }

    #[test]
    fn checks_run_on_start_then_every_six_hours_and_only_when_enabled() {
        assert!(check_due(true, None, false));
        assert!(check_due(false, None, false));
        assert!(!check_due(
            true,
            Some(CHECK_INTERVAL - Duration::from_secs(1)),
            false
        ));
        assert!(check_due(true, Some(CHECK_INTERVAL), false));
        assert!(!check_due(false, Some(CHECK_INTERVAL * 2), false));
    }

    #[test]
    fn failed_checks_retry_after_two_minutes() {
        assert!(!check_due(
            true,
            Some(RETRY_INTERVAL - Duration::from_secs(1)),
            true
        ));
        assert!(check_due(true, Some(RETRY_INTERVAL), true));
        assert!(!check_due(false, Some(RETRY_INTERVAL), true));
        assert!(!check_due(true, Some(RETRY_INTERVAL), false));
    }

    #[test]
    fn automatic_install_waits_for_the_game_and_honors_opt_out() {
        let mut ready_since = None;
        let now = Instant::now();
        assert!(!auto_install_due(true, false, false, now, &mut ready_since));
        assert!(!auto_install_due(true, true, true, now, &mut ready_since));

        let closed = now + CHECK_INTERVAL;
        assert!(!auto_install_due(
            true,
            true,
            false,
            closed,
            &mut ready_since
        ));
        let due = closed + AUTO_INSTALL_DELAY;
        assert!(!auto_install_due(false, true, false, due, &mut ready_since));
        assert!(!auto_install_due(true, true, false, due, &mut ready_since));
        assert!(auto_install_due(
            true,
            true,
            false,
            due + AUTO_INSTALL_DELAY,
            &mut ready_since
        ));
    }

    #[test]
    fn only_the_ready_versions_notice_arms_automatic_install() {
        let updates = enabled();
        updates.acknowledge_ready("0.2.0");
        updates.set_phase(Phase::Ready {
            version: "0.2.0".into(),
        });
        assert!(!updates.ready_notice_shown());
        updates.acknowledge_ready("0.1.9");
        assert!(!updates.ready_notice_shown());
        updates.acknowledge_ready("0.2.0");
        assert!(updates.ready_notice_shown());
        updates.set_phase(Phase::Installing {
            version: "0.2.0".into(),
        });
        assert!(!updates.ready_notice_shown());
        assert!(!updates.begin_check());
        assert!(!updates.for_channel_change().ready_notice_shown());
    }

    #[test]
    fn confirms_an_install_once_the_target_version_opens() -> io::Result<()> {
        let marker =
            std::env::temp_dir().join(format!("mako-update-target-{}", std::process::id()));
        record_install(&marker, "0.2.0")?;
        assert_eq!(take_install_confirmation(&marker, "0.1.6"), None);
        assert_eq!(
            take_install_confirmation(&marker, "0.2.0").as_deref(),
            Some("0.2.0")
        );
        assert_eq!(take_install_confirmation(&marker, "0.2.0"), None);
        Ok(())
    }

    #[test]
    fn an_install_that_did_not_arrive_is_not_repeated_on_its_own() {
        let dir = tempfile::tempdir().expect("dir");
        let marker = dir.path().join(INSTALL_MARKER);
        assert_eq!(failed_install(&marker, "0.1.35"), None);
        fs::write(&marker, "0.2.0").expect("marker");
        assert_eq!(failed_install(&marker, "0.2.0"), None);
        assert_eq!(failed_install(&marker, "0.2.1"), None);
        let failed = failed_install(&marker, "0.1.35");
        assert_eq!(failed.as_deref(), Some("0.2.0"));
        let updates = enabled().with_failed_install(failed);
        let failed = updates.failed_version();
        assert_eq!(retry_plan(failed.as_deref(), "0.2.0", false), Retry::Skip);
        assert_eq!(
            retry_plan(failed.as_deref(), "0.2.0", true),
            Retry::FullOnly
        );
        assert_eq!(retry_plan(failed.as_deref(), "0.2.1", false), Retry::Normal);
    }

    #[test]
    fn an_install_that_windows_blocked_is_remembered_at_the_next_start() {
        struct Fails(&'static str);
        impl FullInstall for Fails {
            fn install(self: Box<Self>) -> Result<(), String> {
                Err(self.0.into())
            }
        }
        let dir = tempfile::tempdir().expect("dir");
        let marker = dir.path().join(INSTALL_MARKER);
        for (message, left) in [
            ("The update could not be written to disk.", None),
            (BLOCKED_BY_WINDOWS, Some("0.2.0")),
        ] {
            let staged = Staged::full("0.2.0".into(), Box::new(Fails(message)));
            assert_eq!(staged.install(&marker, &marker), Err(message.to_string()));
            assert_eq!(failed_install(&marker, "0.1.35").as_deref(), left);
        }
    }

    #[test]
    fn experimental_falls_back_to_stable() -> Result<(), SettingsError> {
        let template = "https://updates.example.test/{channel}/latest.json";
        let settings = Settings::parse(Some(template), Some("key"), false)?
            .ok_or(SettingsError::InvalidEndpoint)?;
        let paths = |channel| -> Result<Vec<String>, SettingsError> {
            Ok(settings
                .endpoints_for(channel)?
                .iter()
                .map(|url| url.path().to_string())
                .collect())
        };
        assert_eq!(paths(Channel::Stable)?, ["/stable/latest.json"]);
        assert_eq!(
            paths(Channel::Experimental)?,
            ["/experimental/latest.json", "/stable/latest.json"]
        );
        let plain = Settings::parse(Some(ENDPOINT), Some("key"), false)?
            .ok_or(SettingsError::InvalidEndpoint)?;
        assert_eq!(plain.endpoints_for(Channel::Experimental)?.len(), 1);
        Ok(())
    }

    fn enabled() -> Updates {
        let settings = Settings::parse(Some(ENDPOINT), Some("key"), false)
            .ok()
            .flatten();
        Updates::new(settings, true, "0.1.0".into())
    }

    #[test]
    fn state_sent_to_the_ui_has_a_flat_phase_tag() -> Result<(), serde_json::Error> {
        let updates = enabled();
        assert_eq!(
            serde_json::to_value(updates.view())?,
            serde_json::json!({"enabled": true, "can_install": true, "current_version": "0.1.0", "phase": "idle"})
        );
        assert!(updates.begin_check());
        assert_eq!(updates.view().phase, Phase::Checking);
        assert!(!updates.begin_check());
        updates.progress("0.2.0", 10, Some(100));
        updates.progress("0.2.0", 15, Some(100));
        assert_eq!(
            serde_json::to_value(updates.view())?["downloaded"],
            serde_json::json!(25)
        );
        assert!(!updates.begin_check());
        updates.fail("Could not reach the update server.".into());
        let value = serde_json::to_value(updates.view())?;
        assert_eq!(value["phase"], "failed");
        assert_eq!(value["message"], "Could not reach the update server.");
        assert!(updates.begin_check());
        Ok(())
    }

    #[test]
    fn channel_token_picks_the_endpoint_per_channel() -> Result<(), SettingsError> {
        let template = "https://updates.example.test/{channel}/latest.json?target={{target}}";
        let settings = Settings::parse(Some(template), Some("key"), false)?
            .ok_or(SettingsError::InvalidEndpoint)?;
        assert_eq!(
            settings.endpoint_for(Channel::Stable)?.path(),
            "/stable/latest.json"
        );
        assert_eq!(
            settings.endpoint_for(Channel::Experimental)?.path(),
            "/experimental/latest.json"
        );
        let plain = Settings::parse(Some(ENDPOINT), Some("key"), false)?
            .ok_or(SettingsError::InvalidEndpoint)?;
        assert_eq!(
            plain.endpoint_for(Channel::Experimental)?,
            plain.endpoint_for(Channel::Stable)?
        );
        assert_eq!(
            Settings::parse(Some("http://{channel}.example.test/x"), Some("key"), false),
            Err(SettingsError::InsecureEndpoint)
        );
        assert_eq!(
            serde_json::to_value(Channel::Experimental).ok(),
            Some(serde_json::json!("experimental"))
        );
        Ok(())
    }

    #[test]
    fn switching_channels_starts_a_fresh_check_while_the_old_one_downloads() {
        let experimental = enabled();
        assert!(experimental.begin_check());
        experimental.progress("0.2.0", 10, Some(100));

        let stable = experimental.for_channel_change();
        assert_eq!(stable.view().phase, Phase::Idle);
        assert!(stable.begin_check());

        experimental.progress("0.2.0", 20, Some(100));
        experimental.fail("Could not reach the update server.".into());
        assert_eq!(stable.view().phase, Phase::Checking);
        assert!(stable.begin_install(false).is_err());
    }

    #[test]
    fn a_check_from_before_a_channel_change_cannot_stage_or_report() {
        let old = enabled();
        assert!(old.begin_check());
        let current = old.for_channel_change();
        assert!(old.superseded());
        assert!(!current.superseded());
        old.progress("0.4.0", 10, Some(20));
        old.set_phase(Phase::Ready {
            version: "0.4.0".into(),
        });
        assert!(!matches!(old.view().phase, Phase::Ready { .. }));
        assert!(old.begin_install(false).is_err());
        assert_eq!(current.view().phase, Phase::Idle);
    }

    #[test]
    fn a_rolled_back_version_is_only_retried_on_request_and_without_delta() {
        assert_eq!(retry_plan(Some("0.4.0"), "0.4.0", false), Retry::Skip);
        assert_eq!(retry_plan(Some("0.4.0"), "0.4.0", true), Retry::FullOnly);
        assert_eq!(retry_plan(Some("0.4.0"), "0.4.1", false), Retry::Normal);
        assert_eq!(retry_plan(None, "0.4.0", false), Retry::Normal);
    }

    #[test]
    fn install_is_refused_while_the_game_runs_or_nothing_is_staged() {
        let updates = enabled();
        assert_eq!(
            updates.begin_install(true).err().as_deref(),
            Some("Close the game before updating.")
        );
        assert!(updates.begin_install(false).is_err());
    }

    #[test]
    fn the_first_check_runs_even_with_automatic_updates_off() {
        assert!(check_due(false, None, false));
        assert!(check_due(false, None, true));
        assert!(!check_due(false, Some(CHECK_INTERVAL * 4), false));
        assert!(!check_due(false, Some(RETRY_INTERVAL * 4), true));
    }

    #[test]
    fn only_automatic_updates_or_a_button_press_download() {
        assert!(should_download(true, false));
        assert!(should_download(false, true));
        assert!(should_download(true, true));
        assert!(!should_download(false, false));
    }

    fn downloading(downloaded: u64, total: Option<u64>) -> Phase {
        Phase::Downloading {
            version: "0.2.0".into(),
            downloaded,
            total,
        }
    }

    #[test]
    fn download_percent_is_real_and_capped() {
        assert_eq!(downloading(0, Some(200)).percent(), Some(0));
        assert_eq!(downloading(50, Some(200)).percent(), Some(25));
        assert_eq!(downloading(300, Some(200)).percent(), Some(100));
        assert_eq!(downloading(5, Some(0)).percent(), None);
        assert_eq!(downloading(5, None).percent(), None);
        assert_eq!(Phase::Checking.percent(), None);
    }

    #[test]
    fn progress_events_are_sent_when_the_percent_changes() {
        assert!(!should_emit(
            &downloading(1, Some(1000)),
            &downloading(9, Some(1000))
        ));
        assert!(should_emit(
            &downloading(9, Some(1000)),
            &downloading(10, Some(1000))
        ));
        assert!(!should_emit(&downloading(1, None), &downloading(2, None)));
        assert!(should_emit(&Phase::Checking, &downloading(0, None)));
        assert!(should_emit(&Phase::Checking, &Phase::Offline));
        assert!(!should_emit(&Phase::Offline, &Phase::Offline));
    }

    #[test]
    fn phase_changes_reach_the_emitter() {
        let updates = enabled();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        updates.set_emitter(Box::new(move |view| {
            if let Ok(mut seen) = sink.lock() {
                seen.push(view.phase);
            }
        }));
        assert!(updates.begin_check());
        updates.progress("0.2.0", 0, Some(1000));
        updates.progress("0.2.0", 1, Some(1000));
        updates.progress("0.2.0", 40, Some(1000));
        updates.set_phase(Phase::Offline);
        let seen = seen.lock().map(|seen| seen.clone()).unwrap_or_default();
        assert_eq!(
            seen,
            [
                Phase::Checking,
                downloading(0, Some(1000)),
                downloading(41, Some(1000)),
                Phase::Offline,
            ]
        );
        assert!(updates.failed());
    }

    #[test]
    fn the_emitter_survives_a_channel_change() {
        let updates = enabled();
        let seen = Arc::new(Mutex::new(0));
        let sink = seen.clone();
        updates.set_emitter(Box::new(move |_| {
            if let Ok(mut count) = sink.lock() {
                *count += 1;
            }
        }));
        let next = updates.for_channel_change();
        assert!(next.begin_check());
        assert_eq!(seen.lock().map(|count| *count).unwrap_or(0), 1);
    }
}
