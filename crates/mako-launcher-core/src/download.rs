use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, bail};
use mako_assets::MinecraftDir;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use thiserror::Error;

use crate::reports::{self, ReportError};

const MANIFEST_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const RESOURCES_BASE: &str = "https://resources.download.minecraft.net";
const ALLOWED_HOSTS: [&str; 5] = [
    "piston-meta.mojang.com",
    "piston-data.mojang.com",
    "launchermeta.mojang.com",
    "launcher.mojang.com",
    "resources.download.minecraft.net",
];
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const RETRY_DELAY: Duration = Duration::from_millis(400);
const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
const MAX_META_BYTES: u64 = 4 * 1024 * 1024;
const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_JAR_BYTES: u64 = 256 * 1024 * 1024;
const MAX_OBJECT_BYTES: u64 = 128 * 1024 * 1024;
const MAX_OBJECTS: usize = 1 << 18;
const MAX_REDIRECTS: usize = 3;
const SHA1_HEX_LEN: usize = 40;
pub(crate) const IO_CHUNK: usize = 64 * 1024;
pub(crate) const WORKERS: usize = 4;
const COMPLETE_MARKER: &str = ".mako-complete";
const REPORTS_WORK: &str = ".mako-reports-work";
const MAX_SERVER_BYTES: u64 = 256 * 1024 * 1024;

pub(crate) static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub(crate) type DownloadResult<T> = std::result::Result<T, DownloadError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadEndpoints {
    pub manifest_url: String,
    pub resources_base: String,
    pub runtime_manifest_url: String,
    pub allow_local: bool,
}

impl Default for DownloadEndpoints {
    fn default() -> Self {
        Self {
            manifest_url: MANIFEST_URL.into(),
            resources_base: RESOURCES_BASE.into(),
            runtime_manifest_url: crate::java_runtime::RUNTIME_MANIFEST_URL.into(),
            allow_local: false,
        }
    }
}

#[cfg(test)]
impl DownloadEndpoints {
    pub fn local(base: &str) -> Self {
        Self {
            manifest_url: format!("{base}/version_manifest_v2.json"),
            resources_base: format!("{base}/objects"),
            runtime_manifest_url: format!("{base}/java-runtime/all.json"),
            allow_local: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadPhase {
    Manifest,
    VersionMeta,
    ClientJar,
    AssetIndex,
    AssetObjects,
    Java,
    Reports,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InstallSummary {
    pub version_id: String,
    pub asset_index_id: String,
    pub jar_path: PathBuf,
    pub jar_downloaded: bool,
    pub objects_downloaded: usize,
    pub objects_reused: usize,
    pub total_bytes_downloaded: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Progress {
    #[default]
    Idle,
    Running {
        version: String,
        phase: DownloadPhase,
        done: usize,
        total: usize,
        bytes_done: u64,
        bytes_total: u64,
        percent: u8,
    },
    Finished(InstallSummary),
    Failed {
        version: String,
        message: String,
    },
    Cancelled,
}

pub(crate) fn running(
    version: &str,
    phase: DownloadPhase,
    done: usize,
    total: usize,
    bytes_done: u64,
    bytes_total: u64,
) -> Progress {
    let percent = match phase {
        DownloadPhase::Manifest => 0,
        DownloadPhase::VersionMeta => 1,
        DownloadPhase::ClientJar => 2,
        DownloadPhase::AssetIndex => 5,
        DownloadPhase::Java => {
            if bytes_total == 0 {
                0
            } else {
                (u128::from(bytes_done.min(bytes_total)) * 100 / u128::from(bytes_total)) as u8
            }
        }
        DownloadPhase::Reports => 100,
        DownloadPhase::AssetObjects => {
            let share = if bytes_total == 0 {
                100
            } else {
                u128::from(bytes_done.min(bytes_total)) * 100 / u128::from(bytes_total)
            };
            6 + (share * 94 / 100) as u8
        }
    };
    Progress::Running {
        version: version.to_string(),
        phase,
        done,
        total,
        bytes_done,
        bytes_total,
        percent,
    }
}

#[derive(Debug, Error)]
pub enum DownloadError {
    #[error("could not start the download client")]
    Setup,
    #[error("invalid game version {0}")]
    InvalidVersion(String),
    #[error("Minecraft version {0} was not found in Mojang's manifest")]
    VersionNotFound(String),
    #[error("refused untrusted download URL {0}")]
    UntrustedUrl(String),
    #[error("download server answered HTTP {status} for {url}")]
    HttpStatus { url: String, status: u16 },
    #[error("network error while downloading: {0}")]
    Network(String),
    #[error("{what} exceeds the {max}-byte limit")]
    TooLarge { what: String, max: u64 },
    #[error("invalid download metadata: {0}")]
    InvalidMetadata(String),
    #[error("SHA-1 checksum mismatch for {what}")]
    ChecksumMismatch { what: String },
    #[error("size mismatch for {what}: expected {expected} bytes, got {actual}")]
    SizeMismatch {
        what: String,
        expected: u64,
        actual: u64,
    },
    #[error("{0}")]
    Reports(String),
    #[error("Mojang has no Java runtime \"{component}\" for platform {platform}")]
    RuntimeUnavailable { platform: String, component: String },
    #[error("Mojang does not publish a Java runtime for {os}/{arch}")]
    RuntimeUnsupportedPlatform { os: String, arch: String },
    #[error("download was cancelled")]
    Cancelled,
    #[error("disk error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<ReportError> for DownloadError {
    fn from(error: ReportError) -> Self {
        match error {
            ReportError::Cancelled => Self::Cancelled,
            other => Self::Reports(other.to_string()),
        }
    }
}

impl DownloadError {
    fn retryable(&self) -> bool {
        match self {
            Self::Network(_) | Self::ChecksumMismatch { .. } | Self::SizeMismatch { .. } => true,
            Self::HttpStatus { status, .. } => *status >= 500 || *status == 429,
            _ => false,
        }
    }
}

#[derive(Deserialize)]
struct ManifestReply {
    versions: Vec<ManifestVersion>,
}

#[derive(Deserialize)]
struct ManifestVersion {
    id: String,
    url: String,
    sha1: Option<String>,
}

#[derive(Deserialize)]
struct VersionMeta {
    downloads: VersionDownloads,
    #[serde(rename = "assetIndex")]
    asset_index: AssetIndexRef,
    #[serde(rename = "javaVersion", default)]
    java_version: Option<JavaVersionRef>,
}

#[derive(Deserialize)]
struct JavaVersionRef {
    component: String,
}

#[derive(Deserialize)]
struct VersionDownloads {
    client: DownloadArtifact,
    #[serde(default)]
    server: Option<DownloadArtifact>,
}

#[derive(Deserialize)]
struct DownloadArtifact {
    url: String,
    sha1: String,
    size: u64,
}

#[derive(Deserialize)]
struct AssetIndexRef {
    id: String,
    url: String,
    sha1: String,
    size: u64,
}

#[derive(Deserialize)]
struct AssetIndexFile {
    objects: HashMap<String, AssetObject>,
}

#[derive(Deserialize)]
struct AssetObject {
    hash: String,
    size: u64,
}

struct Target<'a> {
    url: &'a str,
    dest: &'a Path,
    sha1: Option<&'a str>,
    size: Option<u64>,
    max_bytes: u64,
    what: &'a str,
}

struct TempFile(Option<PathBuf>);

impl TempFile {
    fn new(dest: &Path) -> Self {
        let name = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("download");
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = dest.with_file_name(format!(".{name}.tmp.{}.{seq}", std::process::id()));
        Self(Some(path))
    }

    fn path(&self) -> &Path {
        self.0.as_deref().unwrap_or_else(|| Path::new(""))
    }

    fn commit(mut self, dest: &Path) -> std::io::Result<()> {
        let Some(tmp) = self.0.take() else {
            return Ok(());
        };
        match fs::rename(&tmp, dest) {
            Ok(()) => Ok(()),
            Err(_) if dest.exists() => {
                let _ = fs::remove_file(dest);
                fs::rename(&tmp, dest).inspect_err(|_| {
                    let _ = fs::remove_file(&tmp);
                })
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                Err(err)
            }
        }
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

struct ObjectStats {
    downloaded: usize,
    reused: usize,
    bytes: u64,
}

pub struct VersionDownloader {
    http: Client,
    endpoints: DownloadEndpoints,
}

impl VersionDownloader {
    pub fn new(endpoints: DownloadEndpoints) -> DownloadResult<Self> {
        let allow_local = endpoints.allow_local;
        let http = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= MAX_REDIRECTS {
                    attempt.stop()
                } else if validate_url(attempt.url().as_str(), allow_local).is_ok() {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .user_agent(concat!("MakoLauncher/", env!("MAKO_RELEASE_VERSION")))
            .build()
            .map_err(|_| DownloadError::Setup)?;
        Ok(Self { http, endpoints })
    }

    pub(crate) fn endpoints(&self) -> &DownloadEndpoints {
        &self.endpoints
    }

    pub(crate) fn http_client(&self) -> &Client {
        &self.http
    }

    pub fn install_version(
        &self,
        minecraft_dir: &Path,
        data_dir: &Path,
        version_id: &str,
        cancel: &AtomicBool,
        on_progress: &(dyn Fn(Progress) + Sync),
    ) -> DownloadResult<InstallSummary> {
        if !valid_id(version_id) {
            return Err(DownloadError::InvalidVersion(version_id.to_string()));
        }
        check_cancel(cancel)?;
        let _ = fs::remove_file(version_dir(minecraft_dir, version_id).join(COMPLETE_MARKER));

        on_progress(running(version_id, DownloadPhase::Manifest, 0, 1, 0, 0));
        let manifest_bytes = self.fetch_bytes(
            &self.endpoints.manifest_url,
            MAX_MANIFEST_BYTES,
            "version manifest",
            cancel,
        )?;
        let manifest: ManifestReply = serde_json::from_slice(&manifest_bytes)
            .map_err(|e| DownloadError::InvalidMetadata(format!("version manifest: {e}")))?;
        let entry = manifest
            .versions
            .into_iter()
            .find(|v| v.id == version_id)
            .ok_or_else(|| DownloadError::VersionNotFound(version_id.to_string()))?;
        let meta_sha1 = entry
            .sha1
            .as_deref()
            .map(|h| normalize_sha1(h, "version metadata sha1"))
            .transpose()?;

        let dirs = MinecraftDir::at(minecraft_dir);
        let json_path = dirs
            .version_json_path(version_id)
            .map_err(|_| DownloadError::InvalidVersion(version_id.to_string()))?;
        let jar_path = dirs
            .version_jar_path(version_id)
            .map_err(|_| DownloadError::InvalidVersion(version_id.to_string()))?;

        on_progress(running(version_id, DownloadPhase::VersionMeta, 0, 1, 0, 0));
        let mut total_bytes_downloaded = 0u64;
        let (meta_bytes_dl, _) = self.ensure_file(
            &Target {
                url: &entry.url,
                dest: &json_path,
                sha1: meta_sha1.as_deref(),
                size: None,
                max_bytes: MAX_META_BYTES,
                what: "version metadata",
            },
            cancel,
        )?;
        total_bytes_downloaded = total_bytes_downloaded.saturating_add(meta_bytes_dl);

        let meta_bytes = read_bounded_file(&json_path, MAX_META_BYTES, "version metadata")?;
        let meta: VersionMeta = serde_json::from_slice(&meta_bytes)
            .map_err(|e| DownloadError::InvalidMetadata(format!("{version_id}.json: {e}")))?;

        let jar_sha1 = normalize_sha1(&meta.downloads.client.sha1, "client jar sha1")?;
        let index_id = meta.asset_index.id.clone();
        if !valid_id(&index_id) {
            return Err(DownloadError::InvalidMetadata(format!(
                "invalid asset index id {index_id}"
            )));
        }
        let index_sha1 = normalize_sha1(&meta.asset_index.sha1, "asset index sha1")?;

        on_progress(running(
            version_id,
            DownloadPhase::ClientJar,
            0,
            1,
            0,
            meta.downloads.client.size,
        ));
        let (jar_bytes, jar_downloaded) = self.ensure_file(
            &Target {
                url: &meta.downloads.client.url,
                dest: &jar_path,
                sha1: Some(&jar_sha1),
                size: Some(meta.downloads.client.size),
                max_bytes: MAX_JAR_BYTES,
                what: "client jar",
            },
            cancel,
        )?;
        total_bytes_downloaded = total_bytes_downloaded.saturating_add(jar_bytes);

        on_progress(running(
            version_id,
            DownloadPhase::AssetIndex,
            0,
            1,
            0,
            meta.asset_index.size,
        ));
        let index_path = minecraft_dir
            .join("assets")
            .join("indexes")
            .join(format!("{index_id}.json"));
        let (index_bytes_dl, _) = self.ensure_file(
            &Target {
                url: &meta.asset_index.url,
                dest: &index_path,
                sha1: Some(&index_sha1),
                size: Some(meta.asset_index.size),
                max_bytes: MAX_INDEX_BYTES,
                what: "asset index",
            },
            cancel,
        )?;
        total_bytes_downloaded = total_bytes_downloaded.saturating_add(index_bytes_dl);

        let index_bytes = read_bounded_file(&index_path, MAX_INDEX_BYTES, "asset index")?;
        let objects = unique_objects(&index_bytes)?;
        let stats =
            self.download_objects(minecraft_dir, version_id, objects, cancel, on_progress)?;
        total_bytes_downloaded = total_bytes_downloaded.saturating_add(stats.bytes);

        if reports::required(version_id) && !reports::present(minecraft_dir, version_id) {
            let component = meta.java_version.as_ref().map(|v| v.component.as_str());
            let existing_runtime =
                component.and_then(|c| crate::java_runtime::installed_java(data_dir, c));
            let mut runtime_bytes = 0u64;
            let java = reports::resolve_java(existing_runtime, || {
                let Some(component) = component else {
                    return Err(reports::RuntimeDownloadError::Failed(format!(
                        "{version_id} metadata did not specify a Java runtime component"
                    )));
                };
                match self.install_java_runtime(
                    data_dir,
                    version_id,
                    component,
                    cancel,
                    on_progress,
                ) {
                    Ok(summary) => {
                        runtime_bytes = summary.bytes_downloaded;
                        Ok(summary.java_path)
                    }
                    Err(DownloadError::Cancelled) => Err(reports::RuntimeDownloadError::Cancelled),
                    Err(err) => Err(reports::RuntimeDownloadError::Failed(err.to_string())),
                }
            })?;
            total_bytes_downloaded = total_bytes_downloaded.saturating_add(runtime_bytes);
            self.build_reports(minecraft_dir, version_id, &meta, &java, cancel, on_progress)?;
        }

        fs::write(
            version_dir(minecraft_dir, version_id).join(COMPLETE_MARKER),
            index_id.as_bytes(),
        )?;

        Ok(InstallSummary {
            version_id: version_id.to_string(),
            asset_index_id: index_id,
            jar_path,
            jar_downloaded,
            objects_downloaded: stats.downloaded,
            objects_reused: stats.reused,
            total_bytes_downloaded,
        })
    }

    fn build_reports(
        &self,
        minecraft_dir: &Path,
        version_id: &str,
        meta: &VersionMeta,
        java: &Path,
        cancel: &AtomicBool,
        on_progress: &(dyn Fn(Progress) + Sync),
    ) -> DownloadResult<()> {
        let server = meta.downloads.server.as_ref().ok_or_else(|| {
            DownloadError::InvalidMetadata(format!("{version_id} has no server download"))
        })?;
        let server_sha1 = normalize_sha1(&server.sha1, "server jar sha1")?;
        on_progress(running(
            version_id,
            DownloadPhase::Reports,
            0,
            1,
            0,
            server.size,
        ));
        let work_dir = version_dir(minecraft_dir, version_id).join(REPORTS_WORK);
        let _ = fs::remove_dir_all(&work_dir);
        fs::create_dir_all(&work_dir)?;
        let jar = work_dir.join("server.jar");
        let outcome = self
            .ensure_file(
                &Target {
                    url: &server.url,
                    dest: &jar,
                    sha1: Some(&server_sha1),
                    size: Some(server.size),
                    max_bytes: MAX_SERVER_BYTES,
                    what: "server jar",
                },
                cancel,
            )
            .and_then(|_| {
                let generated = reports::generate(java, &jar, &work_dir, cancel)?;
                reports::install(&generated, &reports::reports_dir(minecraft_dir, version_id))?;
                Ok(())
            });
        let _ = fs::remove_dir_all(&work_dir);
        outcome
    }

    fn download_objects(
        &self,
        minecraft_dir: &Path,
        version_id: &str,
        objects: Vec<(String, u64)>,
        cancel: &AtomicBool,
        on_progress: &(dyn Fn(Progress) + Sync),
    ) -> DownloadResult<ObjectStats> {
        let total = objects.len();
        let bytes_total: u64 = objects.iter().map(|(_, size)| *size).sum();
        on_progress(running(
            version_id,
            DownloadPhase::AssetObjects,
            0,
            total,
            0,
            bytes_total,
        ));

        let resources_base = self.endpoints.resources_base.trim_end_matches('/');
        let objects_dir = minecraft_dir.join("assets").join("objects");
        let next = AtomicUsize::new(0);
        let abort = AtomicBool::new(false);
        let done = AtomicUsize::new(0);
        let downloaded = AtomicUsize::new(0);
        let reused = AtomicUsize::new(0);
        let bytes_done = AtomicU64::new(0);
        let bytes_fetched = AtomicU64::new(0);
        let failure: Mutex<Option<DownloadError>> = Mutex::new(None);

        std::thread::scope(|scope| {
            for _ in 0..WORKERS.min(total.max(1)) {
                scope.spawn(|| {
                    loop {
                        if abort.load(Ordering::Acquire) || cancel.load(Ordering::Acquire) {
                            break;
                        }
                        let index = next.fetch_add(1, Ordering::AcqRel);
                        let Some((hash, size)) = objects.get(index) else {
                            break;
                        };
                        let prefix = &hash[..2];
                        let dest = objects_dir.join(prefix).join(hash);
                        let url = format!("{resources_base}/{prefix}/{hash}");
                        let outcome = self.ensure_file(
                            &Target {
                                url: &url,
                                dest: &dest,
                                sha1: Some(hash),
                                size: Some(*size),
                                max_bytes: MAX_OBJECT_BYTES,
                                what: hash,
                            },
                            cancel,
                        );
                        match outcome {
                            Ok((fetched, was_downloaded)) => {
                                if was_downloaded {
                                    downloaded.fetch_add(1, Ordering::AcqRel);
                                    bytes_fetched.fetch_add(fetched, Ordering::AcqRel);
                                } else {
                                    reused.fetch_add(1, Ordering::AcqRel);
                                }
                                let now_done = done.fetch_add(1, Ordering::AcqRel) + 1;
                                let now_bytes =
                                    bytes_done.fetch_add(*size, Ordering::AcqRel) + *size;
                                on_progress(running(
                                    version_id,
                                    DownloadPhase::AssetObjects,
                                    now_done,
                                    total,
                                    now_bytes,
                                    bytes_total,
                                ));
                            }
                            Err(error) => {
                                abort.store(true, Ordering::Release);
                                if let Ok(mut slot) = failure.lock()
                                    && slot.is_none()
                                {
                                    *slot = Some(error);
                                }
                                break;
                            }
                        }
                    }
                });
            }
        });

        if let Ok(mut slot) = failure.lock()
            && let Some(error) = slot.take()
        {
            return Err(error);
        }
        check_cancel(cancel)?;
        Ok(ObjectStats {
            downloaded: downloaded.load(Ordering::Acquire),
            reused: reused.load(Ordering::Acquire),
            bytes: bytes_fetched.load(Ordering::Acquire),
        })
    }

    pub(crate) fn with_retry<T>(
        &self,
        cancel: &AtomicBool,
        mut attempt: impl FnMut() -> DownloadResult<T>,
    ) -> DownloadResult<T> {
        match attempt() {
            Err(error) if error.retryable() => {
                check_cancel(cancel)?;
                std::thread::sleep(RETRY_DELAY);
                attempt()
            }
            other => other,
        }
    }

    pub(crate) fn fetch_bytes(
        &self,
        url: &str,
        max_bytes: u64,
        what: &str,
        cancel: &AtomicBool,
    ) -> DownloadResult<Vec<u8>> {
        self.with_retry(cancel, || {
            check_cancel(cancel)?;
            let parsed = validate_url(url, self.endpoints.allow_local)?;
            let mut response = self
                .http
                .get(parsed)
                .send()
                .map_err(|e| DownloadError::Network(e.to_string()))?;
            if !response.status().is_success() {
                return Err(DownloadError::HttpStatus {
                    url: url.to_string(),
                    status: response.status().as_u16(),
                });
            }
            let mut out = Vec::new();
            let mut buf = [0u8; IO_CHUNK];
            loop {
                check_cancel(cancel)?;
                let read = response
                    .read(&mut buf)
                    .map_err(|e| DownloadError::Network(e.to_string()))?;
                if read == 0 {
                    break;
                }
                if out.len() as u64 + read as u64 > max_bytes {
                    return Err(DownloadError::TooLarge {
                        what: what.to_string(),
                        max: max_bytes,
                    });
                }
                out.extend_from_slice(&buf[..read]);
            }
            Ok(out)
        })
    }

    fn ensure_file(&self, target: &Target<'_>, cancel: &AtomicBool) -> DownloadResult<(u64, bool)> {
        if verify_existing(target.dest, target.sha1, target.size, cancel)? {
            return Ok((0, false));
        }
        let written = self.with_retry(cancel, || self.download_file(target, cancel))?;
        Ok((written, true))
    }

    fn download_file(&self, target: &Target<'_>, cancel: &AtomicBool) -> DownloadResult<u64> {
        check_cancel(cancel)?;
        if let Some(size) = target.size
            && size > target.max_bytes
        {
            return Err(DownloadError::TooLarge {
                what: target.what.to_string(),
                max: target.max_bytes,
            });
        }
        let parsed = validate_url(target.url, self.endpoints.allow_local)?;
        if let Some(parent) = target.dest.parent() {
            fs::create_dir_all(parent)?;
        }

        let mut response = self
            .http
            .get(parsed)
            .send()
            .map_err(|e| DownloadError::Network(e.to_string()))?;
        if !response.status().is_success() {
            return Err(DownloadError::HttpStatus {
                url: target.url.to_string(),
                status: response.status().as_u16(),
            });
        }

        let temp = TempFile::new(target.dest);
        let mut file = File::create(temp.path())?;
        let mut hasher = Sha1::new();
        let mut written = 0u64;
        let mut buf = [0u8; IO_CHUNK];
        loop {
            check_cancel(cancel)?;
            let read = response
                .read(&mut buf)
                .map_err(|e| DownloadError::Network(e.to_string()))?;
            if read == 0 {
                break;
            }
            written = written.saturating_add(read as u64);
            if written > target.max_bytes {
                return Err(DownloadError::TooLarge {
                    what: target.what.to_string(),
                    max: target.max_bytes,
                });
            }
            hasher.update(&buf[..read]);
            file.write_all(&buf[..read])?;
        }
        file.flush()?;
        drop(file);

        if let Some(expected) = target.size
            && written != expected
        {
            return Err(DownloadError::SizeMismatch {
                what: target.what.to_string(),
                expected,
                actual: written,
            });
        }
        if let Some(expected) = target.sha1
            && hex_lower(&hasher.finalize()) != expected
        {
            return Err(DownloadError::ChecksumMismatch {
                what: target.what.to_string(),
            });
        }
        temp.commit(target.dest)?;
        Ok(written)
    }
}

fn unique_objects(index_bytes: &[u8]) -> DownloadResult<Vec<(String, u64)>> {
    let index: AssetIndexFile = serde_json::from_slice(index_bytes)
        .map_err(|e| DownloadError::InvalidMetadata(format!("asset index: {e}")))?;
    if index.objects.len() > MAX_OBJECTS {
        return Err(DownloadError::TooLarge {
            what: "asset object table".into(),
            max: MAX_OBJECTS as u64,
        });
    }
    let mut unique: BTreeMap<String, u64> = BTreeMap::new();
    for (name, object) in index.objects {
        let hash = normalize_sha1(&object.hash, &format!("object {name}"))?;
        if object.size > MAX_OBJECT_BYTES {
            return Err(DownloadError::TooLarge {
                what: format!("object {hash}"),
                max: MAX_OBJECT_BYTES,
            });
        }
        match unique.get(&hash) {
            Some(&previous) if previous != object.size => {
                return Err(DownloadError::InvalidMetadata(format!(
                    "conflicting sizes for object {hash}"
                )));
            }
            Some(_) => {}
            None => {
                unique.insert(hash, object.size);
            }
        }
    }
    Ok(unique.into_iter().collect())
}

fn version_dir(minecraft_dir: &Path, version_id: &str) -> PathBuf {
    minecraft_dir.join("versions").join(version_id)
}

#[derive(Debug, PartialEq, Eq)]
pub enum GameFiles {
    Existing,
    Own(PathBuf),
    Missing,
}

pub fn own_files_complete(own_dir: &Path) -> bool {
    version_dir(own_dir, mako_assets::GAME_VERSION)
        .join(COMPLETE_MARKER)
        .is_file()
        && MinecraftDir::at(own_dir).has_game_files()
}

pub fn resolve(existing: Option<&MinecraftDir>, own_dir: &Path) -> GameFiles {
    if existing.is_some_and(MinecraftDir::has_game_files) {
        GameFiles::Existing
    } else if own_files_complete(own_dir) {
        GameFiles::Own(own_dir.to_path_buf())
    } else {
        GameFiles::Missing
    }
}

pub fn resolve_version(
    existing: Option<&MinecraftDir>,
    own_dir: &Path,
    version_id: &str,
) -> GameFiles {
    if version_id == mako_assets::GAME_VERSION {
        return resolve(existing, own_dir);
    }
    if existing.is_some_and(|dir| is_version_installed(dir.root(), version_id)) {
        GameFiles::Existing
    } else if is_version_installed(own_dir, version_id) {
        GameFiles::Own(own_dir.to_path_buf())
    } else {
        GameFiles::Missing
    }
}

pub fn is_version_installed(minecraft_dir: &Path, version_id: &str) -> bool {
    let dir = MinecraftDir::at(minecraft_dir);
    if !dir.has_version(version_id) {
        return false;
    }
    let Ok(index_id) = dir.asset_index_for_version(version_id) else {
        return false;
    };
    if reports::required(version_id) && !reports::present(minecraft_dir, version_id) {
        return false;
    }
    minecraft_dir
        .join("assets")
        .join("indexes")
        .join(format!("{index_id}.json"))
        .is_file()
}

#[derive(Default)]
pub struct VersionInstaller {
    progress: Mutex<Progress>,
    cancel: AtomicBool,
    running: AtomicBool,
}

impl VersionInstaller {
    pub fn progress(&self) -> Progress {
        self.progress.lock().map_or(Progress::Idle, |p| p.clone())
    }

    pub fn running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    fn set(&self, progress: Progress) {
        if let Ok(mut guard) = self.progress.lock() {
            *guard = progress;
        }
    }

    pub fn start(
        self: &Arc<Self>,
        minecraft_dir: PathBuf,
        data_dir: PathBuf,
        version_id: String,
    ) -> Result<()> {
        if self
            .running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            bail!("The Minecraft files are already downloading.");
        }
        self.cancel.store(false, Ordering::Release);
        self.set(running(&version_id, DownloadPhase::Manifest, 0, 1, 0, 0));
        let state = Arc::clone(self);
        std::thread::spawn(move || {
            let downloader = match VersionDownloader::new(DownloadEndpoints::default()) {
                Ok(downloader) => downloader,
                Err(err) => {
                    state.set(Progress::Failed {
                        version: version_id,
                        message: err.to_string(),
                    });
                    state.running.store(false, Ordering::Release);
                    return;
                }
            };
            let outcome = downloader.install_version(
                &minecraft_dir,
                &data_dir,
                &version_id,
                &state.cancel,
                &|p| {
                    state.set(p);
                },
            );
            match outcome {
                Ok(summary) => state.set(Progress::Finished(summary)),
                Err(DownloadError::Cancelled) => state.set(Progress::Cancelled),
                Err(err) => state.set(Progress::Failed {
                    version: version_id,
                    message: err.to_string(),
                }),
            }
            state.running.store(false, Ordering::Release);
        });
        Ok(())
    }
}

pub(crate) fn check_cancel(cancel: &AtomicBool) -> DownloadResult<()> {
    if cancel.load(Ordering::Acquire) {
        Err(DownloadError::Cancelled)
    } else {
        Ok(())
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id != "." && id != ".." && !id.contains(['/', '\\', '\0'])
}

pub(crate) fn normalize_sha1(raw: &str, what: &str) -> DownloadResult<String> {
    if raw.len() != SHA1_HEX_LEN || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(DownloadError::InvalidMetadata(format!(
            "invalid SHA-1 for {what}"
        )));
    }
    Ok(raw.to_ascii_lowercase())
}

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub(crate) fn validate_url(raw: &str, allow_local: bool) -> DownloadResult<url::Url> {
    let parsed = url::Url::parse(raw).map_err(|_| DownloadError::UntrustedUrl(raw.into()))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| DownloadError::UntrustedUrl(raw.into()))?;
    if allow_local {
        if matches!(parsed.scheme(), "http" | "https") && matches!(host, "127.0.0.1" | "localhost")
        {
            return Ok(parsed);
        }
        return Err(DownloadError::UntrustedUrl(raw.into()));
    }
    if parsed.scheme() == "https" && ALLOWED_HOSTS.contains(&host) {
        return Ok(parsed);
    }
    Err(DownloadError::UntrustedUrl(raw.into()))
}

fn read_bounded_file(path: &Path, max_bytes: u64, what: &str) -> DownloadResult<Vec<u8>> {
    let file = File::open(path)?;
    let mut out = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut out)?;
    if out.len() as u64 > max_bytes {
        return Err(DownloadError::TooLarge {
            what: what.into(),
            max: max_bytes,
        });
    }
    Ok(out)
}

pub(crate) fn verify_existing(
    path: &Path,
    expected_sha1: Option<&str>,
    expected_size: Option<u64>,
    cancel: &AtomicBool,
) -> DownloadResult<bool> {
    let Ok(meta) = fs::metadata(path) else {
        return Ok(false);
    };
    if !meta.is_file() {
        return Ok(false);
    }
    if let Some(size) = expected_size
        && meta.len() != size
    {
        return Ok(false);
    }
    let Some(expected) = expected_sha1 else {
        return Ok(false);
    };
    let mut file = File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; IO_CHUNK];
    loop {
        check_cancel(cancel)?;
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hex_lower(&hasher.finalize()) == expected)
}

#[cfg(test)]
#[path = "download_tests.rs"]
mod tests;
