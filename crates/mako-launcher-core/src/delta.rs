use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use mako_http::Client;
use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;
use url::Url;

use crate::download::hex_lower;

pub const STAGING_DIR: &str = ".mako-update";
pub const LIST_FORMAT: u32 = 1;
const JOURNAL: &str = "journal.json";
const BACKUP: &str = "backup";
const TRASH: &str = "trash";
const BACKUP_COPY: &str = "backup-copy";
const HELPER_PREFIX: &str = "helper-";
const HELPER_LOCK: &str = "helper.lock";
pub const HELPER_FLAG: &str = "--mako-delta-helper";
const HELPER_LOCK_AGE: Duration = Duration::from_secs(120);
const REPLACE_WAIT: Duration = Duration::from_secs(60);
const REPLACE_RETRY: Duration = Duration::from_millis(200);
const ERROR_SHARING_VIOLATION: i32 = 32;
const FAILED: &str = "failed-version";
const MAX_FAILED_BYTES: u64 = 128;
const PART_SUFFIX: &str = ".part";
static PART_COUNTER: AtomicU64 = AtomicU64::new(0);
const MAX_LIST_BYTES: u64 = 1024 * 1024;
const MAX_JOURNAL_BYTES: u64 = 256 * 1024;
const MAX_FILES: usize = 256;
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_PATH_LEN: usize = 240;
const IO_CHUNK: usize = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Error)]
pub enum DeltaError {
    #[error("no file list is published for this update")]
    NotPublished,
    #[error("the file list signature is not valid")]
    Signature,
    #[error("the file list is not valid: {0}")]
    Invalid(String),
    #[error("the install does not match the file list: {0}")]
    NotApplicable(String),
    #[error("could not download {0}")]
    Network(String),
    #[error("{0} is larger than its signed size")]
    TooLarge(String),
    #[error("{0} does not have its signed size")]
    SizeMismatch(String),
    #[error("{0} does not match its signed hash")]
    HashMismatch(String),
    #[error("disk error: {0}")]
    Io(#[from] io::Error),
}

pub type DeltaResult<T> = Result<T, DeltaError>;

pub trait Fetch {
    fn fetch(&self, url: &Url, max_bytes: u64, out: &mut dyn Write) -> DeltaResult<u64>;
}

pub struct HttpFetch {
    http: Client,
}

impl HttpFetch {
    pub fn new() -> DeltaResult<Self> {
        let http = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(mako_http::redirect::Policy::none())
            .user_agent(concat!("MakoLauncher/", env!("MAKO_RELEASE_VERSION")))
            .build()
            .map_err(|_| DeltaError::Network("the update server".into()))?;
        Ok(Self { http })
    }
}

impl Fetch for HttpFetch {
    fn fetch(&self, url: &Url, max_bytes: u64, out: &mut dyn Write) -> DeltaResult<u64> {
        let what = || url.path().to_string();
        let mut response = self
            .http
            .get(url.clone())
            .send()
            .map_err(|_| DeltaError::Network(what()))?;
        if !response.status().is_success() {
            return Err(DeltaError::Network(what()));
        }
        let mut written = 0u64;
        let mut buf = vec![0u8; IO_CHUNK];
        loop {
            let read = response
                .read(&mut buf)
                .map_err(|_| DeltaError::Network(what()))?;
            if read == 0 {
                return Ok(written);
            }
            written = written.saturating_add(read as u64);
            if written > max_bytes {
                return Err(DeltaError::TooLarge(what()));
            }
            out.write_all(&buf[..read])?;
        }
    }
}

#[derive(Deserialize)]
struct Pointer {
    url: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawList {
    format: u32,
    version: String,
    target: String,
    files: Vec<RawFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    path: String,
    size: u64,
    sha256: String,
    url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    pub url: Url,
}

#[derive(Debug)]
pub struct FileList {
    pub version: String,
    pub files: Vec<ListedFile>,
}

pub struct Request<'a> {
    pub raw_json: &'a Value,
    pub platform_keys: &'a [String],
    pub target: &'a str,
    pub version: &'a str,
    pub current_version: &'a str,
    pub pubkey: &'a str,
    pub allow_insecure: bool,
    pub install_dir: &'a Path,
}

#[derive(Debug)]
pub struct Prepared {
    install_dir: PathBuf,
    from: String,
    version: String,
    files: Vec<ListedFile>,
}

pub fn prepare(
    request: &Request<'_>,
    fetch: &dyn Fetch,
    progress: &mut dyn FnMut(u64, u64),
) -> DeltaResult<Prepared> {
    let pointer = pointer(request.raw_json, request.platform_keys)?;
    let list_url = checked_url(&pointer.url, None, request.allow_insecure)?;
    let mut body = Vec::new();
    fetch.fetch(&list_url, MAX_LIST_BYTES, &mut body)?;
    let list = verify_list(
        &body,
        &pointer.signature,
        request.pubkey,
        request.version,
        request.target,
        &list_url,
        request.allow_insecure,
    )?;
    let changed = changed_files(request.install_dir, &list)?;
    download(
        request.install_dir,
        &list.version,
        &changed,
        fetch,
        progress,
    )?;
    Ok(Prepared {
        install_dir: request.install_dir.to_path_buf(),
        from: request.current_version.to_string(),
        version: list.version,
        files: changed,
    })
}

fn pointer(raw_json: &Value, platform_keys: &[String]) -> DeltaResult<Pointer> {
    let platforms = raw_json.get("platforms").ok_or(DeltaError::NotPublished)?;
    platform_keys
        .iter()
        .find_map(|key| platforms.get(key))
        .and_then(|platform| platform.get("files"))
        .and_then(|files| Pointer::deserialize(files).ok())
        .ok_or(DeltaError::NotPublished)
}

fn checked_url(raw: &str, base: Option<&Url>, allow_insecure: bool) -> DeltaResult<Url> {
    let parsed = match base {
        Some(base) => base.join(raw),
        None => Url::parse(raw),
    }
    .map_err(|_| DeltaError::Invalid(format!("bad URL {raw}")))?;
    let scheme_ok = match parsed.scheme() {
        "https" => true,
        "http" => allow_insecure,
        _ => false,
    };
    if !scheme_ok || parsed.host_str().is_none() {
        return Err(DeltaError::Invalid(format!("URL {raw} must use https")));
    }
    Ok(parsed)
}

pub(crate) fn decode_base64_text(value: &str) -> DeltaResult<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value.trim())
        .map_err(|_| DeltaError::Signature)?;
    String::from_utf8(bytes).map_err(|_| DeltaError::Signature)
}

pub fn verify_signature(data: &[u8], signature: &str, pubkey: &str) -> DeltaResult<()> {
    let key = PublicKey::decode(&decode_base64_text(pubkey)?).map_err(|_| DeltaError::Signature)?;
    let signature =
        Signature::decode(&decode_base64_text(signature)?).map_err(|_| DeltaError::Signature)?;
    key.verify(data, &signature, false)
        .map_err(|_| DeltaError::Signature)
}

pub fn verify_list(
    body: &[u8],
    signature: &str,
    pubkey: &str,
    version: &str,
    target: &str,
    list_url: &Url,
    allow_insecure: bool,
) -> DeltaResult<FileList> {
    verify_signature(body, signature, pubkey)?;
    let raw: RawList =
        serde_json::from_slice(body).map_err(|error| DeltaError::Invalid(error.to_string()))?;
    if raw.format != LIST_FORMAT {
        return Err(DeltaError::Invalid(format!("format {}", raw.format)));
    }
    if raw.version != version {
        return Err(DeltaError::Invalid(format!(
            "signed for {}, offered as {version}",
            raw.version
        )));
    }
    if raw.target != target {
        return Err(DeltaError::Invalid(format!(
            "signed for {}, this system is {target}",
            raw.target
        )));
    }
    if raw.files.is_empty() || raw.files.len() > MAX_FILES {
        return Err(DeltaError::Invalid(format!("{} files", raw.files.len())));
    }
    let mut seen = HashSet::new();
    let mut files = Vec::with_capacity(raw.files.len());
    for file in raw.files {
        if !safe_relative_path(&file.path) {
            return Err(DeltaError::Invalid(format!("unsafe path {}", file.path)));
        }
        if !seen.insert(file.path.to_ascii_lowercase()) {
            return Err(DeltaError::Invalid(format!("duplicate path {}", file.path)));
        }
        if file.size > MAX_FILE_BYTES {
            return Err(DeltaError::TooLarge(file.path));
        }
        if file.sha256.len() != 64 || !file.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(DeltaError::Invalid(format!("hash of {}", file.path)));
        }
        files.push(ListedFile {
            url: checked_url(&file.url, Some(list_url), allow_insecure)?,
            sha256: file.sha256.to_ascii_lowercase(),
            size: file.size,
            path: file.path,
        });
    }
    Ok(FileList {
        version: raw.version,
        files,
    })
}

fn safe_relative_path(path: &str) -> bool {
    if path.is_empty() || path.len() > MAX_PATH_LEN {
        return false;
    }
    let mut components = path.split('/').peekable();
    if components
        .peek()
        .is_some_and(|first| first.eq_ignore_ascii_case(STAGING_DIR))
    {
        return false;
    }
    components.all(|part| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !part.ends_with('.')
            && !part.ends_with(' ')
            && !part.chars().any(|c| {
                c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            })
    })
}

fn local_path(root: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; IO_CHUNK];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            return Ok(hex_lower(&hasher.finalize()));
        }
        hasher.update(&buf[..read]);
    }
}

fn matches(path: &Path, size: u64, sha256: &str) -> io::Result<bool> {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() == size => Ok(sha256_file(path)? == sha256),
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

pub fn changed_files(install_dir: &Path, list: &FileList) -> DeltaResult<Vec<ListedFile>> {
    let mut changed = Vec::new();
    for file in &list.files {
        let local = local_path(install_dir, &file.path);
        if !local.is_file() {
            return Err(DeltaError::NotApplicable(format!(
                "{} is missing",
                file.path
            )));
        }
        if !matches(&local, file.size, &file.sha256)? {
            changed.push(file.clone());
        }
    }
    if changed.is_empty() {
        return Err(DeltaError::NotApplicable("no file changed".into()));
    }
    Ok(changed)
}

fn staging_root(install_dir: &Path) -> PathBuf {
    install_dir.join(STAGING_DIR)
}

fn staged_dir(install_dir: &Path, version: &str) -> PathBuf {
    staging_root(install_dir).join(format!("v{version}"))
}

fn remove_stages(install_dir: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(staging_root(install_dir)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() && entry.file_name().to_string_lossy().starts_with('v') {
            remove_any(&entry.path())?;
        }
    }
    Ok(())
}

fn remove_any(path: &Path) -> io::Result<()> {
    let result = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    };
    match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

struct HashingFile {
    file: File,
    hasher: Sha256,
}

impl Write for HashingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.file.write(buf)?;
        self.hasher.update(&buf[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn download(
    install_dir: &Path,
    version: &str,
    files: &[ListedFile],
    fetch: &dyn Fetch,
    progress: &mut dyn FnMut(u64, u64),
) -> DeltaResult<()> {
    let stage = staged_dir(install_dir, version);
    let total = files.iter().map(|file| file.size).sum::<u64>();
    let mut done = 0u64;
    progress(done, total);
    for file in files {
        let dest = local_path(&stage, &file.path);
        if !matches(&dest, file.size, &file.sha256)? {
            download_one(file, &dest, fetch)?;
        }
        done = done.saturating_add(file.size);
        progress(done, total);
    }
    Ok(())
}

fn download_one(file: &ListedFile, dest: &Path, fetch: &dyn Fetch) -> DeltaResult<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut part = dest.as_os_str().to_owned();
    part.push(format!(
        ".{}-{}{PART_SUFFIX}",
        std::process::id(),
        PART_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let part = PathBuf::from(part);
    let result = (|| {
        let mut out = HashingFile {
            file: File::create(&part)?,
            hasher: Sha256::new(),
        };
        let written = fetch.fetch(&file.url, file.size, &mut out)?;
        out.file.sync_all()?;
        if written != file.size {
            return Err(DeltaError::SizeMismatch(file.path.clone()));
        }
        if hex_lower(&out.hasher.finalize()) != file.sha256 {
            return Err(DeltaError::HashMismatch(file.path.clone()));
        }
        fs::rename(&part, dest)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum SwapState {
    Swapping,
    Done,
    Starting,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Planned {
    path: String,
    size: u64,
    sha256: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct Journal {
    from: String,
    to: String,
    state: SwapState,
    #[serde(default)]
    files: Vec<Planned>,
}

fn write_journal(install_dir: &Path, journal: &Journal) -> io::Result<()> {
    let root = staging_root(install_dir);
    fs::create_dir_all(&root)?;
    let temp = root.join(format!("{JOURNAL}.tmp"));
    let bytes = serde_json::to_vec(journal).map_err(io::Error::other)?;
    let mut file = File::create(&temp)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, root.join(JOURNAL))
}

enum JournalRead {
    Missing,
    Unreadable,
    Valid(Journal),
}

fn read_journal(install_dir: &Path) -> io::Result<JournalRead> {
    let file = match File::open(staging_root(install_dir).join(JOURNAL)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(JournalRead::Missing),
        Err(error) => return Err(error),
    };
    let mut text = Vec::new();
    file.take(MAX_JOURNAL_BYTES).read_to_end(&mut text)?;
    Ok(serde_json::from_slice(&text).map_or(JournalRead::Unreadable, JournalRead::Valid))
}

fn remove_file_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn copy_into(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(from, to)?;
    fs::OpenOptions::new().write(true).open(to)?.sync_all()
}

fn retryable(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied
        || (cfg!(windows) && error.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
}

fn replace(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    let deadline = Instant::now() + REPLACE_WAIT;
    loop {
        match fs::rename(from, to) {
            Err(error) if retryable(&error) && Instant::now() < deadline => {
                thread::sleep(REPLACE_RETRY);
            }
            other => return other,
        }
    }
}

fn staged_matches(stage: &Path, files: &[Planned]) -> DeltaResult<()> {
    for file in files {
        if !matches(&local_path(stage, &file.path), file.size, &file.sha256)? {
            return Err(DeltaError::HashMismatch(file.path.clone()));
        }
    }
    Ok(())
}

impl Prepared {
    pub fn install_dir(&self) -> &Path {
        &self.install_dir
    }

    pub fn begin(&self) -> DeltaResult<()> {
        let files: Vec<Planned> = self
            .files
            .iter()
            .map(|file| Planned {
                path: file.path.clone(),
                size: file.size,
                sha256: file.sha256.clone(),
            })
            .collect();
        staged_matches(&staged_dir(&self.install_dir, &self.version), &files)?;
        let root = staging_root(&self.install_dir);
        remove_any(&root.join(BACKUP))?;
        remove_any(&root.join(BACKUP_COPY))?;
        remove_any(&root.join(TRASH))?;
        write_journal(
            &self.install_dir,
            &Journal {
                from: self.from.clone(),
                to: self.version.clone(),
                state: SwapState::Swapping,
                files,
            },
        )?;
        Ok(())
    }

    pub fn abandon(&self) {
        let root = staging_root(&self.install_dir);
        let _ = fs::remove_file(root.join(JOURNAL));
        let _ = remove_any(&root.join(BACKUP));
    }

    #[cfg(test)]
    pub fn apply(&self) -> DeltaResult<()> {
        self.begin()?;
        finish(&self.install_dir)
    }
}

pub fn finish(install_dir: &Path) -> DeltaResult<()> {
    finish_with(install_dir, &mut || Ok(()))
}

fn finish_with(install_dir: &Path, step: &mut dyn FnMut() -> io::Result<()>) -> DeltaResult<()> {
    let JournalRead::Valid(journal) = read_journal(install_dir)? else {
        return Err(DeltaError::NotApplicable("no swap is pending".into()));
    };
    if journal.state != SwapState::Swapping {
        return Err(DeltaError::NotApplicable("no swap is pending".into()));
    }
    let result = swap(install_dir, journal, step);
    if result.is_err() && restore(install_dir).is_ok() {
        let _ = fs::remove_file(staging_root(install_dir).join(JOURNAL));
        let _ = remove_any(&staging_root(install_dir).join(BACKUP));
    }
    result
}

fn swap(
    install_dir: &Path,
    journal: Journal,
    step: &mut dyn FnMut() -> io::Result<()>,
) -> DeltaResult<()> {
    let stage = staged_dir(install_dir, &journal.to);
    staged_matches(&stage, &journal.files)?;
    let root = staging_root(install_dir);
    let backup = root.join(BACKUP);
    let copies = root.join(BACKUP_COPY);
    for file in &journal.files {
        let target = local_path(install_dir, &file.path);
        let copy = local_path(&copies, &file.path);
        copy_into(&target, &copy)?;
        step()?;
        replace(&copy, &local_path(&backup, &file.path))?;
        step()?;
        replace(&local_path(&stage, &file.path), &target)?;
        step()?;
    }
    write_journal(
        install_dir,
        &Journal {
            state: SwapState::Done,
            ..journal
        },
    )?;
    let _ = remove_stages(install_dir);
    Ok(())
}

fn backed_up_files(dir: &Path, prefix: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let relative = prefix.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            backed_up_files(&entry.path(), &relative, out)?;
        } else {
            out.push(relative);
        }
    }
    Ok(())
}

fn restore(install_dir: &Path) -> io::Result<Vec<PathBuf>> {
    let backup = staging_root(install_dir).join(BACKUP);
    let mut files = Vec::new();
    backed_up_files(&backup, Path::new(""), &mut files)?;
    let mut restored = Vec::with_capacity(files.len());
    for relative in files {
        let target = install_dir.join(&relative);
        replace(&backup.join(&relative), &target)?;
        restored.push(target);
    }
    Ok(restored)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Resumed {
    Nothing,
    Starting,
    Busy,
    RollBack,
}

pub fn resume(install_dir: &Path, current_version: &str) -> DeltaResult<Resumed> {
    let root = staging_root(install_dir);
    if failed_version(install_dir).as_deref() == Some(current_version) {
        remove_any(&root.join(FAILED))?;
    }
    if helper_active(install_dir) {
        return Ok(Resumed::Busy);
    }
    let failed = match read_journal(install_dir)? {
        JournalRead::Missing => {
            let _ = remove_any(&root.join(BACKUP));
            let _ = remove_any(&root.join(BACKUP_COPY));
            let _ = remove_any(&root.join(TRASH));
            remove_helpers(install_dir);
            return Ok(Resumed::Nothing);
        }
        JournalRead::Unreadable => None,
        JournalRead::Valid(journal)
            if journal.state == SwapState::Done && journal.to == current_version =>
        {
            write_journal(
                install_dir,
                &Journal {
                    state: SwapState::Starting,
                    ..journal
                },
            )?;
            return Ok(Resumed::Starting);
        }
        JournalRead::Valid(journal)
            if journal.to != current_version && journal.from != current_version =>
        {
            fs::remove_file(root.join(JOURNAL))?;
            let _ = remove_any(&root.join(BACKUP));
            let _ = remove_any(&root.join(BACKUP_COPY));
            let _ = remove_any(&root.join(TRASH));
            return Ok(Resumed::Nothing);
        }
        JournalRead::Valid(journal) => Some(journal.to),
    };
    if let Some(version) = failed {
        record_failed(install_dir, &version)?;
    }
    Ok(Resumed::RollBack)
}

pub fn roll_back(install_dir: &Path) -> DeltaResult<Vec<PathBuf>> {
    let restored = restore(install_dir)?;
    let root = staging_root(install_dir);
    remove_file_if_present(&root.join(JOURNAL))?;
    let _ = remove_any(&root.join(BACKUP));
    let _ = remove_any(&root.join(BACKUP_COPY));
    Ok(restored)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelperMode {
    Finish,
    RollBack,
}

impl HelperMode {
    fn arg(self) -> &'static str {
        match self {
            Self::Finish => "finish",
            Self::RollBack => "roll-back",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Helper {
    mode: HelperMode,
    install_dir: PathBuf,
    launcher: PathBuf,
}

impl Helper {
    pub fn from_args(args: &[OsString]) -> Option<Self> {
        let [_, flag, mode, install_dir, launcher] = args else {
            return None;
        };
        if flag != HELPER_FLAG {
            return None;
        }
        let mode = match mode.to_str()? {
            "finish" => HelperMode::Finish,
            "roll-back" => HelperMode::RollBack,
            _ => return None,
        };
        Some(Self {
            mode,
            install_dir: PathBuf::from(install_dir),
            launcher: PathBuf::from(launcher),
        })
    }

    pub fn run(&self) -> DeltaResult<()> {
        let lock = staging_root(&self.install_dir).join(HELPER_LOCK);
        fs::write(&lock, std::process::id().to_string())?;
        let result = match self.mode {
            HelperMode::Finish => finish(&self.install_dir),
            HelperMode::RollBack => roll_back(&self.install_dir).map(|_| ()),
        };
        let _ = fs::remove_file(&lock);
        Command::new(&self.launcher).spawn()?;
        result
    }
}

pub fn hand_off(install_dir: &Path, launcher: &Path, mode: HelperMode) -> io::Result<()> {
    let root = staging_root(install_dir);
    let backed_up = launcher
        .strip_prefix(install_dir)
        .ok()
        .map(|relative| root.join(BACKUP).join(relative))
        .filter(|path| path.is_file());
    let source = backed_up.as_deref().unwrap_or(launcher);
    let name = launcher
        .file_name()
        .ok_or_else(|| io::Error::other("the launcher path has no file name"))?
        .to_string_lossy();
    let helper = root.join(format!("{HELPER_PREFIX}{}-{name}", std::process::id()));
    copy_into(source, &helper)?;
    Command::new(&helper)
        .arg(HELPER_FLAG)
        .arg(mode.arg())
        .arg(install_dir)
        .arg(launcher)
        .spawn()?;
    Ok(())
}

fn helper_active(install_dir: &Path) -> bool {
    fs::metadata(staging_root(install_dir).join(HELPER_LOCK))
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age < HELPER_LOCK_AGE)
}

fn remove_helpers(install_dir: &Path) {
    let Ok(entries) = fs::read_dir(staging_root(install_dir)) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(HELPER_PREFIX)
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub fn failed_version(install_dir: &Path) -> Option<String> {
    let file = File::open(staging_root(install_dir).join(FAILED)).ok()?;
    let mut text = String::new();
    file.take(MAX_FAILED_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    let version = text.trim();
    let valid = text.len() as u64 <= MAX_FAILED_BYTES
        && !version.is_empty()
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'));
    valid.then(|| version.to_string())
}

fn record_failed(install_dir: &Path, version: &str) -> io::Result<()> {
    let root = staging_root(install_dir);
    fs::create_dir_all(&root)?;
    let temp = root.join(format!("{FAILED}.tmp"));
    let mut file = File::create(&temp)?;
    file.write_all(version.as_bytes())?;
    file.sync_all()?;
    fs::rename(&temp, root.join(FAILED))
}

pub fn confirm(install_dir: &Path, current_version: &str) -> DeltaResult<bool> {
    let JournalRead::Valid(journal) = read_journal(install_dir)? else {
        return Ok(false);
    };
    if journal.state != SwapState::Starting || journal.to != current_version {
        return Ok(false);
    }
    let root = staging_root(install_dir);
    fs::remove_file(root.join(JOURNAL))?;
    let _ = remove_any(&root.join(BACKUP));
    let _ = remove_any(&root.join(TRASH));
    let _ = remove_any(&root.join(FAILED));
    remove_helpers(install_dir);
    Ok(true)
}

#[cfg(test)]
#[path = "delta_tests.rs"]
mod tests;
