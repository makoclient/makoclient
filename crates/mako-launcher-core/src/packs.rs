//! The Packs page: resource packs for the chosen Minecraft version from Modrinth's public API. The launcher searches, downloads
//! and removes packs here; the page never talks to Modrinth itself. Downloads come only from Modrinth's CDN, are
//! size-capped and hash-checked, and land in the resource pack folder the game reads. A small manifest in the
//! launcher's own folder remembers which files the launcher wrote, so Remove never touches the player's own packs.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha512};

use crate::download::hex_lower;
use crate::versions;

const API: &str = "https://api.modrinth.com/v2";
const API_HOST: &str = "api.modrinth.com";
const CDN_HOST: &str = "cdn.modrinth.com";
const USER_AGENT: &str = concat!(
    "MakoLauncher/",
    env!("MAKO_RELEASE_VERSION"),
    " (+https://makoclient.com)"
);
pub const PAGE_SIZE: u32 = 20;
const MAX_OFFSET: u32 = 10_000;
const MAX_QUERY_CHARS: usize = 100;
const MAX_TITLE_CHARS: usize = 100;
const MAX_FILE_NAME_CHARS: usize = 120;
pub const MAX_PACK_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_ICON_BYTES: u64 = 512 * 1024;
const MAX_JSON_BYTES: u64 = 4 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const API_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const SORTS: &[&str] = &["relevance", "downloads", "follows", "newest", "updated"];
const OFFLINE: &str = "Modrinth is offline. Packs you installed still work.";
const PART_SUFFIX: &str = ".mako-part";

/// Where the launcher keeps its record of installed packs, and where the game reads packs from.
pub struct Places {
    pub manifest: PathBuf,
    pub pack_dir: PathBuf,
    pub game_version: &'static str,
}

fn manifest_key(id: &str, game_version: &str) -> String {
    if game_version == versions::DEFAULT {
        id.to_string()
    } else {
        format!("{id}@{game_version}")
    }
}

fn key_version(key: &str) -> &str {
    key.split_once('@')
        .map_or(versions::DEFAULT, |(_, version)| version)
}

/// The one way this module reaches the network, so tests can hand in canned answers.
pub trait Net {
    fn get(&self, url: &str, timeout: Duration) -> Result<Box<dyn Read>>;
}

pub struct Http(reqwest::blocking::Client);

impl Http {
    pub fn new() -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                let trusted = attempt.url().scheme() == "https"
                    && matches!(attempt.url().host_str(), Some(API_HOST | CDN_HOST));
                if attempt.previous().len() >= 5 || !trusted {
                    attempt.stop()
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .context("Could not start the download client.")?;
        Ok(Self(client))
    }
}

impl Net for Http {
    fn get(&self, url: &str, timeout: Duration) -> Result<Box<dyn Read>> {
        let response = self
            .0
            .get(url)
            .timeout(timeout)
            .send()
            .context(OFFLINE)?
            .error_for_status()
            .context("Modrinth did not answer as expected. Try again later.")?;
        Ok(Box::new(response))
    }
}

// ---- Modrinth answers ----

#[derive(Deserialize)]
struct SearchAnswer {
    #[serde(default)]
    hits: Vec<Hit>,
    #[serde(default)]
    total_hits: u64,
}

#[derive(Deserialize)]
struct Hit {
    project_id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    icon_url: Option<String>,
    #[serde(default)]
    license: String,
}

#[derive(Deserialize)]
struct Version {
    #[serde(default)]
    version_number: String,
    #[serde(default)]
    date_published: String,
    #[serde(default)]
    files: Vec<VersionFile>,
}

#[derive(Clone, Deserialize)]
struct VersionFile {
    url: String,
    filename: String,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    hashes: Hashes,
}

#[derive(Clone, Default, Deserialize)]
struct Hashes {
    sha512: Option<String>,
    sha1: Option<String>,
}

// ---- What the page gets ----

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Pack {
    pub id: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub downloads: u64,
    pub license_id: String,
    pub license: String,
    pub icon_url: Option<String>,
    pub installed: Option<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    Fresh,
    Unavailable,
}

#[derive(Debug, Serialize)]
pub struct Page {
    pub reach: Reach,
    pub message: Option<String>,
    pub packs: Vec<Pack>,
    pub total: u64,
    pub offset: u32,
    pub limit: u32,
    pub installed: Vec<InstalledPack>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct InstalledPack {
    pub id: String,
    pub title: String,
    pub file: String,
    pub dir: PathBuf,
    pub version: String,
    /// The SPDX id Modrinth gave when the pack was installed, and the same in words.
    #[serde(default)]
    pub license_id: String,
    #[serde(default)]
    pub license: String,
}

impl InstalledPack {
    fn path(&self) -> PathBuf {
        self.dir.join(&self.file)
    }
}

// ---- Manifest ----

#[derive(Default, Deserialize, Serialize)]
pub struct Manifest {
    #[serde(default)]
    packs: BTreeMap<String, InstalledPack>,
}

impl Manifest {
    pub fn load(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(&temp, path).context("Could not save the list of installed packs.")
    }

    pub fn add(&mut self, game_version: &str, pack: InstalledPack) -> Option<InstalledPack> {
        self.packs
            .insert(manifest_key(&pack.id, game_version), pack)
    }

    pub fn remove(&mut self, game_version: &str, id: &str) -> Option<InstalledPack> {
        self.packs.remove(&manifest_key(id, game_version))
    }

    /// Packs whose file is still where the launcher put it. A pack the player deleted by hand drops out.
    pub fn present(&self, game_version: &str) -> Vec<InstalledPack> {
        self.packs
            .iter()
            .filter(|(key, pack)| key_version(key) == game_version && pack.path().is_file())
            .map(|(_, pack)| pack.clone())
            .collect()
    }

    fn owns(&self, path: &Path) -> bool {
        self.packs.values().any(|pack| pack.path() == path)
    }
}

// ---- Pure checks ----

/// Turns an SPDX id from Modrinth into words a player can read.
pub fn license_name(id: &str) -> String {
    let id = id.trim();
    let known = match id {
        "" => "No license given",
        "LicenseRef-All-Rights-Reserved" => "All rights reserved",
        "MIT" => "MIT",
        "Apache-2.0" => "Apache 2.0",
        "BSD-2-Clause" => "BSD 2-Clause",
        "BSD-3-Clause" => "BSD 3-Clause",
        "ISC" => "ISC",
        "Zlib" => "zlib",
        "Unlicense" => "The Unlicense",
        "CC0-1.0" => "CC0 (public domain)",
        "CC-BY-4.0" => "CC BY 4.0",
        "CC-BY-SA-4.0" => "CC BY-SA 4.0",
        "CC-BY-NC-4.0" => "CC BY-NC 4.0",
        "CC-BY-NC-SA-4.0" => "CC BY-NC-SA 4.0",
        "CC-BY-ND-4.0" => "CC BY-ND 4.0",
        "CC-BY-NC-ND-4.0" => "CC BY-NC-ND 4.0",
        "GPL-2.0-only" | "GPL-2.0" => "GPL 2.0",
        "GPL-2.0-or-later" => "GPL 2.0 or later",
        "GPL-3.0-only" | "GPL-3.0" => "GPL 3.0",
        "GPL-3.0-or-later" => "GPL 3.0 or later",
        "LGPL-2.1-only" | "LGPL-2.1" => "LGPL 2.1",
        "LGPL-2.1-or-later" => "LGPL 2.1 or later",
        "LGPL-3.0-only" | "LGPL-3.0" => "LGPL 3.0",
        "LGPL-3.0-or-later" => "LGPL 3.0 or later",
        "AGPL-3.0-only" | "AGPL-3.0" => "AGPL 3.0",
        "AGPL-3.0-or-later" => "AGPL 3.0 or later",
        "MPL-2.0" => "MPL 2.0",
        id if id.starts_with("LicenseRef-") => "Custom license",
        id => return id.chars().take(40).collect(),
    };
    known.to_string()
}

/// True only for `https://cdn.modrinth.com/...` with no user name, password or odd port.
pub fn is_cdn_url(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw) else {
        return false;
    };
    url.scheme() == "https"
        && url.host_str() == Some(CDN_HOST)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

/// Modrinth project ids and slugs: letters, digits, `-` and `_`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// A safe file name from Modrinth's `filename`: no folders, no `..`, nothing Windows refuses, and it ends in `.zip`.
pub fn sanitize_file_name(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    if !lower.ends_with(".zip") {
        return None;
    }
    let stem = &raw[..raw.len() - 4];
    let mut clean: String = stem
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    while clean.contains("..") {
        clean = clean.replace("..", ".");
    }
    let clean = clean.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let mut clean: String = clean.chars().take(MAX_FILE_NAME_CHARS - 4).collect();
    clean = clean.trim_end_matches(['.', ' ']).to_string();
    if clean.is_empty() {
        clean = "pack".to_string();
    }
    let base = clean
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if RESERVED.contains(&base.as_str()) {
        clean.insert(0, '_');
    }
    Some(format!("{clean}.zip"))
}

/// A free name in `dir`: the wanted one, or `name (2).zip` and so on. `ours` may be reused (an update in place).
fn free_name(dir: &Path, wanted: &str, ours: Option<&Path>) -> Result<String> {
    let stem = &wanted[..wanted.len() - 4];
    for n in 1..=100 {
        let name = if n == 1 {
            wanted.to_string()
        } else {
            format!("{stem} ({n}).zip")
        };
        let path = dir.join(&name);
        if !path.exists() || ours == Some(path.as_path()) {
            return Ok(name);
        }
    }
    bail!("Too many packs with the same name in the resource pack folder.")
}

#[derive(Debug, PartialEq, Eq)]
enum Expected {
    Sha512(String),
    Sha1(String),
}

fn expected_hash(hashes: &Hashes) -> Option<Expected> {
    let hex = |raw: &str, len: usize| {
        (raw.len() == len && raw.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| raw.to_ascii_lowercase())
    };
    if let Some(sum) = hashes.sha512.as_deref().and_then(|s| hex(s, 128)) {
        return Some(Expected::Sha512(sum));
    }
    hashes
        .sha1
        .as_deref()
        .and_then(|s| hex(s, 40))
        .map(Expected::Sha1)
}

enum Hasher {
    Sha512(Sha512),
    Sha1(Sha1),
}

impl Hasher {
    fn for_expected(expected: &Expected) -> Self {
        match expected {
            Expected::Sha512(_) => Self::Sha512(Sha512::new()),
            Expected::Sha1(_) => Self::Sha1(Sha1::new()),
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Sha512(h) => h.update(bytes),
            Self::Sha1(h) => h.update(bytes),
        }
    }

    fn matches(self, expected: &Expected) -> bool {
        let (got, want) = match (self, expected) {
            (Self::Sha512(h), Expected::Sha512(want)) => (hex_lower(&h.finalize()), want),
            (Self::Sha1(h), Expected::Sha1(want)) => (hex_lower(&h.finalize()), want),
            _ => return false,
        };
        &got == want
    }
}

/// Copies at most `limit` bytes into `out`, hashing as it goes. More than `limit` is an error.
fn copy_checked(
    mut from: impl Read,
    out: &mut impl Write,
    limit: u64,
    expected: &Expected,
) -> Result<u64> {
    let mut hasher = Hasher::for_expected(expected);
    let mut buffer = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = from
            .read(&mut buffer)
            .context("The download stopped. Try again.")?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > limit {
            bail!("The pack is too big to install.");
        }
        hasher.update(&buffer[..read]);
        out.write_all(&buffer[..read])
            .context("Could not write the pack.")?;
    }
    if !hasher.matches(expected) {
        bail!("The downloaded pack did not match Modrinth's checksum, so it was not kept.");
    }
    Ok(total)
}

fn read_limited(from: impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    from.take(limit + 1)
        .read_to_end(&mut body)
        .context(OFFLINE)?;
    if body.len() as u64 > limit {
        bail!("Modrinth sent more than expected.");
    }
    Ok(body)
}

fn get_json<T: for<'de> Deserialize<'de>>(net: &dyn Net, url: &str) -> Result<T> {
    let body = read_limited(net.get(url, API_TIMEOUT)?, MAX_JSON_BYTES)?;
    serde_json::from_slice(&body).context("Modrinth sent an answer the launcher could not read.")
}

// ---- Search ----

pub fn search_url(game_version: &str, query: &str, sort: &str, offset: u32) -> String {
    let facets = format!(r#"[["project_type:resourcepack"],["versions:{game_version}"]]"#);
    let query: String = query.trim().chars().take(MAX_QUERY_CHARS).collect();
    let sort = if SORTS.contains(&sort) {
        sort
    } else {
        "relevance"
    };
    let offset = offset.min(MAX_OFFSET).to_string();
    let limit = PAGE_SIZE.to_string();
    let mut pairs = url::form_urlencoded::Serializer::new(String::new());
    if !query.is_empty() {
        pairs.append_pair("query", &query);
    }
    pairs
        .append_pair("facets", &facets)
        .append_pair("index", sort)
        .append_pair("limit", &limit)
        .append_pair("offset", &offset);
    format!("{API}/search?{}", pairs.finish())
}

pub fn search(net: &dyn Net, places: &Places, query: &str, sort: &str, offset: u32) -> Page {
    let manifest = Manifest::load(&places.manifest);
    let installed = manifest.present(places.game_version);
    let offset = offset.min(MAX_OFFSET);
    match get_json::<SearchAnswer>(net, &search_url(places.game_version, query, sort, offset)) {
        Ok(answer) => Page {
            reach: Reach::Fresh,
            message: None,
            packs: answer
                .hits
                .into_iter()
                .filter(|hit| valid_id(&hit.project_id))
                .map(|hit| {
                    let file = installed
                        .iter()
                        .find(|pack| pack.id == hit.project_id)
                        .map(|pack| pack.file.clone());
                    Pack {
                        license: license_name(&hit.license),
                        license_id: hit.license,
                        icon_url: hit.icon_url.filter(|url| is_cdn_url(url)),
                        installed: file,
                        id: hit.project_id,
                        title: hit.title,
                        author: hit.author,
                        description: hit.description,
                        downloads: hit.downloads,
                    }
                })
                .collect(),
            total: answer.total_hits,
            offset,
            limit: PAGE_SIZE,
            installed,
        },
        Err(error) => Page {
            reach: Reach::Unavailable,
            message: Some(format!("{error:#}")),
            packs: Vec::new(),
            total: 0,
            offset,
            limit: PAGE_SIZE,
            installed,
        },
    }
}

// ---- Install and remove ----

fn versions_url(game_version: &str, id: &str) -> String {
    let game_versions = format!(r#"["{game_version}"]"#);
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("game_versions", &game_versions)
        .finish();
    format!("{API}/project/{id}/version?{query}")
}

fn pick(versions: Vec<Version>) -> Option<(Version, VersionFile)> {
    let newest = versions
        .into_iter()
        .filter(|v| !v.files.is_empty())
        .max_by(|a, b| a.date_published.cmp(&b.date_published))?;
    let file = newest
        .files
        .iter()
        .find(|f| f.primary)
        .or_else(|| {
            newest
                .files
                .iter()
                .find(|f| f.filename.to_ascii_lowercase().ends_with(".zip"))
        })?
        .clone();
    Some((newest, file))
}

fn download_to(net: &dyn Net, url: &str, part: &Path, expected: &Expected) -> Result<()> {
    let mut out = fs::File::create(part).context("Could not write the pack.")?;
    copy_checked(
        net.get(url, DOWNLOAD_TIMEOUT)?,
        &mut out,
        MAX_PACK_BYTES,
        expected,
    )?;
    out.sync_all().context("Could not write the pack.")
}

pub fn install(
    net: &dyn Net,
    places: &Places,
    id: &str,
    title: &str,
    license_id: &str,
) -> Result<String> {
    if !valid_id(id) {
        bail!("That is not a Modrinth pack.");
    }
    let title: String = title.trim().chars().take(MAX_TITLE_CHARS).collect();
    let title = if title.is_empty() {
        id.to_string()
    } else {
        title
    };
    let license_id: String = license_id.trim().chars().take(64).collect();
    let versions: Vec<Version> = get_json(net, &versions_url(places.game_version, id))?;
    let (version, file) = pick(versions)
        .with_context(|| format!("{title} has no download for {}.", places.game_version))?;
    if !is_cdn_url(&file.url) {
        bail!(
            "{title} is not hosted on Modrinth's own servers, so the launcher will not download it."
        );
    }
    if file.size > MAX_PACK_BYTES {
        bail!("{title} is too big to install (over 256 MB).");
    }
    let expected = expected_hash(&file.hashes).with_context(|| {
        format!("{title} has no checksum on Modrinth, so it was not installed.")
    })?;
    let wanted = sanitize_file_name(&file.filename)
        .with_context(|| format!("{title} is not a .zip pack."))?;

    let dir = &places.pack_dir;
    fs::create_dir_all(dir).context("Could not create the resource pack folder.")?;
    let part = dir.join(format!(".{id}{PART_SUFFIX}"));
    let written = download_to(net, &file.url, &part, &expected);
    if let Err(error) = written {
        let _ = fs::remove_file(&part);
        return Err(error);
    }

    let mut manifest = Manifest::load(&places.manifest);
    let previous = manifest
        .packs
        .get(&manifest_key(id, places.game_version))
        .cloned();
    let ours = previous.as_ref().map(InstalledPack::path);
    let name = match free_name(dir, &wanted, ours.as_deref()) {
        Ok(name) => name,
        Err(error) => {
            let _ = fs::remove_file(&part);
            return Err(error);
        }
    };
    let target = dir.join(&name);
    if let Err(error) = fs::rename(&part, &target) {
        let _ = fs::remove_file(&part);
        return Err(error).context("Could not save the pack.");
    }
    if let Some(old) = previous
        && old.path() != target
        && old.path().is_file()
        && manifest
            .packs
            .values()
            .filter(|pack| pack.path() == old.path())
            .count()
            == 1
    {
        let _ = fs::remove_file(old.path());
    }
    manifest.add(
        places.game_version,
        InstalledPack {
            id: id.to_string(),
            title,
            file: name.clone(),
            dir: dir.clone(),
            version: version.version_number,
            license: license_name(&license_id),
            license_id,
        },
    );
    manifest.save(&places.manifest)?;
    Ok(name)
}

/// Removes a pack this launcher installed. Files it did not write are never touched.
pub fn remove(places: &Places, id: &str) -> Result<()> {
    let mut manifest = Manifest::load(&places.manifest);
    let Some(pack) = manifest.remove(places.game_version, id) else {
        bail!("The launcher did not install that pack, so it will not remove it.");
    };
    let path = pack.path();
    let safe = sanitize_file_name(&pack.file).as_deref() == Some(pack.file.as_str());
    if safe && path.is_file() && !manifest.owns(&path) {
        fs::remove_file(&path).context("Could not remove the pack file.")?;
    }
    manifest.save(&places.manifest)
}

// ---- Icons ----

fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    mako_peakstone::mods::image_mime(bytes)
        .or_else(|| bytes.starts_with(b"GIF8").then_some("image/gif"))
}

pub fn icon(net: &dyn Net, url: &str) -> Option<String> {
    if !is_cdn_url(url) {
        return None;
    }
    let bytes = read_limited(net.get(url, API_TIMEOUT).ok()?, MAX_ICON_BYTES).ok()?;
    let mime = image_mime(&bytes)?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Some(format!("data:{mime};base64,{encoded}"))
}

#[cfg(test)]
#[path = "packs_tests.rs"]
mod tests;
