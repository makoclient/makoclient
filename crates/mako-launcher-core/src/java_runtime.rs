use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use serde::Deserialize;
use sha1::{Digest, Sha1};

use crate::download::{
    self, DownloadError, DownloadPhase, DownloadResult, IO_CHUNK, TEMP_SEQ, VersionDownloader,
    WORKERS, check_cancel, hex_lower, normalize_sha1, running, valid_id, validate_url,
    verify_existing,
};

pub const RUNTIME_MANIFEST_URL: &str = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
const MAX_RUNTIME_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
const MAX_RUNTIME_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_RUNTIME_ENTRIES: usize = 1 << 16;

pub fn platform_key(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("linux"),
        ("linux", "x86") => Some("linux-i386"),
        ("macos", "x86_64") => Some("mac-os"),
        ("macos", "aarch64") => Some("mac-os-arm64"),
        ("windows", "x86_64") => Some("windows-x64"),
        ("windows", "aarch64") => Some("windows-arm64"),
        ("windows", "x86") => Some("windows-x86"),
        _ => None,
    }
}

pub fn current_platform_key() -> Option<&'static str> {
    platform_key(std::env::consts::OS, std::env::consts::ARCH)
}

pub fn runtime_root(data_dir: &Path) -> PathBuf {
    data_dir.join("runtime")
}

pub fn component_dir(data_dir: &Path, component: &str) -> DownloadResult<PathBuf> {
    if !valid_id(component) {
        return Err(DownloadError::InvalidMetadata(format!(
            "invalid Java runtime component {component}"
        )));
    }
    Ok(runtime_root(data_dir).join(component))
}

pub fn java_executable_for_os(component_dir: &Path, os: &str) -> PathBuf {
    match os {
        "windows" => component_dir.join("bin").join("java.exe"),
        "macos" => component_dir.join("jre.bundle/Contents/Home/bin/java"),
        _ => component_dir.join("bin").join("java"),
    }
}

pub fn java_executable(component_dir: &Path) -> PathBuf {
    java_executable_for_os(component_dir, std::env::consts::OS)
}

pub fn installed_java(data_dir: &Path, component: &str) -> Option<PathBuf> {
    let dir = component_dir(data_dir, component).ok()?;
    let exe = java_executable(&dir);
    exe.is_file().then_some(exe)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeManifestRef {
    pub url: String,
    pub sha1: String,
    pub size: u64,
}

#[derive(Deserialize)]
struct RuntimeRelease {
    manifest: RawManifestRef,
}

#[derive(Deserialize)]
struct RawManifestRef {
    url: String,
    sha1: String,
    size: u64,
}

pub fn pick_runtime_manifest(
    all_json: &[u8],
    platform: &str,
    component: &str,
) -> DownloadResult<RuntimeManifestRef> {
    let catalog: HashMap<String, HashMap<String, Vec<RuntimeRelease>>> =
        serde_json::from_slice(all_json)
            .map_err(|e| DownloadError::InvalidMetadata(format!("Java runtime catalog: {e}")))?;
    let release = catalog
        .get(platform)
        .and_then(|components| components.get(component))
        .and_then(|releases| releases.first())
        .ok_or_else(|| DownloadError::RuntimeUnavailable {
            platform: platform.to_string(),
            component: component.to_string(),
        })?;
    if release.manifest.size > MAX_RUNTIME_MANIFEST_BYTES {
        return Err(DownloadError::TooLarge {
            what: format!("Java runtime manifest for {component}"),
            max: MAX_RUNTIME_MANIFEST_BYTES,
        });
    }
    let sha1 = normalize_sha1(
        &release.manifest.sha1,
        &format!("Java runtime {component} manifest sha1"),
    )?;
    Ok(RuntimeManifestRef {
        url: release.manifest.url.clone(),
        sha1,
        size: release.manifest.size,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeFile {
    pub rel_path: PathBuf,
    pub url: String,
    pub sha1: String,
    pub size: u64,
    pub executable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeLink {
    pub rel_path: PathBuf,
    pub target: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimePlan {
    pub directories: Vec<PathBuf>,
    pub files: Vec<RuntimeFile>,
    pub links: Vec<RuntimeLink>,
    pub total_bytes: u64,
}

#[derive(Deserialize)]
struct RawRuntimeManifest {
    files: BTreeMap<String, RawManifestEntry>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum RawManifestEntry {
    Directory,
    File {
        downloads: RuntimeFileDownloads,
        #[serde(default)]
        executable: bool,
    },
    Link {
        target: String,
    },
}

#[derive(Deserialize)]
struct RuntimeFileDownloads {
    raw: RuntimeFileDownload,
}

#[derive(Deserialize)]
struct RuntimeFileDownload {
    url: String,
    sha1: String,
    size: u64,
}

fn safe_relative_path(raw: &str) -> DownloadResult<PathBuf> {
    if raw.is_empty() || raw.contains(['\0', '\\']) || raw.starts_with('/') {
        return Err(DownloadError::InvalidMetadata(format!(
            "unsafe runtime path {raw}"
        )));
    }
    for segment in raw.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(DownloadError::InvalidMetadata(format!(
                "unsafe runtime path segment in {raw}"
            )));
        }
    }
    let path = PathBuf::from(raw);
    if path.as_os_str().is_empty()
        || !path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(DownloadError::InvalidMetadata(format!(
            "unsafe runtime path {raw}"
        )));
    }
    Ok(path)
}

fn validate_link_target(rel_path: &Path, target: &str) -> DownloadResult<()> {
    if target.is_empty() || target.contains(['\0', '\\', ':']) || target.starts_with('/') {
        return Err(DownloadError::InvalidMetadata(format!(
            "unsafe runtime symlink target {target}"
        )));
    }
    let mut depth = rel_path
        .components()
        .count()
        .checked_sub(1)
        .ok_or_else(|| DownloadError::InvalidMetadata("empty runtime symlink path".to_string()))?;
    for segment in target.split('/') {
        if segment.is_empty() {
            return Err(DownloadError::InvalidMetadata(format!(
                "unsafe runtime symlink target {target}"
            )));
        }
        match segment {
            "." => {}
            ".." => {
                depth = depth.checked_sub(1).ok_or_else(|| {
                    DownloadError::InvalidMetadata(format!(
                        "runtime symlink target escapes root: {target}"
                    ))
                })?;
            }
            _ => {
                depth = depth.checked_add(1).ok_or_else(|| {
                    DownloadError::InvalidMetadata(format!(
                        "runtime symlink target depth overflow: {target}"
                    ))
                })?;
            }
        }
    }
    Ok(())
}

pub fn parse_runtime_files(manifest_json: &[u8]) -> DownloadResult<RuntimePlan> {
    let raw_manifest: RawRuntimeManifest = serde_json::from_slice(manifest_json)
        .map_err(|e| DownloadError::InvalidMetadata(format!("Java runtime manifest: {e}")))?;
    if raw_manifest.files.len() > MAX_RUNTIME_ENTRIES {
        return Err(DownloadError::TooLarge {
            what: "Java runtime file table".into(),
            max: MAX_RUNTIME_ENTRIES as u64,
        });
    }
    let mut plan = RuntimePlan::default();
    for (raw_path, entry) in raw_manifest.files {
        let rel_path = safe_relative_path(&raw_path)?;
        match entry {
            RawManifestEntry::Directory => plan.directories.push(rel_path),
            RawManifestEntry::File {
                downloads,
                executable,
            } => {
                let raw = downloads.raw;
                let sha1 = normalize_sha1(&raw.sha1, &format!("runtime file {raw_path}"))?;
                if raw.size > MAX_RUNTIME_FILE_BYTES {
                    return Err(DownloadError::TooLarge {
                        what: format!("runtime file {raw_path}"),
                        max: MAX_RUNTIME_FILE_BYTES,
                    });
                }
                plan.total_bytes = plan.total_bytes.checked_add(raw.size).ok_or_else(|| {
                    DownloadError::InvalidMetadata("Java runtime size overflow".into())
                })?;
                plan.files.push(RuntimeFile {
                    rel_path,
                    url: raw.url,
                    sha1,
                    size: raw.size,
                    executable,
                });
            }
            RawManifestEntry::Link { target } => {
                validate_link_target(&rel_path, &target)?;
                plan.links.push(RuntimeLink { rel_path, target });
            }
        }
    }
    Ok(plan)
}

pub fn matches_existing_file(
    path: &Path,
    expected_sha1: &str,
    expected_size: u64,
    cancel: &AtomicBool,
) -> DownloadResult<bool> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(false);
    };
    if !meta.file_type().is_file() {
        return Ok(false);
    }
    verify_existing(path, Some(expected_sha1), Some(expected_size), cancel)
}

struct TempDir(Option<PathBuf>);

impl TempDir {
    fn new(final_dir: &Path) -> std::io::Result<Self> {
        let name = final_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("runtime");
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = final_dir.with_file_name(format!(".{name}.tmp.{}.{seq}", std::process::id()));
        fs::create_dir_all(&path)?;
        Ok(Self(Some(path)))
    }

    fn path(&self) -> &Path {
        self.0.as_deref().unwrap_or_else(|| Path::new(""))
    }

    fn commit(mut self, dest: &Path) -> std::io::Result<()> {
        let Some(tmp) = self.0.take() else {
            return Ok(());
        };
        if !dest.exists() && fs::symlink_metadata(dest).is_err() {
            return fs::rename(&tmp, dest).inspect_err(|_| {
                let _ = fs::remove_dir_all(&tmp);
            });
        }
        let name = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("runtime");
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let backup = dest.with_file_name(format!(".{name}.old.{}.{seq}", std::process::id()));
        if let Err(err) = fs::rename(dest, &backup) {
            let _ = fs::remove_dir_all(&tmp);
            return Err(err);
        }
        if let Err(err) = fs::rename(&tmp, dest) {
            let _ = fs::rename(&backup, dest);
            let _ = fs::remove_dir_all(&tmp);
            return Err(err);
        }
        let _ = fs::remove_dir_all(&backup);
        Ok(())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

#[cfg(unix)]
fn set_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms)
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(_path: &Path) -> bool {
    true
}

#[cfg(unix)]
fn apply_links(staging: &Path, links: &[RuntimeLink]) -> std::io::Result<()> {
    use std::os::unix::fs::symlink;
    for link in links {
        let dest = staging.join(&link.rel_path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        if fs::symlink_metadata(&dest).is_ok() {
            let _ = fs::remove_file(&dest);
        }
        symlink(&link.target, &dest)?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn apply_links(_staging: &Path, _links: &[RuntimeLink]) -> std::io::Result<()> {
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeInstallSummary {
    pub component: String,
    pub runtime_dir: PathBuf,
    pub java_path: PathBuf,
    pub files_downloaded: usize,
    pub files_reused: usize,
    pub bytes_downloaded: u64,
}

impl VersionDownloader {
    pub fn install_java_runtime(
        &self,
        data_dir: &Path,
        version_id: &str,
        component: &str,
        cancel: &AtomicBool,
        on_progress: &(dyn Fn(download::Progress) + Sync),
    ) -> DownloadResult<RuntimeInstallSummary> {
        check_cancel(cancel)?;
        let final_dir = component_dir(data_dir, component)?;
        let platform =
            current_platform_key().ok_or_else(|| DownloadError::RuntimeUnsupportedPlatform {
                os: std::env::consts::OS.into(),
                arch: std::env::consts::ARCH.into(),
            })?;
        on_progress(running(version_id, DownloadPhase::Java, 0, 0, 0, 0));

        let all_bytes = self.fetch_bytes(
            &self.endpoints().runtime_manifest_url,
            MAX_RUNTIME_MANIFEST_BYTES,
            "Java runtime manifest",
            cancel,
        )?;
        let manifest_ref = pick_runtime_manifest(&all_bytes, platform, component)?;

        let manifest_what = format!("Java runtime manifest for {component}");
        let manifest_bytes = self.with_retry(cancel, || {
            let bytes = self.fetch_bytes(
                &manifest_ref.url,
                MAX_RUNTIME_MANIFEST_BYTES,
                &manifest_what,
                cancel,
            )?;
            if bytes.len() as u64 != manifest_ref.size {
                return Err(DownloadError::SizeMismatch {
                    what: manifest_what.clone(),
                    expected: manifest_ref.size,
                    actual: bytes.len() as u64,
                });
            }
            if hex_lower(&Sha1::digest(&bytes)) != manifest_ref.sha1 {
                return Err(DownloadError::ChecksumMismatch {
                    what: manifest_what.clone(),
                });
            }
            Ok(bytes)
        })?;

        let plan = parse_runtime_files(&manifest_bytes)?;
        for file in &plan.files {
            validate_url(&file.url, self.endpoints().allow_local)?;
        }

        fs::create_dir_all(runtime_root(data_dir))?;
        let staging = TempDir::new(&final_dir)?;
        for rel in &plan.directories {
            fs::create_dir_all(staging.path().join(rel))?;
        }

        let total = plan.files.len();
        let bytes_total = plan.total_bytes;
        on_progress(running(
            version_id,
            DownloadPhase::Java,
            0,
            total,
            0,
            bytes_total,
        ));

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
                        let Some(file) = plan.files.get(index) else {
                            break;
                        };
                        let outcome = self.stage_runtime_file(
                            file,
                            &final_dir,
                            staging.path(),
                            cancel,
                            &|delta| {
                                let now_bytes =
                                    bytes_done.fetch_add(delta, Ordering::AcqRel) + delta;
                                let now_done = done.load(Ordering::Acquire);
                                on_progress(running(
                                    version_id,
                                    DownloadPhase::Java,
                                    now_done,
                                    total,
                                    now_bytes,
                                    bytes_total,
                                ));
                            },
                            &|reported| {
                                if reported > 0 {
                                    bytes_done.fetch_sub(reported, Ordering::AcqRel);
                                }
                            },
                        );
                        match outcome {
                            Ok(Some(written)) => {
                                downloaded.fetch_add(1, Ordering::AcqRel);
                                bytes_fetched.fetch_add(written, Ordering::AcqRel);
                                let now_done = done.fetch_add(1, Ordering::AcqRel) + 1;
                                let now_bytes = bytes_done.load(Ordering::Acquire);
                                on_progress(running(
                                    version_id,
                                    DownloadPhase::Java,
                                    now_done,
                                    total,
                                    now_bytes,
                                    bytes_total,
                                ));
                            }
                            Ok(None) => {
                                reused.fetch_add(1, Ordering::AcqRel);
                                let now_done = done.fetch_add(1, Ordering::AcqRel) + 1;
                                let now_bytes =
                                    bytes_done.fetch_add(file.size, Ordering::AcqRel) + file.size;
                                on_progress(running(
                                    version_id,
                                    DownloadPhase::Java,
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

        apply_links(staging.path(), &plan.links)?;
        if !java_executable(staging.path()).is_file() {
            return Err(DownloadError::InvalidMetadata(
                "Java runtime did not contain a java executable".into(),
            ));
        }
        staging.commit(&final_dir)?;

        Ok(RuntimeInstallSummary {
            component: component.to_string(),
            java_path: java_executable(&final_dir),
            runtime_dir: final_dir,
            files_downloaded: downloaded.load(Ordering::Acquire),
            files_reused: reused.load(Ordering::Acquire),
            bytes_downloaded: bytes_fetched.load(Ordering::Acquire),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn stage_runtime_file(
        &self,
        file: &RuntimeFile,
        final_dir: &Path,
        staging_dir: &Path,
        cancel: &AtomicBool,
        on_chunk: &(dyn Fn(u64) + Sync),
        on_rollback: &(dyn Fn(u64) + Sync),
    ) -> DownloadResult<Option<u64>> {
        let existing_path = final_dir.join(&file.rel_path);
        let staged_path = staging_dir.join(&file.rel_path);
        if matches_existing_file(&existing_path, &file.sha1, file.size, cancel)? {
            if let Some(parent) = staged_path.parent() {
                fs::create_dir_all(parent)?;
            }
            if file.executable && !is_executable(&existing_path) {
                fs::copy(&existing_path, &staged_path)?;
                set_executable(&staged_path)?;
            } else if fs::hard_link(&existing_path, &staged_path).is_err() {
                fs::copy(&existing_path, &staged_path)?;
                if file.executable {
                    set_executable(&staged_path)?;
                }
            }
            return Ok(None);
        }

        let written = self.with_retry(cancel, || {
            let mut reported = 0u64;
            let result =
                self.download_runtime_file_attempt(file, &staged_path, cancel, &mut |delta| {
                    reported = reported.saturating_add(delta);
                    on_chunk(delta);
                });
            if result.is_err() {
                on_rollback(reported);
                let _ = fs::remove_file(&staged_path);
            }
            result
        })?;
        if file.executable {
            set_executable(&staged_path)?;
        }
        Ok(Some(written))
    }

    fn download_runtime_file_attempt(
        &self,
        file: &RuntimeFile,
        dest: &Path,
        cancel: &AtomicBool,
        on_chunk: &mut dyn FnMut(u64),
    ) -> DownloadResult<u64> {
        check_cancel(cancel)?;
        let what = file.rel_path.to_string_lossy();
        if file.size > MAX_RUNTIME_FILE_BYTES {
            return Err(DownloadError::TooLarge {
                what: what.into_owned(),
                max: MAX_RUNTIME_FILE_BYTES,
            });
        }
        let parsed = validate_url(&file.url, self.endpoints().allow_local)?;
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }

        let mut response = self
            .http_client()
            .get(parsed)
            .send()
            .map_err(|e| DownloadError::Network(e.to_string()))?;
        if !response.status().is_success() {
            return Err(DownloadError::HttpStatus {
                url: file.url.clone(),
                status: response.status().as_u16(),
            });
        }

        let mut out = File::create(dest)?;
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
            if written > MAX_RUNTIME_FILE_BYTES {
                return Err(DownloadError::TooLarge {
                    what: what.into_owned(),
                    max: MAX_RUNTIME_FILE_BYTES,
                });
            }
            hasher.update(&buf[..read]);
            out.write_all(&buf[..read])?;
            on_chunk(read as u64);
        }
        out.flush()?;
        drop(out);

        if written != file.size {
            return Err(DownloadError::SizeMismatch {
                what: what.into_owned(),
                expected: file.size,
                actual: written,
            });
        }
        if hex_lower(&hasher.finalize()) != file.sha1 {
            return Err(DownloadError::ChecksumMismatch {
                what: what.into_owned(),
            });
        }
        Ok(written)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::*;
    use crate::download::{DownloadEndpoints, Progress};

    fn sha1_hex(bytes: &[u8]) -> String {
        hex_lower(&Sha1::digest(bytes))
    }

    struct Route {
        body: Vec<u8>,
        fail_first: usize,
    }

    struct TestServer {
        base: String,
        hits: Arc<Mutex<HashMap<String, usize>>>,
    }

    impl TestServer {
        fn hits(&self, path: &str) -> usize {
            self.hits.lock().unwrap().get(path).copied().unwrap_or(0)
        }
    }

    fn serve(build: impl FnOnce(&str) -> Vec<(String, Route)>) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let routes: HashMap<String, Route> = build(&base).into_iter().collect();
        let hits: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
        let seen = Arc::clone(&hits);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let Ok(clone) = stream.try_clone() else {
                    continue;
                };
                let mut reader = BufReader::new(clone);
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    continue;
                }
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
                        break;
                    }
                }
                let count = {
                    let mut seen = seen.lock().unwrap();
                    let count = seen.entry(path.clone()).or_insert(0);
                    *count += 1;
                    *count
                };
                match routes.get(&path) {
                    Some(route) if count > route.fail_first => {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            route.body.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(&route.body);
                    }
                    Some(_) => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                    None => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
            }
        });
        TestServer { base, hits }
    }

    fn route(body: Vec<u8>) -> Route {
        Route {
            body,
            fail_first: 0,
        }
    }

    #[test]
    fn maps_supported_platforms_and_rejects_unknown() {
        assert_eq!(platform_key("linux", "x86_64"), Some("linux"));
        assert_eq!(platform_key("linux", "x86"), Some("linux-i386"));
        assert_eq!(platform_key("macos", "x86_64"), Some("mac-os"));
        assert_eq!(platform_key("macos", "aarch64"), Some("mac-os-arm64"));
        assert_eq!(platform_key("windows", "x86_64"), Some("windows-x64"));
        assert_eq!(platform_key("windows", "aarch64"), Some("windows-arm64"));
        assert_eq!(platform_key("windows", "x86"), Some("windows-x86"));
        assert_eq!(platform_key("linux", "aarch64"), None);
        assert_eq!(platform_key("freebsd", "x86_64"), None);
    }

    #[test]
    fn builds_runtime_path_layout() {
        let data = Path::new("/tmp/mako-data");
        assert_eq!(runtime_root(data), PathBuf::from("/tmp/mako-data/runtime"));
        let comp = component_dir(data, "java-runtime-delta").unwrap();
        assert_eq!(
            comp,
            PathBuf::from("/tmp/mako-data/runtime/java-runtime-delta")
        );
        assert_eq!(
            java_executable_for_os(&comp, "linux"),
            comp.join("bin/java")
        );
        assert_eq!(
            java_executable_for_os(&comp, "windows"),
            comp.join("bin/java.exe")
        );
        assert_eq!(
            java_executable_for_os(&comp, "macos"),
            comp.join("jre.bundle/Contents/Home/bin/java")
        );
        for bad in ["", ".", "..", "a/b", "a\\b", "bad\0id"] {
            assert!(matches!(
                component_dir(data, bad),
                Err(DownloadError::InvalidMetadata(_))
            ));
        }
    }

    #[test]
    fn picks_runtime_manifest_and_validates_entries() {
        let sha = "A".repeat(40);
        let all = json!({
            "linux": {
                "java-runtime-delta": [{
                    "manifest": {
                        "url": "https://piston-meta.mojang.com/m.json",
                        "sha1": sha,
                        "size": 1234
                    }
                }],
                "empty-list": []
            }
        })
        .to_string()
        .into_bytes();

        let picked = pick_runtime_manifest(&all, "linux", "java-runtime-delta").unwrap();
        assert_eq!(picked.url, "https://piston-meta.mojang.com/m.json");
        assert_eq!(picked.sha1, "a".repeat(40));
        assert_eq!(picked.size, 1234);

        assert!(matches!(
            pick_runtime_manifest(&all, "linux", "empty-list"),
            Err(DownloadError::RuntimeUnavailable { .. })
        ));
        assert!(matches!(
            pick_runtime_manifest(&all, "mac-os", "java-runtime-delta"),
            Err(DownloadError::RuntimeUnavailable { .. })
        ));

        let too_large = json!({
            "linux": {
                "java-runtime-delta": [{
                    "manifest": {
                        "url": "https://piston-meta.mojang.com/m.json",
                        "sha1": "a".repeat(40),
                        "size": MAX_RUNTIME_MANIFEST_BYTES + 1
                    }
                }]
            }
        })
        .to_string()
        .into_bytes();
        assert!(matches!(
            pick_runtime_manifest(&too_large, "linux", "java-runtime-delta"),
            Err(DownloadError::TooLarge { .. })
        ));
    }

    #[test]
    fn parses_runtime_files_and_rejects_unsafe_paths_and_escaping_links() {
        let sha = "b".repeat(40);
        let manifest = json!({
            "files": {
                "bin": { "type": "directory" },
                "bin/java": {
                    "type": "file",
                    "executable": true,
                    "downloads": {
                        "raw": { "url": "https://piston-data.mojang.com/java", "sha1": sha, "size": 100 },
                        "lzma": { "url": "https://piston-data.mojang.com/java.lzma", "sha1": sha, "size": 50 }
                    }
                },
                "lib/server/libjsig.so": {
                    "type": "link",
                    "target": "../libjsig.so"
                },
                "jre.bundle/Contents/MacOS/libjli.dylib": {
                    "type": "link",
                    "target": "../Home/lib/libjli.dylib"
                }
            }
        })
        .to_string()
        .into_bytes();

        let plan = parse_runtime_files(&manifest).unwrap();
        assert_eq!(plan.directories, vec![PathBuf::from("bin")]);
        assert_eq!(plan.files.len(), 1);
        assert!(plan.files[0].executable);
        assert_eq!(plan.total_bytes, 100);
        assert_eq!(plan.links.len(), 2);

        for bad_path in [
            "", "/abs", "a/../b", "a/./b", "a\\b", "a//b", "a\0b", "bin/",
        ] {
            let bad = json!({ "files": { bad_path: { "type": "directory" } } })
                .to_string()
                .into_bytes();
            assert!(
                matches!(
                    parse_runtime_files(&bad),
                    Err(DownloadError::InvalidMetadata(_))
                ),
                "expected failure for path {bad_path:?}"
            );
        }

        for (link_path, bad_target) in [
            ("bin/java", "../../etc/passwd"),
            ("top", "../escape"),
            ("bin/java", "/usr/bin/java"),
            ("bin/java", "C:\\java"),
            ("bin/java", "foo:bar"),
            ("bin/java", "a//b"),
            ("bin/java", ""),
        ] {
            let bad = json!({
                "files": {
                    link_path: { "type": "link", "target": bad_target }
                }
            })
            .to_string()
            .into_bytes();
            assert!(
                matches!(
                    parse_runtime_files(&bad),
                    Err(DownloadError::InvalidMetadata(_))
                ),
                "expected failure for link {link_path} -> {bad_target}"
            );
        }
    }

    #[test]
    fn matches_existing_file_checks_size_sha1_and_type() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bin/java");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let bytes = b"java-binary";
        fs::write(&file, bytes).unwrap();
        let hash = sha1_hex(bytes);
        let cancel = AtomicBool::new(false);

        assert!(matches_existing_file(&file, &hash, bytes.len() as u64, &cancel).unwrap());
        assert!(!matches_existing_file(&file, &hash, bytes.len() as u64 + 1, &cancel).unwrap());
        assert!(
            !matches_existing_file(&file, &"0".repeat(40), bytes.len() as u64, &cancel).unwrap()
        );
        assert!(
            !matches_existing_file(
                &dir.path().join("missing"),
                &hash,
                bytes.len() as u64,
                &cancel
            )
            .unwrap()
        );
        assert!(
            !matches_existing_file(file.parent().unwrap(), &hash, bytes.len() as u64, &cancel)
                .unwrap()
        );

        #[cfg(unix)]
        {
            let link = dir.path().join("bin/java-link");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert!(!matches_existing_file(&link, &hash, bytes.len() as u64, &cancel).unwrap());
        }

        cancel.store(true, Ordering::Release);
        assert!(matches!(
            matches_existing_file(&file, &hash, bytes.len() as u64, &cancel),
            Err(DownloadError::Cancelled)
        ));
    }

    #[test]
    fn installs_reuses_repairs_and_protects_existing_runtime_over_loopback() {
        let Some(platform) = current_platform_key() else {
            return;
        };
        let component = "java-runtime-delta";
        let java_rel = java_executable(Path::new(""))
            .to_string_lossy()
            .replace('\\', "/");
        let java_bytes = b"#!/bin/sh\necho java\n".to_vec();
        let lib_bytes = b"runtime-library-bytes".to_vec();
        let java_sha = sha1_hex(&java_bytes);
        let lib_sha = sha1_hex(&lib_bytes);

        let build_server = |override_java_sha: Option<String>, override_lib_url: Option<String>| {
            let java_bytes = java_bytes.clone();
            let lib_bytes = lib_bytes.clone();
            let java_rel = java_rel.clone();
            let java_sha = override_java_sha.unwrap_or_else(|| java_sha.clone());
            let lib_sha = lib_sha.clone();
            serve(move |base| {
                let lib_url = override_lib_url.unwrap_or_else(|| format!("{base}/files/lib.dat"));
                let mut files = serde_json::Map::new();
                files.insert("lib".into(), json!({ "type": "directory" }));
                files.insert(
                    java_rel,
                    json!({
                        "type": "file",
                        "executable": true,
                        "downloads": {
                            "raw": {
                                "url": format!("{base}/files/java"),
                                "sha1": java_sha,
                                "size": java_bytes.len()
                            }
                        }
                    }),
                );
                files.insert(
                    "lib/libtest.dat".into(),
                    json!({
                        "type": "file",
                        "executable": false,
                        "downloads": {
                            "raw": {
                                "url": lib_url,
                                "sha1": lib_sha,
                                "size": lib_bytes.len()
                            }
                        }
                    }),
                );
                files.insert(
                    "lib/server/libtest.dat".into(),
                    json!({
                        "type": "link",
                        "target": "../libtest.dat"
                    }),
                );
                let comp_manifest = json!({ "files": files }).to_string().into_bytes();
                let all_manifest = json!({
                    platform: {
                        component: [{
                            "manifest": {
                                "url": format!("{base}/runtime-manifest.json"),
                                "sha1": sha1_hex(&comp_manifest),
                                "size": comp_manifest.len()
                            }
                        }]
                    }
                })
                .to_string()
                .into_bytes();
                vec![
                    ("/java-runtime/all.json".into(), route(all_manifest)),
                    ("/runtime-manifest.json".into(), route(comp_manifest)),
                    ("/files/java".into(), route(java_bytes)),
                    ("/files/lib.dat".into(), route(lib_bytes)),
                ]
            })
        };

        let server = build_server(None, None);
        let data_dir = tempfile::tempdir().unwrap();
        assert_eq!(installed_java(data_dir.path(), component), None);
        let downloader = VersionDownloader::new(DownloadEndpoints::local(&server.base)).unwrap();
        let cancel = AtomicBool::new(false);
        let seen = Mutex::new(Vec::new());

        let summary = downloader
            .install_java_runtime(data_dir.path(), "1.21.11", component, &cancel, &|p| {
                seen.lock().unwrap().push(p);
            })
            .unwrap();
        assert_eq!(
            installed_java(data_dir.path(), component).as_deref(),
            Some(summary.java_path.as_path())
        );
        assert_eq!(summary.component, component);
        assert_eq!(summary.files_downloaded, 2);
        assert_eq!(summary.files_reused, 0);
        assert_eq!(
            summary.bytes_downloaded,
            (java_bytes.len() + lib_bytes.len()) as u64
        );
        assert!(summary.java_path.is_file());
        assert_eq!(fs::read(&summary.java_path).unwrap(), java_bytes);
        assert_eq!(
            fs::read(summary.runtime_dir.join("lib/libtest.dat")).unwrap(),
            lib_bytes
        );

        let seen = seen.into_inner().unwrap();
        assert!(seen.iter().any(|p| matches!(
            p,
            Progress::Running {
                phase: DownloadPhase::Java,
                percent: 100,
                ..
            }
        )));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&summary.java_path)
                .unwrap()
                .permissions()
                .mode();
            assert_ne!(mode & 0o111, 0);
            let link_meta =
                fs::symlink_metadata(summary.runtime_dir.join("lib/server/libtest.dat")).unwrap();
            assert!(link_meta.file_type().is_symlink());
            assert_eq!(
                fs::read(summary.runtime_dir.join("lib/server/libtest.dat")).unwrap(),
                lib_bytes
            );
        }

        // Full SHA-1 skip: 0 file route hits
        let java_hits_before = server.hits("/files/java");
        let lib_hits_before = server.hits("/files/lib.dat");
        let reused = downloader
            .install_java_runtime(data_dir.path(), "1.21.11", component, &cancel, &|_| {})
            .unwrap();
        assert_eq!(reused.files_downloaded, 0);
        assert_eq!(reused.files_reused, 2);
        assert_eq!(reused.bytes_downloaded, 0);
        assert_eq!(server.hits("/files/java"), java_hits_before);
        assert_eq!(server.hits("/files/lib.dat"), lib_hits_before);

        // Partial corruption repair: corrupt libtest.dat, keep java intact
        fs::write(summary.runtime_dir.join("lib/libtest.dat"), b"corrupted").unwrap();
        let repaired = downloader
            .install_java_runtime(data_dir.path(), "1.21.11", component, &cancel, &|_| {})
            .unwrap();
        assert_eq!(repaired.files_downloaded, 1);
        assert_eq!(repaired.files_reused, 1);
        assert_eq!(repaired.bytes_downloaded, lib_bytes.len() as u64);
        assert_eq!(server.hits("/files/java"), java_hits_before);
        assert_eq!(server.hits("/files/lib.dat"), lib_hits_before + 1);
        assert_eq!(
            fs::read(summary.runtime_dir.join("lib/libtest.dat")).unwrap(),
            lib_bytes
        );

        // Failed checksum leaves existing runtime intact
        let bad_server = build_server(Some("0".repeat(40)), None);
        let bad_downloader =
            VersionDownloader::new(DownloadEndpoints::local(&bad_server.base)).unwrap();
        let err = bad_downloader
            .install_java_runtime(data_dir.path(), "1.21.11", component, &cancel, &|_| {})
            .unwrap_err();
        assert!(matches!(err, DownloadError::ChecksumMismatch { .. }));
        assert_eq!(fs::read(&summary.java_path).unwrap(), java_bytes);
        assert_eq!(
            fs::read(summary.runtime_dir.join("lib/libtest.dat")).unwrap(),
            lib_bytes
        );
        let leftovers = fs::read_dir(runtime_root(data_dir.path()))
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.contains(".tmp.") || name.contains(".old.")
            })
            .count();
        assert_eq!(leftovers, 0);

        // Untrusted URL rejection before creating directories
        let untrusted_server = build_server(None, Some("https://evil.example/lib.dat".to_string()));
        let untrusted_downloader =
            VersionDownloader::new(DownloadEndpoints::local(&untrusted_server.base)).unwrap();
        let clean_data = tempfile::tempdir().unwrap();
        let err = untrusted_downloader
            .install_java_runtime(clean_data.path(), "1.21.11", component, &cancel, &|_| {})
            .unwrap_err();
        assert!(matches!(err, DownloadError::UntrustedUrl(_)));
        assert!(!runtime_root(clean_data.path()).exists());
        assert_eq!(untrusted_server.hits("/files/java"), 0);
    }
}
