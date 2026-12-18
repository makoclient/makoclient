//! Art for the version picker, loaded at run time from Mojang's public patch-note feed (the one the official launcher
//! shows patch notes from). Nothing from them is stored in the repository: the launcher downloads a
//! feed and the picture, keeps them in its cache folder and hands the picture to the page as a data URL.

use std::fs;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, SystemTime};

use base64::Engine;
use mako_http::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};

const HOST: &str = "https://launchercontent.mojang.com";
const PATCH_NOTES: &str = "https://launchercontent.mojang.com/v2/javaPatchNotes.json";
const PATCH_NOTES_FILE: &str = "javaPatchNotes.json";
const FEED_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_FEED_BYTES: u64 = 8 * 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
struct Feed {
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(default)]
    version: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    image: Option<Image>,
}

#[derive(Deserialize)]
struct Image {
    url: String,
}

fn json<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Option<T> {
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).ok()
}

/// The Minecraft release whose patch-note art stands for a version line. 1.8 has no entry in the feed, so it borrows
/// the ocean of 1.13 (Update Aquatic), which also fits Mako's own ocean art.
fn release_for(line: &str) -> Option<&str> {
    match line {
        "1.8" => Some("1.13"),
        _ => None,
    }
}

/// The feed's image path for a version line: the named release, or else the newest release of that line.
pub fn image_path(feed: &[u8], line: &str) -> Option<String> {
    let feed: Feed = json(feed)?;
    let releases = feed.entries.iter().filter(|e| e.kind == "release");
    let entry = match release_for(line) {
        Some(version) => releases.into_iter().find(|e| e.version == version),
        None => releases
            .into_iter()
            .find(|e| e.version == line || e.version.starts_with(&format!("{line}."))),
    }?;
    let path = &entry.image.as_ref()?.url;
    safe_path(path).then(|| path.clone())
}

/// Only image files under `/v2/images/`, with plain file-name characters.
fn safe_path(path: &str) -> bool {
    let Some(name) = path.strip_prefix("/v2/images/") else {
        return false;
    };
    !name.is_empty()
        && name.len() <= 200
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && mime(name).is_some()
}

fn mime(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        Some("image/jpeg")
    } else if lower.ends_with(".png") {
        Some("image/png")
    } else if lower.ends_with(".webp") {
        Some("image/webp")
    } else {
        None
    }
}

fn data_url(path: &str, bytes: &[u8]) -> Option<String> {
    let mime = mime(path)?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(format!("data:{mime};base64,{encoded}"))
}

fn cache_name(path: &str) -> String {
    let digest = Sha256::digest(path.as_bytes());
    let hex: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    hex + ".img"
}

fn fetch(client: &Client, url: &str, limit: u64) -> Option<Vec<u8>> {
    let response = client.get(url).send().ok()?.error_for_status().ok()?;
    let mut body = Vec::new();
    response.take(limit + 1).read_to_end(&mut body).ok()?;
    (body.len() as u64 <= limit).then_some(body)
}

fn fresh(path: &Path, max_age: Duration) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < max_age)
}

fn feed(client: &Client, cache: &Path, url: &str, name: &str) -> Option<Vec<u8>> {
    let file = cache.join(name);
    if fresh(&file, FEED_MAX_AGE)
        && let Ok(bytes) = fs::read(&file)
    {
        return Some(bytes);
    }
    match fetch(client, url, MAX_FEED_BYTES) {
        Some(bytes) => {
            let _ = fs::write(&file, &bytes);
            Some(bytes)
        }
        None => fs::read(&file).ok(),
    }
}

/// The picture for a version line as a data URL, or `None` when the feed or the picture cannot be had (the page then
/// keeps Mako's own art).
pub fn load(line: &str, cache: &Path) -> Option<String> {
    fs::create_dir_all(cache).ok()?;
    let client = Client::builder()
        .timeout(TIMEOUT)
        .user_agent(concat!("MakoLauncher/", env!("MAKO_RELEASE_VERSION")))
        .build()
        .ok()?;
    let path =
        feed(&client, cache, PATCH_NOTES, PATCH_NOTES_FILE).and_then(|n| image_path(&n, line))?;
    let file = cache.join(cache_name(&path));
    let bytes = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(_) => {
            let bytes = fetch(&client, &format!("{HOST}{path}"), MAX_IMAGE_BYTES)?;
            let _ = fs::write(&file, &bytes);
            bytes
        }
    };
    data_url(&path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED_SAMPLE: &str = r#"{"version":1,"entries":[
        {"version":"26.3","type":"release","image":{"url":"/v2/images/dappledcamp540x540.jpg"}},
        {"version":"1.21.11-rc3","type":"snapshot","image":{"url":"/v2/images/1.21.11rc3540x540.jpg"}},
        {"version":"1.21.11","type":"release","image":{"url":"/v2/images/1.21.11540x540.jpg"}},
        {"version":"1.21.10","type":"release","image":{"url":"/v2/images/1.21.10540x540.jpg"}},
        {"version":"1.13","type":"release","image":{"url":"/v2/images/2zsEGQgnYgmLEg81GAB0Jgaquatic.jpeg"}},
        {"version":"1.12","type":"release","image":{"url":"https://evil.example/x.jpg"}}
    ]}"#;

    #[test]
    fn picks_the_newest_release_of_a_line() {
        let feed = FEED_SAMPLE.as_bytes();
        assert_eq!(
            image_path(feed, "1.21").as_deref(),
            Some("/v2/images/1.21.11540x540.jpg")
        );
        assert_eq!(
            image_path(feed, "26").as_deref(),
            Some("/v2/images/dappledcamp540x540.jpg")
        );
        assert_eq!(
            image_path(feed, "1.8").as_deref(),
            Some("/v2/images/2zsEGQgnYgmLEg81GAB0Jgaquatic.jpeg")
        );
        assert_eq!(image_path(feed, "1.7"), None);
        assert_eq!(image_path(b"not json", "1.21"), None);
    }

    #[test]
    fn only_plain_image_paths_on_mojangs_host() {
        assert_eq!(image_path(FEED_SAMPLE.as_bytes(), "1.12"), None);
        assert!(safe_path("/v2/images/a_b-c.1.jpg"));
        assert!(!safe_path("/v2/images/../secret.jpg"));
        assert!(!safe_path("/v2/images/a b.jpg"));
        assert!(!safe_path("/v2/images/x.svg"));
        assert!(!safe_path("/v1/images/x.jpg"));
    }

    #[test]
    fn data_urls_and_cache_names() {
        assert_eq!(
            data_url("/v2/images/x.png", b"abc").as_deref(),
            Some("data:image/png;base64,YWJj")
        );
        assert_eq!(cache_name("/v2/images/x.png").len(), 36);
        assert_ne!(
            cache_name("/v2/images/x.png"),
            cache_name("/v2/images/y.png")
        );
    }
}
