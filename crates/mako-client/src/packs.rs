use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use mako_assets::ResourcePack;
use mako_http::Url;
use sha1::{Digest, Sha1};

use crate::pack_cache::PackCache;

const MAX_DOWNLOAD: u64 = 50 * 1024 * 1024;
pub const CACHE_LIMIT: u64 = 512 * 1024 * 1024;
pub const MAX_PENDING: usize = 16;
const CACHE_FOLDER: &str = "server-resource-packs";

pub fn cache_folder(client_cache: &Path) -> PathBuf {
    client_cache.join(CACHE_FOLDER)
}

fn http_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
}

fn checked_hash(hash: &str) -> Option<String> {
    (hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
}

pub(crate) fn valid_hash(bytes: &[u8], hash: &str) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    Sha1::digest(bytes)
        .iter()
        .flat_map(|&byte| [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]])
        .eq(hash.bytes())
}

pub fn download(
    address: &str,
    hash: &str,
    cache: Option<&Path>,
    cancelled: &AtomicBool,
) -> Result<ResourcePack> {
    let url = Url::parse(address)
        .ok()
        .filter(http_url)
        .context("invalid resource pack URL")?;
    let hash = checked_hash(hash);
    let cached = cache
        .zip(hash.as_deref())
        .map(|(dir, hash)| (PackCache::new(dir, CACHE_LIMIT, MAX_DOWNLOAD), hash));
    if let Some((cache, hash)) = &cached
        && let Some(bytes) = cache.load(hash)
    {
        return ResourcePack::from_zip("Server Resource Pack".into(), bytes)
            .context("cannot open cached resource pack");
    }
    let client = mako_http::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(900))
        .redirect(mako_http::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || !http_url(attempt.url()) {
                attempt.error("resource pack redirect rejected")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|_| anyhow::anyhow!("cannot start resource pack download"))?;
    let mut response = client
        .get(url)
        .send()
        .and_then(mako_http::Response::error_for_status)
        .map_err(|_| anyhow::anyhow!("resource pack HTTP request failed"))?;
    ensure!(
        response
            .content_length()
            .is_none_or(|len| len <= MAX_DOWNLOAD),
        "resource pack exceeds the 50 MiB download limit"
    );
    let mut bytes = Vec::new();
    let mut buffer = [0; 32 * 1024];
    loop {
        ensure!(
            !cancelled.load(Ordering::Relaxed),
            "resource pack download cancelled"
        );
        let count = response
            .read(&mut buffer)
            .map_err(|_| anyhow::anyhow!("resource pack download was interrupted"))?;
        if count == 0 {
            break;
        }
        ensure!(
            (bytes.len() + count) as u64 <= MAX_DOWNLOAD,
            "resource pack exceeds the 50 MiB download limit"
        );
        bytes.extend_from_slice(&buffer[..count]);
    }
    ensure!(
        hash.as_ref().is_none_or(|hash| valid_hash(&bytes, hash)),
        "resource pack SHA-1 does not match"
    );
    if let Some((cache, hash)) = &cached
        && let Err(error) = cache.store(hash, &bytes)
    {
        log::warn!("cannot cache resource pack: {error:#}");
    }
    let pack = ResourcePack::from_zip("Server Resource Pack".into(), bytes)
        .context("cannot open downloaded resource pack")?;
    Ok(pack)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    Remote,
    Level(PathBuf),
    Invalid,
}

pub fn source(address: &str, saves: Option<&Path>) -> Source {
    const PREFIX: &str = "level://";
    if address
        .get(..PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(PREFIX))
    {
        let (Some(saves), true) = (saves, !address.contains("..")) else {
            return Source::Invalid;
        };
        if !address.ends_with("/resources.zip") {
            return Source::Invalid;
        }
        let Some(relative) = percent_decode(&address[PREFIX.len()..]) else {
            return Source::Invalid;
        };
        let safe = !relative.is_empty()
            && relative.split('/').all(|part| {
                !part.is_empty() && part != "." && part != ".." && !part.contains(['\\', ':', '\0'])
            });
        return if safe {
            Source::Level(saves.join(relative))
        } else {
            Source::Invalid
        };
    }
    match Url::parse(address) {
        Ok(url) if http_url(&url) => Source::Remote,
        _ => Source::Invalid,
    }
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = text.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

pub fn load_level(path: &Path) -> Result<ResourcePack> {
    let file = std::fs::File::open(path).context("cannot open the world resource pack")?;
    let mut bytes = Vec::new();
    file.take(MAX_DOWNLOAD + 1)
        .read_to_end(&mut bytes)
        .context("cannot read the world resource pack")?;
    ensure!(
        bytes.len() as u64 <= MAX_DOWNLOAD,
        "world resource pack exceeds the 50 MiB limit"
    );
    ResourcePack::from_zip("Server Resource Pack".into(), bytes)
        .context("cannot open the world resource pack")
}

pub fn open_folder(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    let executable = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = Command::new(executable)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_http_and_https_without_credentials_are_allowed() {
        for (address, allowed) in [
            ("https://example.com/r.zip?signature=opaque", true),
            ("http://127.0.0.1:8080/r.zip", true),
            ("https://name:password@example.com/r.zip", false),
            ("file:///r.zip", false),
            ("level://world/resources.zip", false),
        ] {
            assert_eq!(
                Url::parse(address).ok().is_some_and(|url| http_url(&url)),
                allowed
            );
        }
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn downloads_and_caches_a_pack_only_after_the_hash_matches() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let bytes = include_bytes!("../tests/fixtures/resource-pack.zip");
        let digest = Sha1::digest(bytes);
        let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = format!("http://{}/pack.zip", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&mut stream);
                loop {
                    let mut line = String::new();
                    let count = reader.read_line(&mut line).unwrap();
                    if count == 0 || line == "\r\n" {
                        break;
                    }
                }
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                )
                .unwrap();
                stream.write_all(bytes).unwrap();
            }
        });
        let cache = tempfile::tempdir().unwrap();
        let cancelled = AtomicBool::new(false);
        let wrong = "0".repeat(40);
        assert!(download(&address, &wrong, Some(cache.path()), &cancelled).is_err());
        assert!(!cache.path().join(&wrong).exists());
        let pack = download(&address, &hash, Some(cache.path()), &cancelled).unwrap();
        assert_eq!(pack.description, "Resource pack download test");
        worker.join().unwrap();
        let other_server = "http://127.0.0.1:9/other-name.zip";
        assert!(download(other_server, &hash, Some(cache.path()), &cancelled).is_ok());
        assert!(download(other_server, &hash, None, &cancelled).is_err());
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn corrupt_cached_pack_is_downloaded_again() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let bytes = include_bytes!("../tests/fixtures/resource-pack.zip");
        let digest = Sha1::digest(bytes);
        let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = format!("http://{}/pack.zip", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&mut stream);
            loop {
                let mut line = String::new();
                let count = reader.read_line(&mut line).unwrap();
                if count == 0 || line == "\r\n" {
                    break;
                }
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            stream.write_all(bytes).unwrap();
        });
        let cache = tempfile::tempdir().unwrap();
        std::fs::write(cache.path().join(&hash), &bytes[..bytes.len() / 2]).unwrap();
        let cancelled = AtomicBool::new(false);
        let pack = download(&address, &hash, Some(cache.path()), &cancelled).unwrap();
        assert_eq!(pack.description, "Resource pack download test");
        worker.join().unwrap();
        assert_eq!(std::fs::read(cache.path().join(&hash)).unwrap(), bytes);
    }

    #[test]
    fn level_urls_stay_inside_the_saves_folder() {
        let saves = Path::new("saves");
        assert_eq!(
            source("level://My%20World/resources.zip", Some(saves)),
            Source::Level(saves.join("My World/resources.zip"))
        );
        for bad in [
            "level://../x/resources.zip",
            "level://%2e%2e/resources.zip",
            "level://world/other.zip",
            "level:///resources.zip",
            "level://a%5Cb/resources.zip",
            "level://c%3A/resources.zip",
            "level://bad%zz/resources.zip",
        ] {
            assert_eq!(source(bad, Some(saves)), Source::Invalid, "{bad}");
        }
        assert_eq!(source("level://world/resources.zip", None), Source::Invalid);
        assert_eq!(source("https://example.com/r.zip", None), Source::Remote);
        assert_eq!(source("ftp://example.com/r.zip", None), Source::Invalid);
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn level_pack_loads_from_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("resources.zip");
        std::fs::write(&path, include_bytes!("../tests/fixtures/resource-pack.zip")).unwrap();
        assert_eq!(
            load_level(&path).unwrap().description,
            "Resource pack download test"
        );
        assert!(load_level(&dir.path().join("missing.zip")).is_err());
    }

    #[test]
    fn the_pack_cache_stays_inside_the_client_cache() {
        let client = Path::new("cache").join("mako-client");
        assert_eq!(cache_folder(&client), client.join("server-resource-packs"));
    }

    #[test]
    fn cache_keys_require_a_full_hex_digest() {
        let sha = "da39a3ee5e6b4b0d3255bfef95601890afd80709";
        assert_eq!(checked_hash(&sha.to_uppercase()).as_deref(), Some(sha));
        assert!(valid_hash(&[], sha));
        assert!(!valid_hash(b"other", sha));
        assert_eq!(checked_hash("../anything"), None);
        assert_eq!(checked_hash(""), None);
    }
}
