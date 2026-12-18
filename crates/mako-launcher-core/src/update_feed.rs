use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use mako_http::Client;
use mako_http::header::{ACCEPT, CONTENT_LENGTH};
use mako_http::redirect::Policy;
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;
use url::Url;

use crate::delta::{self, DeltaError, Prepared};
use crate::update::{
    self, Channel, FullInstall, InstallKind, Phase, Retry, Settings, SettingsError, Staged, Updates,
};

pub const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const IO_CHUNK: usize = 64 * 1024;
const ELF_MAGIC: &[u8] = b"\x7fELF";
const EXE_MAGIC: &[u8] = b"MZ";

#[derive(Debug, Error)]
pub enum FeedError {
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error("this system has no update target")]
    UnsupportedTarget,
    #[error("the running version is not valid")]
    BadVersion,
    #[error("could not reach the update server")]
    Network,
    #[error("the update server has no release")]
    ReleaseNotFound,
    #[error("the update manifest is not valid: {0}")]
    Manifest(String),
    #[error("no update is published for {0:?}")]
    NoPlatform(Vec<String>),
    #[error("the update URL must use https")]
    Insecure,
    #[error("the update signature is not valid")]
    Signature,
    #[error("the update was signed for another version")]
    SignedVersion,
    #[error("the update is larger than {0} bytes")]
    TooLarge(u64),
    #[error("the update file is not an installer for this system")]
    Format,
    #[error("this install cannot update itself")]
    Unsupported,
    #[error("disk error: {0}")]
    Io(#[from] io::Error),
}

impl FeedError {
    pub fn is_offline(&self) -> bool {
        matches!(self, Self::Network)
    }

    pub fn friendly(&self) -> String {
        match self {
            Self::Signature | Self::SignedVersion | Self::Format => {
                "The update did not pass the signature check and was discarded."
            }
            Self::Network | Self::ReleaseNotFound => "Could not reach the update server.",
            Self::NoPlatform(_) | Self::UnsupportedTarget => {
                "No update is published for this system."
            }
            Self::Io(_) | Self::TooLarge(_) => "The update could not be written to disk.",
            _ => "The update could not be installed.",
        }
        .to_string()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    os: &'static str,
    arch: &'static str,
}

impl Target {
    pub fn new(os: &'static str, arch: &'static str) -> Self {
        Self { os, arch }
    }

    pub fn current() -> Option<Self> {
        let os = if cfg!(target_os = "linux") {
            "linux"
        } else if cfg!(target_os = "macos") {
            "darwin"
        } else if cfg!(target_os = "windows") {
            "windows"
        } else {
            return None;
        };
        let arch = if cfg!(target_arch = "x86") {
            "i686"
        } else if cfg!(target_arch = "x86_64") {
            "x86_64"
        } else if cfg!(target_arch = "arm") {
            "armv7"
        } else if cfg!(target_arch = "aarch64") {
            "aarch64"
        } else if cfg!(target_arch = "riscv64") {
            "riscv64"
        } else {
            return None;
        };
        Some(Self { os, arch })
    }

    pub fn os(&self) -> &'static str {
        self.os
    }

    pub fn arch(&self) -> &'static str {
        self.arch
    }

    pub fn name(&self) -> String {
        format!("{}-{}", self.os, self.arch)
    }
}

pub fn installer_name(kind: InstallKind) -> Option<&'static str> {
    match kind {
        InstallKind::Nsis => Some("nsis"),
        InstallKind::AppImage => Some("appimage"),
        InstallKind::Other => None,
    }
}

pub fn platform_keys(target: &Target, kind: InstallKind) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(installer) = installer_name(kind) {
        keys.push(format!("{}-{installer}", target.name()));
    }
    keys.push(target.name());
    keys
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
    pub pub_date: Option<String>,
    pub target: String,
    pub platform_key: String,
    pub download_url: Url,
    pub signature: String,
    pub raw_json: Value,
}

#[derive(Deserialize)]
struct RawEntry {
    url: String,
    signature: String,
}

#[derive(Deserialize)]
struct RawRelease {
    version: String,
    notes: Option<String>,
    pub_date: Option<String>,
    platforms: Option<HashMap<String, RawEntry>>,
    url: Option<String>,
    signature: Option<String>,
}

struct Remote {
    version: Version,
    notes: Option<String>,
    pub_date: Option<String>,
    platforms: Option<HashMap<String, RawEntry>>,
    single: Option<RawEntry>,
}

fn parse_version(text: &str) -> Option<Version> {
    Version::from_str(text.trim().trim_start_matches('v')).ok()
}

fn parse_remote(raw: &Value) -> Result<Remote, FeedError> {
    let release: RawRelease = serde_json::from_value(raw.clone())
        .map_err(|error| FeedError::Manifest(error.to_string()))?;
    let version = parse_version(&release.version)
        .ok_or_else(|| FeedError::Manifest(format!("version {}", release.version)))?;
    let single = match (release.platforms.is_some(), release.url, release.signature) {
        (false, Some(url), Some(signature)) => Some(RawEntry { url, signature }),
        (false, _, _) => {
            return Err(FeedError::Manifest("no platforms".into()));
        }
        _ => None,
    };
    Ok(Remote {
        version,
        notes: release.notes,
        pub_date: release.pub_date,
        platforms: release.platforms,
        single,
    })
}

fn scheme_allowed(url: &Url, allow_insecure: bool) -> bool {
    let scheme_ok = match url.scheme() {
        "https" => true,
        "http" => allow_insecure,
        _ => false,
    };
    scheme_ok && url.host_str().is_some()
}

fn fill_placeholders(
    endpoint: &Url,
    current: &Version,
    target: &Target,
    kind: InstallKind,
) -> String {
    let version = current.to_string().replace('+', "%2B");
    let installer = installer_name(kind).unwrap_or("unknown");
    endpoint
        .as_str()
        .replace("%7B%7Bcurrent_version%7D%7D", &version)
        .replace("%7B%7Btarget%7D%7D", target.os)
        .replace("%7B%7Barch%7D%7D", target.arch)
        .replace("%7B%7Bbundle_type%7D%7D", installer)
        .replace("{{current_version}}", &version)
        .replace("{{target}}", target.os)
        .replace("{{arch}}", target.arch)
        .replace("{{bundle_type}}", installer)
}

pub fn verify(
    data: &[u8],
    signature: &str,
    pubkey: &str,
    announced_version: &str,
) -> Result<(), FeedError> {
    let key = delta::decode_base64_text(pubkey)
        .ok()
        .and_then(|text| PublicKey::decode(&text).ok())
        .ok_or(FeedError::Signature)?;
    let signature = delta::decode_base64_text(signature)
        .ok()
        .and_then(|text| Signature::decode(&text).ok())
        .ok_or(FeedError::Signature)?;
    key.verify(data, &signature, true)
        .map_err(|_| FeedError::Signature)?;
    let signed = signature
        .trusted_comment()
        .split('\t')
        .find_map(|field| field.strip_prefix("version:"))
        .ok_or(FeedError::SignedVersion)?;
    let same = match (parse_version(signed), parse_version(announced_version)) {
        (Some(signed), Some(announced)) => signed == announced,
        _ => signed == announced_version,
    };
    if same {
        Ok(())
    } else {
        Err(FeedError::SignedVersion)
    }
}

pub struct Feed {
    http: Client,
    settings: Settings,
    current: Version,
    target: Target,
    kind: InstallKind,
    max_download: u64,
}

impl Feed {
    pub fn new(
        settings: &Settings,
        current_version: &str,
        kind: InstallKind,
    ) -> Result<Self, FeedError> {
        let target = Target::current().ok_or(FeedError::UnsupportedTarget)?;
        Self::with_target(settings, current_version, kind, target)
    }

    pub fn with_target(
        settings: &Settings,
        current_version: &str,
        kind: InstallKind,
        target: Target,
    ) -> Result<Self, FeedError> {
        let current = parse_version(current_version).ok_or(FeedError::BadVersion)?;
        let allow_insecure = settings.allow_insecure;
        let http = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(Policy::custom(move |attempt| {
                if attempt.previous().len() >= MAX_REDIRECTS
                    || !scheme_allowed(attempt.url(), allow_insecure)
                {
                    attempt.stop()
                } else {
                    attempt.follow()
                }
            }))
            .user_agent(concat!("MakoLauncher/", env!("MAKO_RELEASE_VERSION")))
            .build()
            .map_err(|_| FeedError::Network)?;
        Ok(Self {
            http,
            settings: settings.clone(),
            current,
            target,
            kind,
            max_download: MAX_DOWNLOAD_BYTES,
        })
    }

    pub fn with_download_limit(mut self, bytes: u64) -> Self {
        self.max_download = bytes;
        self
    }

    pub fn target(&self) -> &Target {
        &self.target
    }

    pub fn check(&self, channel: Channel) -> Result<Option<Release>, FeedError> {
        let endpoints = self.settings.endpoints_for(channel)?;
        let mut found: Option<(Remote, Value)> = None;
        let mut last_error: Option<FeedError> = None;
        for endpoint in &endpoints {
            let url = Url::parse(&fill_placeholders(
                endpoint,
                &self.current,
                &self.target,
                self.kind,
            ))
            .map_err(|_| FeedError::Settings(SettingsError::InvalidEndpoint))?;
            if !scheme_allowed(&url, self.settings.allow_insecure) {
                return Err(FeedError::Insecure);
            }
            let response = self
                .http
                .get(url)
                .header(ACCEPT, "application/json")
                .timeout(MANIFEST_TIMEOUT)
                .send();
            let response = match response {
                Ok(response) => response,
                Err(_) => {
                    last_error = Some(FeedError::Network);
                    continue;
                }
            };
            if !response.status().is_success() {
                continue;
            }
            if response.status() == mako_http::StatusCode::NO_CONTENT {
                return Ok(None);
            }
            let mut body = Vec::new();
            if response
                .take(MAX_MANIFEST_BYTES + 1)
                .read_to_end(&mut body)
                .is_err()
            {
                last_error = Some(FeedError::Network);
                continue;
            }
            if body.len() as u64 > MAX_MANIFEST_BYTES {
                last_error = Some(FeedError::TooLarge(MAX_MANIFEST_BYTES));
                continue;
            }
            let parsed = serde_json::from_slice::<Value>(&body)
                .map_err(|error| FeedError::Manifest(error.to_string()))
                .and_then(|raw| parse_remote(&raw).map(|remote| (remote, raw)));
            match parsed {
                Ok(release) => {
                    last_error = None;
                    found = Some(release);
                    break;
                }
                Err(error) => last_error = Some(error),
            }
        }
        if let Some(error) = last_error {
            return Err(error);
        }
        let (remote, raw_json) = found.ok_or(FeedError::ReleaseNotFound)?;
        self.release_from(remote, raw_json)
    }

    fn release_from(&self, remote: Remote, raw_json: Value) -> Result<Option<Release>, FeedError> {
        if remote.version.cmp_precedence(&self.current) != std::cmp::Ordering::Greater {
            return Ok(None);
        }
        let keys = platform_keys(&self.target, self.kind);
        let (platform_key, entry) = match (&remote.platforms, &remote.single) {
            (Some(platforms), _) => keys
                .iter()
                .find_map(|key| platforms.get(key).map(|entry| (key.clone(), entry)))
                .ok_or_else(|| FeedError::NoPlatform(keys.clone()))?,
            (None, Some(entry)) => (self.target.name(), entry),
            (None, None) => return Err(FeedError::NoPlatform(keys)),
        };
        let download_url = Url::parse(&entry.url)
            .map_err(|_| FeedError::Manifest(format!("bad URL {}", entry.url)))?;
        if !scheme_allowed(&download_url, self.settings.allow_insecure) {
            return Err(FeedError::Insecure);
        }
        Ok(Some(Release {
            version: remote.version.to_string(),
            current_version: self.current.to_string(),
            notes: remote.notes,
            pub_date: remote.pub_date,
            target: self.target.name(),
            platform_key,
            download_url,
            signature: entry.signature.clone(),
            raw_json,
        }))
    }

    pub fn download(
        &self,
        release: &Release,
        progress: &mut dyn FnMut(usize, Option<u64>),
    ) -> Result<Vec<u8>, FeedError> {
        let mut response = self
            .http
            .get(release.download_url.clone())
            .header(ACCEPT, "application/octet-stream")
            .timeout(DOWNLOAD_TIMEOUT)
            .send()
            .map_err(|_| FeedError::Network)?;
        if !response.status().is_success() {
            return Err(FeedError::Network);
        }
        let total = response
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok());
        if total.is_some_and(|total| total > self.max_download) {
            return Err(FeedError::TooLarge(self.max_download));
        }
        let mut bytes = Vec::new();
        let mut buf = vec![0u8; IO_CHUNK];
        loop {
            let read = response.read(&mut buf).map_err(|_| FeedError::Network)?;
            if read == 0 {
                break;
            }
            if (bytes.len() + read) as u64 > self.max_download {
                return Err(FeedError::TooLarge(self.max_download));
            }
            bytes.extend_from_slice(&buf[..read]);
            progress(read, total);
        }
        verify(
            &bytes,
            &release.signature,
            &self.settings.pubkey,
            &release.version,
        )?;
        check_payload(self.kind, &bytes)?;
        Ok(bytes)
    }
}

pub fn check_payload(kind: InstallKind, bytes: &[u8]) -> Result<(), FeedError> {
    let magic = match kind {
        InstallKind::Nsis => EXE_MAGIC,
        InstallKind::AppImage => ELF_MAGIC,
        InstallKind::Other => return Err(FeedError::Unsupported),
    };
    if bytes.starts_with(magic) {
        Ok(())
    } else {
        Err(FeedError::Format)
    }
}

fn nsis_quote(arg: &str) -> String {
    let quote = arg.is_empty() || arg.chars().any(|c| matches!(c, ' ' | '\t' | '/'));
    let mut out = String::new();
    if quote {
        out.push('"');
    }
    let mut backslashes = 0usize;
    for c in arg.chars() {
        if c == '\\' {
            backslashes += 1;
        } else {
            if c == '"' {
                out.push_str(&"\\".repeat(backslashes + 1));
            }
            backslashes = 0;
        }
        out.push(c);
    }
    if quote {
        out.push_str(&"\\".repeat(backslashes));
        out.push('"');
    }
    out
}

pub fn nsis_arguments(restart_args: &[String]) -> String {
    let mut parts = vec![
        "/P".to_string(),
        "/UPDATE".into(),
        "/R".into(),
        "/ARGS".into(),
    ];
    parts.extend(restart_args.iter().map(|arg| nsis_quote(arg)));
    parts.join(" ")
}

pub fn replace_file(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = fs::canonicalize(target)?;
    let metadata = fs::metadata(&target)?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the install is not a file",
        ));
    }
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the install has no folder",
        ));
    };
    let staging = dir.join(format!(
        ".{}.{}.update",
        name.to_string_lossy(),
        std::process::id()
    ));
    let result = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::set_permissions(&staging, metadata.permissions()))
        .and_then(|()| fs::rename(&staging, &target));
    if result.is_err() {
        let _ = fs::remove_file(&staging);
    }
    result
}

#[cfg(windows)]
fn run_installer(version: &str, bytes: &[u8]) -> Result<(), FeedError> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    let dir = std::env::temp_dir().join(format!("mako-launcher-{version}-updater"));
    fs::create_dir_all(&dir)?;
    let installer = dir.join(format!("mako-launcher-{version}-installer.exe"));
    match fs::remove_file(&installer) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&installer)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })?;
    let restart_args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    Command::new(&installer)
        .current_dir(&dir)
        .raw_arg(nsis_arguments(&restart_args))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

pub fn install(kind: InstallKind, version: &str, bytes: &[u8]) -> Result<(), FeedError> {
    check_payload(kind, bytes)?;
    match kind {
        InstallKind::Nsis => install_nsis(version, bytes),
        InstallKind::AppImage => install_appimage(bytes),
        InstallKind::Other => Err(FeedError::Unsupported),
    }
}

#[cfg(windows)]
fn install_nsis(version: &str, bytes: &[u8]) -> Result<(), FeedError> {
    run_installer(version, bytes)
}

#[cfg(not(windows))]
fn install_nsis(_version: &str, _bytes: &[u8]) -> Result<(), FeedError> {
    Err(FeedError::Unsupported)
}

#[cfg(target_os = "linux")]
fn install_appimage(bytes: &[u8]) -> Result<(), FeedError> {
    let path = std::env::var_os("APPIMAGE")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .ok_or(FeedError::Unsupported)?;
    replace_file(&path, bytes).map_err(FeedError::from)
}

#[cfg(not(target_os = "linux"))]
fn install_appimage(_bytes: &[u8]) -> Result<(), FeedError> {
    Err(FeedError::Unsupported)
}

struct FullUpdate {
    kind: InstallKind,
    version: String,
    bytes: Vec<u8>,
}

impl FullInstall for FullUpdate {
    fn install(self: Box<Self>) -> Result<(), String> {
        install(self.kind, &self.version, &self.bytes).map_err(|error| {
            eprintln!("Update install failed: {error}");
            error.friendly()
        })
    }
}

pub fn run_check(
    updates: &Arc<Updates>,
    kind: InstallKind,
    channel: Channel,
    auto_update: bool,
    manual: bool,
) {
    if let Err(message) = check_and_download(updates, kind, channel, auto_update, manual) {
        updates.fail(message);
    }
}

fn check_and_download(
    updates: &Arc<Updates>,
    kind: InstallKind,
    channel: Channel,
    auto_update: bool,
    manual: bool,
) -> Result<(), String> {
    let settings = updates
        .settings()
        .ok_or_else(|| "Updates are not available in this build.".to_string())?;
    let feed =
        Feed::new(settings, updates.current_version(), kind).map_err(|error| error.friendly())?;
    let release = match feed.check(channel) {
        Ok(Some(release)) => release,
        Ok(None) => {
            updates.set_phase(Phase::UpToDate);
            return Ok(());
        }
        Err(error) if error.is_offline() => {
            updates.set_phase(Phase::Offline);
            return Ok(());
        }
        Err(error) => {
            eprintln!("Update check failed: {error}");
            return Err(error.friendly());
        }
    };
    if updates.superseded() {
        return Ok(());
    }
    let version = release.version.clone();
    if !updates.can_install() {
        updates.set_phase(Phase::Available { version });
        return Ok(());
    }
    let plan = update::retry_plan(updates.failed_version(), &version, manual);
    if plan == Retry::Skip || !update::should_download(auto_update, manual) {
        updates.set_phase(Phase::Available { version });
        return Ok(());
    }
    updates.progress(&version, 0, None);
    if let Some(install_dir) = updates
        .delta_dir()
        .map(Path::to_path_buf)
        .filter(|_| plan == Retry::Normal)
    {
        let prepared = try_delta(&release, settings, &install_dir, updates);
        if let Some(prepared) = update::delta_fallback(prepared) {
            updates.stage(Staged::files(version, prepared));
            return Ok(());
        }
        if updates.superseded() {
            return Ok(());
        }
        updates.restart_progress(&version, None);
    }
    let bytes = feed
        .download(&release, &mut |chunk, total| {
            updates.progress(&version, chunk, total);
        })
        .map_err(|error| {
            eprintln!("Update download failed: {error}");
            error.friendly()
        })?;
    updates.stage(Staged::full(
        version.clone(),
        Box::new(FullUpdate {
            kind,
            version,
            bytes,
        }),
    ));
    Ok(())
}

fn try_delta(
    release: &Release,
    settings: &Settings,
    install_dir: &Path,
    updates: &Updates,
) -> Result<Prepared, DeltaError> {
    let keys = update::delta_platform_keys(&release.target);
    let request = delta::Request {
        raw_json: &release.raw_json,
        platform_keys: &keys,
        target: &release.target,
        version: &release.version,
        current_version: &release.current_version,
        pubkey: &settings.pubkey,
        allow_insecure: settings.allow_insecure,
        install_dir,
    };
    let fetch = delta::HttpFetch::new()?;
    delta::prepare(&request, &fetch, &mut |done, total| {
        updates.set_phase(Phase::Downloading {
            version: release.version.clone(),
            downloaded: done,
            total: Some(total),
        });
    })
}

#[cfg(test)]
#[path = "update_feed_tests.rs"]
mod tests;
