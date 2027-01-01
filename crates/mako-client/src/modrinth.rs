use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use mako_assets::{MAX_PACK_BYTES, ResourcePack, pack_file_name};
use reqwest::Url;
use reqwest::blocking::{Client, Response};
use serde::Deserialize;
use sha2::{Digest, Sha512};

const API: &str = "https://api.modrinth.com/v2";
const USER_AGENT: &str = concat!(
    "makoclient/",
    env!("CARGO_PKG_VERSION"),
    " (resource pack browser)"
);
pub const PAGE_SIZE: usize = 10;
const MAX_JSON_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ICON_BYTES: u64 = 1024 * 1024;
const MAX_TITLE_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 300;
const MAX_NAME_COLLISIONS: u32 = 99;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Relevance,
    Downloads,
    Updated,
}

impl Sort {
    pub fn next(self) -> Self {
        match self {
            Self::Relevance => Self::Downloads,
            Self::Downloads => Self::Updated,
            Self::Updated => Self::Relevance,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Relevance => "Sort: Relevance",
            Self::Downloads => "Sort: Downloads",
            Self::Updated => "Sort: Newest",
        }
    }

    fn index(self) -> &'static str {
        match self {
            Self::Relevance => "relevance",
            Self::Downloads => "downloads",
            Self::Updated => "updated",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Offline,
    Network,
    RateLimited,
    Http(u16),
    BadData,
    BadHash,
    SizeMismatch,
    TooLarge,
    BadUrl,
    NoFile,
    Cancelled,
    Disk,
    InvalidPack,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Offline => f.write_str("Cannot reach Modrinth. Check your internet connection."),
            Self::Network => f.write_str("The connection to Modrinth failed."),
            Self::RateLimited => f.write_str("Modrinth says too many requests. Wait a minute."),
            Self::Http(code) => write!(f, "Modrinth answered with error {code}."),
            Self::BadData => f.write_str("Modrinth sent data the client cannot read."),
            Self::BadHash => f.write_str("The download is damaged (hash does not match)."),
            Self::SizeMismatch => f.write_str("The download has the wrong size."),
            Self::TooLarge => f.write_str("The pack is larger than 2 GB."),
            Self::BadUrl => f.write_str("The pack link is not on Modrinth."),
            Self::NoFile => f.write_str("No ZIP file for this game version."),
            Self::Cancelled => f.write_str("Download cancelled."),
            Self::Disk => f.write_str("Cannot write the pack to the resourcepacks folder."),
            Self::InvalidPack => f.write_str("The file is not a valid resource pack."),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub downloads: String,
    pub license: Option<String>,
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub hits: Vec<Hit>,
    pub offset: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackFile {
    pub url: String,
    pub file_name: String,
    pub sha512: String,
    pub size: u64,
}

#[derive(Deserialize)]
struct RawPage {
    #[serde(default)]
    hits: Vec<RawHit>,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    total_hits: usize,
}

#[derive(Deserialize)]
struct RawHit {
    #[serde(default)]
    project_id: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    icon_url: Option<String>,
}

#[derive(Deserialize)]
struct RawVersion {
    #[serde(default)]
    game_versions: Vec<String>,
    #[serde(default)]
    files: Vec<RawFile>,
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(default)]
    url: String,
    #[serde(default)]
    filename: String,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    hashes: RawHashes,
}

#[derive(Deserialize, Default)]
struct RawHashes {
    #[serde(default)]
    sha512: String,
}

pub fn search_url(query: &str, game_version: &str, sort: Sort, offset: usize) -> Option<Url> {
    let facets = serde_json::json!([
        ["project_type:resourcepack"],
        [format!("versions:{game_version}")]
    ]);
    let mut url = Url::parse(API).ok()?;
    url.path_segments_mut().ok()?.push("search");
    url.query_pairs_mut()
        .append_pair("query", query.trim())
        .append_pair("facets", &facets.to_string())
        .append_pair("index", sort.index())
        .append_pair("limit", &PAGE_SIZE.to_string())
        .append_pair("offset", &offset.to_string());
    Some(url)
}

pub fn versions_url(project_id: &str, game_version: &str) -> Option<Url> {
    if !is_project_id(project_id) {
        return None;
    }
    let mut url = Url::parse(API).ok()?;
    url.path_segments_mut()
        .ok()?
        .extend(["project", project_id, "version"]);
    url.query_pairs_mut().append_pair(
        "game_versions",
        &serde_json::json!([game_version]).to_string(),
    );
    Some(url)
}

pub fn project_page(slug: &str) -> String {
    format!("modrinth.com/resourcepack/{slug}")
}

fn is_project_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn allowed_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|host| host == "modrinth.com" || host.ends_with(".modrinth.com"))
}

fn clean(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if out.chars().count() >= max {
            break;
        }
        match c {
            '\u{a7}' => {
                chars.next();
            }
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.trim().to_string()
}

pub fn compact_count(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..10_000 => format!("{}.{}k", n / 1_000, n % 1_000 / 100),
        10_000..1_000_000 => format!("{}k", n / 1_000),
        1_000_000..10_000_000 => format!("{}.{}M", n / 1_000_000, n % 1_000_000 / 100_000),
        _ => format!("{}M", n / 1_000_000),
    }
}

pub fn parse_search(bytes: &[u8]) -> Result<Page, Failure> {
    let raw: RawPage = serde_json::from_slice(bytes).map_err(|_| Failure::BadData)?;
    let hits = raw
        .hits
        .into_iter()
        .filter(|hit| is_project_id(&hit.project_id) && is_slug(&hit.slug))
        .take(PAGE_SIZE)
        .map(|hit| Hit {
            title: match clean(&hit.title, MAX_TITLE_CHARS) {
                title if title.is_empty() => hit.slug.clone(),
                title => title,
            },
            id: hit.project_id,
            slug: hit.slug,
            author: clean(&hit.author, MAX_TITLE_CHARS),
            description: clean(&hit.description, MAX_DESCRIPTION_CHARS),
            downloads: compact_count(hit.downloads),
            license: hit
                .license
                .map(|license| clean(&license, MAX_TITLE_CHARS))
                .filter(|license| !license.is_empty()),
            icon_url: hit
                .icon_url
                .filter(|url| Url::parse(url).is_ok_and(|url| allowed_url(&url))),
        })
        .collect();
    Ok(Page {
        hits,
        offset: raw.offset,
        total: raw.total_hits,
    })
}

pub fn parse_versions(bytes: &[u8], game_version: &str) -> Result<PackFile, Failure> {
    let versions: Vec<RawVersion> = serde_json::from_slice(bytes).map_err(|_| Failure::BadData)?;
    let mut found = Failure::NoFile;
    for version in versions
        .iter()
        .filter(|v| v.game_versions.iter().any(|g| g == game_version))
    {
        let files = version
            .files
            .iter()
            .filter(|f| f.primary)
            .chain(version.files.iter().filter(|f| !f.primary));
        for file in files {
            match pack_file(file) {
                Ok(file) => return Ok(file),
                Err(error) => found = error,
            }
        }
    }
    Err(found)
}

fn pack_file(file: &RawFile) -> Result<PackFile, Failure> {
    let file_name = pack_file_name(&file.filename).ok_or(Failure::NoFile)?;
    if !Url::parse(&file.url).is_ok_and(|url| allowed_url(&url)) {
        return Err(Failure::BadUrl);
    }
    if file.size == 0 {
        return Err(Failure::BadData);
    }
    if file.size > MAX_PACK_BYTES {
        return Err(Failure::TooLarge);
    }
    let sha512 = file.hashes.sha512.to_ascii_lowercase();
    if sha512.len() != 128 || !sha512.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Failure::BadHash);
    }
    Ok(PackFile {
        url: file.url.clone(),
        file_name,
        sha512,
        size: file.size,
    })
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|&b| [DIGITS[usize::from(b >> 4)], DIGITS[usize::from(b & 15)]])
        .map(char::from)
        .collect()
}

fn client(timeout: Duration) -> Result<Client, Failure> {
    Client::builder()
        .https_only(true)
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 3 || !allowed_url(attempt.url()) {
                attempt.error("redirect rejected")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|_| Failure::Network)
}

fn send(client: &Client, url: Url) -> Result<Response, Failure> {
    let response = client.get(url).send().map_err(|error| {
        if error.is_connect() || error.is_timeout() {
            Failure::Offline
        } else {
            Failure::Network
        }
    })?;
    match response.status().as_u16() {
        429 => Err(Failure::RateLimited),
        200..=299 => Ok(response),
        code => Err(Failure::Http(code)),
    }
}

fn read_capped(response: Response, limit: u64) -> Result<Vec<u8>, Failure> {
    let mut bytes = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::Network)?;
    if bytes.len() as u64 > limit {
        return Err(Failure::TooLarge);
    }
    Ok(bytes)
}

pub fn search(query: &str, game_version: &str, sort: Sort, offset: usize) -> Result<Page, Failure> {
    let client = client(Duration::from_secs(30))?;
    let url = search_url(query, game_version, sort, offset).ok_or(Failure::BadData)?;
    parse_search(&read_capped(send(&client, url)?, MAX_JSON_BYTES)?)
}

/// Fetches the icons of one page over one connection. Each client starts a thread and shakes hands
/// with the server anew, so there is one for all of them.
pub struct Icons(Option<Client>);

impl Icons {
    pub fn new() -> Self {
        Self(client(Duration::from_secs(20)).ok())
    }

    pub fn fetch(&self, url: &str) -> Option<Vec<u8>> {
        let url = Url::parse(url).ok().filter(allowed_url)?;
        read_capped(send(self.0.as_ref()?, url).ok()?, MAX_ICON_BYTES).ok()
    }
}

pub struct Progress {
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn new() -> Self {
        Self {
            total: AtomicU64::new(0),
            done: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
        }
    }
}

pub fn install(
    dir: &Path,
    project_id: &str,
    game_version: &str,
    progress: &Progress,
) -> Result<String, Failure> {
    let versions = versions_url(project_id, game_version).ok_or(Failure::BadData)?;
    let api = client(Duration::from_secs(30))?;
    let file = parse_versions(
        &read_capped(send(&api, versions)?, MAX_JSON_BYTES)?,
        game_version,
    )?;
    if progress.cancel.load(Ordering::Relaxed) {
        return Err(Failure::Cancelled);
    }
    progress.total.store(file.size, Ordering::Relaxed);
    let url = Url::parse(&file.url).map_err(|_| Failure::BadUrl)?;
    let response = send(&client(Duration::from_secs(900))?, url)?;
    if response.content_length().is_some_and(|len| len > file.size) {
        return Err(Failure::SizeMismatch);
    }
    store(response, dir, &file, progress)
}

pub fn store(
    mut reader: impl Read,
    dir: &Path,
    file: &PackFile,
    progress: &Progress,
) -> Result<String, Failure> {
    let file_name = pack_file_name(&file.file_name).ok_or(Failure::NoFile)?;
    let limit = file.size.min(MAX_PACK_BYTES);
    std::fs::create_dir_all(dir).map_err(|_| Failure::Disk)?;
    let mut temp = tempfile::Builder::new()
        .prefix(".mako-download-")
        .suffix(".part")
        .tempfile_in(dir)
        .map_err(|_| Failure::Disk)?;
    let mut hasher = Sha512::new();
    let mut buffer = [0; 32 * 1024];
    let mut total = 0_u64;
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        let count = reader.read(&mut buffer).map_err(|_| Failure::Network)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > limit {
            return Err(if limit == MAX_PACK_BYTES {
                Failure::TooLarge
            } else {
                Failure::SizeMismatch
            });
        }
        hasher.update(&buffer[..count]);
        temp.write_all(&buffer[..count])
            .map_err(|_| Failure::Disk)?;
        progress.done.store(total, Ordering::Relaxed);
    }
    if total != file.size {
        return Err(Failure::SizeMismatch);
    }
    if hex(&hasher.finalize()) != file.sha512 {
        return Err(Failure::BadHash);
    }
    temp.flush().map_err(|_| Failure::Disk)?;
    let (path, name) = persist(temp, dir, &file_name)?;
    if ResourcePack::open(&path).is_err() {
        let _ = std::fs::remove_file(&path);
        return Err(Failure::InvalidPack);
    }
    Ok(name)
}

fn persist(
    temp: tempfile::NamedTempFile,
    dir: &Path,
    name: &str,
) -> Result<(PathBuf, String), Failure> {
    let stem = &name[..name.len() - 4];
    let mut temp = temp;
    for n in 1..=MAX_NAME_COLLISIONS + 1 {
        let candidate = if n == 1 {
            name.to_string()
        } else {
            format!("{stem} ({n}).zip")
        };
        let path = dir.join(&candidate);
        match temp.persist_noclobber(&path) {
            Ok(_) => return Ok((path, candidate)),
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                temp = error.file;
            }
            Err(_) => return Err(Failure::Disk),
        }
    }
    Err(Failure::Disk)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::game_options::GameOptions;
    use crate::pack_menu::{PackEntry, PackMenu};
    use mako_assets::MinecraftDir;
    use mako_client_v774::v774_packs;

    fn sha512_hex(bytes: &[u8]) -> String {
        hex(&Sha512::digest(bytes))
    }

    const SEARCH: &str = r#"{
        "hits": [
            {"project_id": "AANobbMI", "slug": "faithful-32x", "title": "Faith§aful", "author": "Someone",
             "description": "Line one\nline two", "downloads": 1234567, "license": "MIT",
             "icon_url": "https://cdn.modrinth.com/data/AANobbMI/icon.png", "versions": ["1.8.9"]},
            {"project_id": "bad id", "slug": "x", "title": "Skipped"},
            {"project_id": "BBBBBBBB", "slug": "no-icon", "title": "", "author": "Me",
             "downloads": 12, "icon_url": "http://evil.example/icon.png"}
        ],
        "offset": 10, "limit": 10, "total_hits": 42
    }"#;

    fn version_json(file_name: &str, url: &str, hash: &str, size: u64) -> String {
        format!(
            r#"[{{"game_versions": ["1.8.9"], "files": [
                {{"url": "{url}", "filename": "{file_name}", "primary": true, "size": {size},
                  "hashes": {{"sha512": "{hash}", "sha1": "x"}}}}]}}]"#
        )
    }

    fn zip_bytes() -> Vec<u8> {
        use std::io::Write as _;
        let mut out = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut out);
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file("pack.mcmeta", options).unwrap();
            zip.write_all(br#"{"pack":{"pack_format":1,"description":"x"}}"#)
                .unwrap();
            zip.finish().unwrap();
        }
        out.into_inner()
    }

    fn file_for(bytes: &[u8], name: &str) -> PackFile {
        PackFile {
            url: "https://cdn.modrinth.com/data/a/versions/b/pack.zip".into(),
            file_name: name.into(),
            sha512: sha512_hex(bytes),
            size: bytes.len() as u64,
        }
    }

    #[test]
    fn search_url_carries_facets_query_sort_and_offset() {
        let url = search_url("  faithful pack ", "1.8.9", Sort::Downloads, 20).unwrap();
        assert_eq!(url.host_str(), Some("api.modrinth.com"));
        assert_eq!(url.path(), "/v2/search");
        let pairs: Vec<_> = url.query_pairs().into_owned().collect();
        let get = |key: &str| pairs.iter().find(|(k, _)| k == key).unwrap().1.clone();
        assert_eq!(get("query"), "faithful pack");
        assert_eq!(
            get("facets"),
            r#"[["project_type:resourcepack"],["versions:1.8.9"]]"#
        );
        assert_eq!(get("index"), "downloads");
        assert_eq!(get("limit"), "10");
        assert_eq!(get("offset"), "20");
    }

    #[test]
    fn search_url_cannot_be_hijacked_by_the_query() {
        let url = search_url("a&index=x#b", "1.8.9", Sort::Relevance, 0).unwrap();
        let indexes: Vec<_> = url.query_pairs().filter(|(k, _)| k == "index").collect();
        assert_eq!(indexes.len(), 1);
        assert_eq!(indexes[0].1, "relevance");
    }

    #[test]
    fn versions_url_rejects_unsafe_ids() {
        let url = versions_url("AANobbMI", "1.8.9").unwrap();
        assert_eq!(url.path(), "/v2/project/AANobbMI/version");
        assert!(versions_url("../x", "1.8.9").is_none());
        assert!(versions_url("", "1.8.9").is_none());
    }

    #[test]
    fn search_json_is_parsed_and_cleaned() {
        let page = parse_search(SEARCH.as_bytes()).unwrap();
        assert_eq!((page.offset, page.total), (10, 42));
        assert_eq!(page.hits.len(), 2);
        let first = &page.hits[0];
        assert_eq!(first.title, "Faithful");
        assert_eq!(first.description, "Line one line two");
        assert_eq!(first.downloads, "1.2M");
        assert_eq!(first.license.as_deref(), Some("MIT"));
        assert!(first.icon_url.is_some());
        let second = &page.hits[1];
        assert_eq!(second.title, "no-icon");
        assert!(second.license.is_none() && second.icon_url.is_none());
        assert_eq!(
            project_page(&first.slug),
            "modrinth.com/resourcepack/faithful-32x"
        );
    }

    #[test]
    fn broken_json_is_bad_data() {
        assert_eq!(parse_search(b"<html>"), Err(Failure::BadData));
        assert_eq!(parse_versions(b"{}", "1.8.9"), Err(Failure::BadData));
    }

    #[test]
    fn counts_are_compact() {
        let cases = [
            (0, "0"),
            (999, "999"),
            (1_000, "1.0k"),
            (9_950, "9.9k"),
            (10_000, "10k"),
            (999_999, "999k"),
            (1_500_000, "1.5M"),
            (25_000_000, "25M"),
        ];
        for (n, text) in cases {
            assert_eq!(compact_count(n), text);
        }
    }

    #[test]
    fn version_file_is_picked_and_checked() {
        let hash = "a".repeat(128);
        let json = version_json(
            "Pack.zip",
            "https://cdn.modrinth.com/data/a/versions/b/Pack.zip",
            &hash,
            1000,
        );
        let file = parse_versions(json.as_bytes(), "1.8.9").unwrap();
        assert_eq!(file.file_name, "Pack.zip");
        assert_eq!(file.size, 1000);
        assert_eq!(file.sha512, hash);
        assert_eq!(
            parse_versions(json.as_bytes(), "1.21.11"),
            Err(Failure::NoFile)
        );
    }

    #[test]
    fn version_file_with_bad_fields_is_refused() {
        let hash = "a".repeat(128);
        let cdn = "https://cdn.modrinth.com/data/a/Pack.zip";
        let cases = [
            (version_json("Pack.jar", cdn, &hash, 10), Failure::NoFile),
            (
                version_json("Pack.zip", "https://evil.example/Pack.zip", &hash, 10),
                Failure::BadUrl,
            ),
            (
                version_json("Pack.zip", "http://cdn.modrinth.com/Pack.zip", &hash, 10),
                Failure::BadUrl,
            ),
            (version_json("Pack.zip", cdn, "abc", 10), Failure::BadHash),
            (
                version_json("Pack.zip", cdn, &hash, MAX_PACK_BYTES + 1),
                Failure::TooLarge,
            ),
            (version_json("Pack.zip", cdn, &hash, 0), Failure::BadData),
        ];
        for (json, failure) in cases {
            assert_eq!(parse_versions(json.as_bytes(), "1.8.9"), Err(failure));
        }
    }

    #[test]
    fn a_pack_of_several_hundred_megabytes_is_accepted() {
        let hash = "a".repeat(128);
        let cdn = "https://cdn.modrinth.com/data/a/Pack.zip";
        let json = version_json("Pack.zip", cdn, &hash, 900 * 1024 * 1024);
        let file = parse_versions(json.as_bytes(), "1.8.9").unwrap();
        assert_eq!(file.size, 900 * 1024 * 1024);
    }

    #[test]
    fn only_modrinth_https_urls_are_allowed() {
        let ok = |s: &str| allowed_url(&Url::parse(s).unwrap());
        assert!(ok("https://cdn.modrinth.com/a.zip"));
        assert!(ok("https://api.modrinth.com/v2/search"));
        assert!(!ok("https://modrinth.com.evil.example/a.zip"));
        assert!(!ok("https://evilmodrinth.com/a.zip"));
        assert!(!ok("http://cdn.modrinth.com/a.zip"));
        assert!(!ok("https://user@cdn.modrinth.com/a.zip"));
        assert!(!ok("https://cdn.modrinth.com:8443/a.zip"));
    }

    #[test]
    fn sha512_matches_the_known_digest() {
        assert_eq!(
            sha512_hex(b"abc"),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
             2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
    }

    #[test]
    fn verified_download_is_written_under_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = zip_bytes();
        let file = file_for(&bytes, "Good.zip");
        let progress = Progress::new();
        let name = store(Cursor::new(bytes.clone()), dir.path(), &file, &progress).unwrap();
        assert_eq!(name, "Good.zip");
        assert_eq!(std::fs::read(dir.path().join("Good.zip")).unwrap(), bytes);
        assert_eq!(progress.done.load(Ordering::Relaxed), bytes.len() as u64);
        let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn existing_pack_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Good.zip"), b"mine").unwrap();
        let bytes = zip_bytes();
        let file = file_for(&bytes, "Good.zip");
        let name = store(Cursor::new(bytes), dir.path(), &file, &Progress::new()).unwrap();
        assert_eq!(name, "Good (2).zip");
        assert_eq!(std::fs::read(dir.path().join("Good.zip")).unwrap(), b"mine");
    }

    #[test]
    fn wrong_hash_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = zip_bytes();
        let mut file = file_for(&bytes, "Bad.zip");
        file.sha512 = "0".repeat(128);
        let result = store(Cursor::new(bytes), dir.path(), &file, &Progress::new());
        assert_eq!(result, Err(Failure::BadHash));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn wrong_size_is_refused_before_and_after_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = zip_bytes();
        let mut file = file_for(&bytes, "Size.zip");
        file.size += 1;
        let short = store(
            Cursor::new(bytes.clone()),
            dir.path(),
            &file,
            &Progress::new(),
        );
        assert_eq!(short, Err(Failure::SizeMismatch));
        file.size = bytes.len() as u64 - 1;
        let long = store(Cursor::new(bytes), dir.path(), &file, &Progress::new());
        assert_eq!(long, Err(Failure::SizeMismatch));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn cancel_stops_the_download() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = zip_bytes();
        let file = file_for(&bytes, "Stop.zip");
        let progress = Progress::new();
        progress.cancel.store(true, Ordering::Relaxed);
        let result = store(Cursor::new(bytes), dir.path(), &file, &progress);
        assert_eq!(result, Err(Failure::Cancelled));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_name_with_colour_codes_is_listed_and_downloaded_under_a_plain_name() {
        let bytes = zip_bytes();
        for game_version in ["1.8.9", "1.21.11"] {
            let json = version_json(
                "! §bOverflow [32x] edit.zip",
                "https://cdn.modrinth.com/data/a/versions/b/pack.zip",
                &sha512_hex(&bytes),
                bytes.len() as u64,
            )
            .replace("1.8.9", game_version);
            let file = parse_versions(json.as_bytes(), game_version).unwrap();
            assert_eq!(file.file_name, "! Overflow [32x] edit.zip");

            let root = tempfile::tempdir().unwrap();
            let minecraft = MinecraftDir::at(root.path());
            let dir = minecraft.resource_pack_dir();
            let name = store(Cursor::new(bytes.clone()), &dir, &file, &Progress::new()).unwrap();
            assert_eq!(name, file.file_name);

            let installed = minecraft.resource_packs().unwrap();
            let entries = || installed.iter().map(PackEntry::from).collect::<Vec<_>>();
            assert_eq!(installed[0].name, name);

            let mut menu = PackMenu::new(entries(), &[]);
            menu.refresh(entries(), &name);
            assert_eq!(menu.selected(), std::slice::from_ref(&name));

            let mut options = GameOptions::parse("");
            options.resource_packs = menu.selected();
            let saved = GameOptions::parse(&options.to_text());
            assert_eq!(saved.resource_packs, std::slice::from_ref(&name));
            let stack = v774_packs::local_stack(&minecraft, &saved);
            assert_eq!(stack.len(), 1);
            assert_eq!(stack[0].name, name);
        }
    }

    #[test]
    fn a_hostile_name_stays_in_the_folder_and_overwrites_nothing() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("resourcepacks");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("_evil.zip"), b"mine").unwrap();
        let bytes = zip_bytes();
        let file = file_for(&bytes, "..\\evil.zip");
        let name = store(Cursor::new(bytes), &dir, &file, &Progress::new()).unwrap();
        assert_eq!(name, "_evil (2).zip");
        assert_eq!(std::fs::read(dir.join("_evil.zip")).unwrap(), b"mine");
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_that_is_not_a_pack_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = b"this is not a zip".to_vec();
        let file = file_for(&bytes, "Fake.zip");
        let result = store(Cursor::new(bytes), dir.path(), &file, &Progress::new());
        assert_eq!(result, Err(Failure::InvalidPack));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
