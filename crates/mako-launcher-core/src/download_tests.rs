use std::collections::HashMap;
use std::io::{BufRead, BufReader, Cursor, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::*;

const VERSION: &str = "1.8.9";
const INDEX: &str = "1.8";

fn sha1_hex(bytes: &[u8]) -> String {
    hex_lower(&Sha1::digest(bytes))
}

fn jar_bytes() -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "assets/minecraft/textures/blocks/stone.png",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(b"png").unwrap();
    zip.finish().unwrap().into_inner()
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

    fn total_hits(&self) -> usize {
        self.hits.lock().unwrap().values().sum()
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

struct Fixture {
    jar: Vec<u8>,
    obj_a: &'static [u8],
    obj_b: &'static [u8],
    jar_sha: Option<String>,
    index_size_delta: u64,
    extra_objects: Vec<(&'static str, String, usize)>,
    fail_obj_a_first: usize,
}

impl Fixture {
    fn new() -> Self {
        Self {
            jar: jar_bytes(),
            obj_a: b"sound-alpha",
            obj_b: b"sound-beta-data",
            jar_sha: None,
            index_size_delta: 0,
            extra_objects: Vec::new(),
            fail_obj_a_first: 0,
        }
    }

    fn routes(&self, base: &str) -> Vec<(String, Route)> {
        let hash_a = sha1_hex(self.obj_a);
        let hash_b = sha1_hex(self.obj_b);
        let mut objects = serde_json::Map::new();
        objects.insert(
            "minecraft/sounds/a.ogg".into(),
            json!({ "hash": hash_a, "size": self.obj_a.len() }),
        );
        objects.insert(
            "minecraft/sounds/b.ogg".into(),
            json!({ "hash": hash_b, "size": self.obj_b.len() as u64 + self.index_size_delta }),
        );
        objects.insert(
            "minecraft/sounds/a_copy.ogg".into(),
            json!({ "hash": hash_a, "size": self.obj_a.len() }),
        );
        for (name, hash, size) in &self.extra_objects {
            objects.insert((*name).into(), json!({ "hash": hash, "size": size }));
        }
        let index_json = json!({ "objects": objects }).to_string().into_bytes();
        let meta_json = json!({
            "id": VERSION,
            "downloads": {
                "client": {
                    "url": format!("{base}/client.jar"),
                    "sha1": self.jar_sha.clone().unwrap_or_else(|| sha1_hex(&self.jar)),
                    "size": self.jar.len()
                },
                "server": { "url": "https://example.invalid/server.jar", "sha1": "0", "size": 1 }
            },
            "assetIndex": {
                "id": INDEX,
                "url": format!("{base}/indexes/{INDEX}.json"),
                "sha1": sha1_hex(&index_json),
                "size": index_json.len()
            },
            "libraries": []
        })
        .to_string()
        .into_bytes();
        let manifest_json = json!({
            "latest": { "release": "1.21.11" },
            "versions": [
                { "id": "1.21.11", "type": "release", "url": format!("{base}/packages/other.json"), "sha1": "0" },
                {
                    "id": VERSION,
                    "type": "release",
                    "url": format!("{base}/packages/{VERSION}.json"),
                    "sha1": sha1_hex(&meta_json)
                }
            ]
        })
        .to_string()
        .into_bytes();

        vec![
            ("/version_manifest_v2.json".into(), route(manifest_json)),
            (format!("/packages/{VERSION}.json"), route(meta_json)),
            ("/client.jar".into(), route(self.jar.clone())),
            (format!("/indexes/{INDEX}.json"), route(index_json)),
            (
                format!("/objects/{}/{}", &hash_a[..2], hash_a),
                Route {
                    body: self.obj_a.to_vec(),
                    fail_first: self.fail_obj_a_first,
                },
            ),
            (
                format!("/objects/{}/{}", &hash_b[..2], hash_b),
                route(self.obj_b.to_vec()),
            ),
        ]
    }
}

fn downloader(server: &TestServer) -> VersionDownloader {
    VersionDownloader::new(DownloadEndpoints::local(&server.base)).unwrap()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mako-download-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn install(
    downloader: &VersionDownloader,
    dir: &Path,
) -> DownloadResult<(InstallSummary, Vec<Progress>)> {
    let seen = Mutex::new(Vec::new());
    let cancel = AtomicBool::new(false);
    let summary = downloader.install_version(dir, dir, VERSION, &cancel, &|p| {
        seen.lock().unwrap().push(p);
    })?;
    Ok((summary, seen.into_inner().unwrap()))
}

#[test]
fn parses_manifest_and_version_metadata() {
    let manifest: ManifestReply = serde_json::from_str(
        r#"{"latest":{"release":"1.21.11"},"versions":[{"id":"1.8.9","type":"release",
        "url":"https://piston-meta.mojang.com/v1/packages/abc/1.8.9.json",
        "sha1":"0123456789abcdef0123456789abcdef01234567","complianceLevel":0}]}"#,
    )
    .unwrap();
    assert_eq!(manifest.versions[0].id, "1.8.9");
    assert!(manifest.versions[0].sha1.is_some());

    let meta: VersionMeta = serde_json::from_str(
        r#"{"id":"1.8.9","assetIndex":{"id":"1.8","sha1":"aa","size":5,"totalSize":9,
        "url":"https://launchermeta.mojang.com/v1/packages/aa/1.8.json"},
        "downloads":{"client":{"sha1":"bb","size":7,"url":"https://launcher.mojang.com/v1/objects/bb/client.jar"}},
        "libraries":[]}"#,
    )
    .unwrap();
    assert_eq!(meta.asset_index.id, "1.8");
    assert_eq!(meta.downloads.client.size, 7);
    assert!(meta.java_version.is_none());

    let meta_with_java: VersionMeta = serde_json::from_str(
        r#"{"id":"1.21.11","assetIndex":{"id":"29","sha1":"aa","size":5,"totalSize":9,
        "url":"https://launchermeta.mojang.com/v1/packages/aa/29.json"},
        "downloads":{"client":{"sha1":"bb","size":7,"url":"https://launcher.mojang.com/v1/objects/bb/client.jar"}},
        "javaVersion":{"component":"java-runtime-delta","majorVersion":21},
        "libraries":[]}"#,
    )
    .unwrap();
    assert_eq!(
        meta_with_java
            .java_version
            .as_ref()
            .map(|v| v.component.as_str()),
        Some("java-runtime-delta")
    );
}

#[test]
fn downloads_verifies_deduplicates_reuses_and_repairs() {
    let fixture = Fixture::new();
    let server = serve(|base| fixture.routes(base));
    let dir = scratch("full");
    let downloader = downloader(&server);

    assert_eq!(resolve(None, &dir), GameFiles::Missing);
    assert!(!is_version_installed(&dir, VERSION));
    let (summary, seen) = install(&downloader, &dir).unwrap();
    assert_eq!(summary.version_id, VERSION);
    assert_eq!(summary.asset_index_id, INDEX);
    assert!(is_version_installed(&dir, VERSION));
    assert!(summary.jar_downloaded);
    assert_eq!(summary.objects_downloaded, 2);
    assert_eq!(summary.objects_reused, 0);
    assert!(!seen.is_empty());
    assert!(
        seen.iter()
            .any(|p| matches!(p, Progress::Running { percent: 100, .. }))
    );
    assert_eq!(resolve(None, &dir), GameFiles::Own(dir.clone()));

    let mc = MinecraftDir::at(&dir);
    let store = mc.asset_store(INDEX).unwrap();
    assert_eq!(store.read("minecraft/sounds/a.ogg").unwrap(), fixture.obj_a);
    assert_eq!(
        store.read("minecraft/sounds/a_copy.ogg").unwrap(),
        fixture.obj_a
    );
    assert_eq!(store.read("minecraft/sounds/b.ogg").unwrap(), fixture.obj_b);
    assert!(dir.join("versions/1.8.9/1.8.9.json").is_file());

    let hits_before = server.total_hits();
    let (again, _) = install(&downloader, &dir).unwrap();
    assert!(!again.jar_downloaded);
    assert_eq!(again.objects_downloaded, 0);
    assert_eq!(again.objects_reused, 2);
    assert_eq!(again.total_bytes_downloaded, 0);
    assert_eq!(server.total_hits() - hits_before, 1);

    fs::write(&summary.jar_path, b"corrupted").unwrap();
    assert_eq!(resolve(None, &dir), GameFiles::Missing);
    let (repaired, _) = install(&downloader, &dir).unwrap();
    assert!(repaired.jar_downloaded);
    assert_eq!(fs::read(&summary.jar_path).unwrap(), fixture.jar);
    assert_eq!(resolve(None, &dir), GameFiles::Own(dir.clone()));

    let leftovers = fs::read_dir(dir.join("versions/1.8.9"))
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp."))
        .count();
    assert_eq!(leftovers, 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn retries_a_failed_request_once() {
    let mut fixture = Fixture::new();
    fixture.fail_obj_a_first = 1;
    let server = serve(|base| fixture.routes(base));
    let dir = scratch("retry");
    let (summary, _) = install(&downloader(&server), &dir).unwrap();
    assert_eq!(summary.objects_downloaded, 2);
    let hash_a = sha1_hex(fixture.obj_a);
    assert_eq!(
        server.hits(&format!("/objects/{}/{}", &hash_a[..2], hash_a)),
        2
    );

    let mut broken = Fixture::new();
    broken.fail_obj_a_first = 2;
    let server = serve(|base| broken.routes(base));
    let dir2 = scratch("retry-twice");
    let error = install(&downloader(&server), &dir2).unwrap_err();
    assert!(matches!(
        error,
        DownloadError::HttpStatus { status: 500, .. }
    ));
    assert_eq!(resolve(None, &dir2), GameFiles::Missing);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&dir2);
}

#[test]
fn rejects_a_checksum_mismatch_and_keeps_no_file() {
    let mut fixture = Fixture::new();
    fixture.jar_sha = Some("0".repeat(SHA1_HEX_LEN));
    let server = serve(|base| fixture.routes(base));
    let dir = scratch("checksum");
    let error = install(&downloader(&server), &dir).unwrap_err();
    assert!(matches!(error, DownloadError::ChecksumMismatch { .. }));
    assert_eq!(server.hits("/client.jar"), 2);
    assert!(!dir.join("versions/1.8.9/1.8.9.jar").exists());
    assert_eq!(resolve(None, &dir), GameFiles::Missing);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rejects_a_size_that_does_not_match_the_index() {
    let mut fixture = Fixture::new();
    fixture.index_size_delta = 3;
    let server = serve(|base| fixture.routes(base));
    let dir = scratch("size");
    let error = install(&downloader(&server), &dir).unwrap_err();
    assert!(matches!(error, DownloadError::SizeMismatch { .. }));
    assert_eq!(resolve(None, &dir), GameFiles::Missing);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rejects_unsafe_object_hashes_before_any_object_is_fetched() {
    let bad_hashes = [
        "../../etc/passwd".to_string(),
        "ab".repeat(19),
        "g".repeat(40),
        format!("{}/", "a".repeat(39)),
        String::new(),
    ];
    for bad in bad_hashes {
        let index = json!({ "objects": { "minecraft/evil": { "hash": bad, "size": 1 } } })
            .to_string()
            .into_bytes();
        assert!(matches!(
            unique_objects(&index),
            Err(DownloadError::InvalidMetadata(_))
        ));
    }

    let mut fixture = Fixture::new();
    fixture
        .extra_objects
        .push(("minecraft/evil", "../../etc/passwd".into(), 10));
    let server = serve(|base| fixture.routes(base));
    let dir = scratch("evil");
    let error = install(&downloader(&server), &dir).unwrap_err();
    assert!(matches!(error, DownloadError::InvalidMetadata(_)));
    assert!(
        !dir.join("assets/objects").exists()
            || fs::read_dir(dir.join("assets/objects")).unwrap().count() == 0
    );
    let _ = fs::remove_dir_all(&dir);

    let good = json!({ "objects": {
        "a": { "hash": "ABCDEFABCDEFABCDEFABCDEFABCDEFABCDEFABCD", "size": 1 },
        "b": { "hash": "abcdefabcdefabcdefabcdefabcdefabcdefabcd", "size": 1 }
    } })
    .to_string()
    .into_bytes();
    let unique = unique_objects(&good).unwrap();
    assert_eq!(unique.len(), 1);
    assert_eq!(unique[0].0, "abcdefabcdefabcdefabcdefabcdefabcdefabcd");

    let conflicting = json!({ "objects": {
        "a": { "hash": "abcdefabcdefabcdefabcdefabcdefabcdefabcd", "size": 1 },
        "b": { "hash": "abcdefabcdefabcdefabcdefabcdefabcdefabcd", "size": 2 }
    } })
    .to_string()
    .into_bytes();
    assert!(unique_objects(&conflicting).is_err());
}

#[test]
fn refuses_untrusted_urls_bad_versions_and_cancelled_runs() {
    let dir = scratch("guards");
    let downloader = VersionDownloader::new(DownloadEndpoints::default()).unwrap();
    let cancel = AtomicBool::new(false);
    for bad in ["../1.8.9", "", ".", "..", "a/b", "a\\b"] {
        assert!(matches!(
            downloader.install_version(&dir, &dir, bad, &cancel, &|_| {}),
            Err(DownloadError::InvalidVersion(_))
        ));
    }

    cancel.store(true, Ordering::Release);
    assert!(matches!(
        downloader.install_version(&dir, &dir, VERSION, &cancel, &|_| {}),
        Err(DownloadError::Cancelled)
    ));

    for bad in [
        "https://evil.example/a.jar",
        "https://piston-meta.mojang.com.evil.example/a.jar",
        "http://piston-meta.mojang.com/a.jar",
        "http://127.0.0.1:8080/a.jar",
        "file:///etc/passwd",
        "not a url",
    ] {
        assert!(matches!(
            validate_url(bad, false),
            Err(DownloadError::UntrustedUrl(_))
        ));
    }
    assert!(validate_url("https://piston-meta.mojang.com/x.json", false).is_ok());
    assert!(validate_url("https://resources.download.minecraft.net/ab/abc", false).is_ok());
    assert!(validate_url("http://127.0.0.1:8080/x", true).is_ok());
    assert!(validate_url("https://piston-meta.mojang.com/x", true).is_err());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_existing_valid_install_is_preferred_over_downloading() {
    let fixture = Fixture::new();
    let server = serve(|base| fixture.routes(base));
    let own = scratch("prefer-own");
    install(&downloader(&server), &own).unwrap();
    let hits = server.total_hits();

    let vanilla_dir = scratch("prefer-vanilla");
    let vanilla = MinecraftDir::at(&vanilla_dir);
    assert_eq!(resolve(Some(&vanilla), &own), GameFiles::Own(own.clone()));

    let jar = vanilla_dir.join("versions/1.8.9/1.8.9.jar");
    fs::create_dir_all(jar.parent().unwrap()).unwrap();
    fs::write(&jar, fixture.jar.clone()).unwrap();
    assert_eq!(resolve(Some(&vanilla), &own), GameFiles::Own(own.clone()));

    let index = vanilla_dir.join("assets/indexes/1.8.json");
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    fs::write(&index, b"{}").unwrap();
    assert_eq!(resolve(Some(&vanilla), &own), GameFiles::Existing);
    assert_eq!(
        resolve(Some(&vanilla), Path::new("does-not-exist")),
        GameFiles::Existing
    );

    fs::write(&jar, b"not a zip").unwrap();
    assert_eq!(resolve(Some(&vanilla), &own), GameFiles::Own(own.clone()));

    let incomplete = scratch("incomplete");
    fs::create_dir_all(incomplete.join("versions/1.8.9")).unwrap();
    fs::write(incomplete.join("versions/1.8.9/1.8.9.jar"), &fixture.jar).unwrap();
    fs::create_dir_all(incomplete.join("assets/indexes")).unwrap();
    fs::write(incomplete.join("assets/indexes/1.8.json"), b"{}").unwrap();
    assert_eq!(resolve(None, &incomplete), GameFiles::Missing);

    assert_eq!(server.total_hits(), hits);
    for dir in [own, vanilla_dir, incomplete] {
        let _ = fs::remove_dir_all(dir);
    }
}

#[test]
fn percent_stays_within_bounds() {
    let at = |phase, done, total| match running("1.8.9", phase, 0, 0, done, total) {
        Progress::Running { percent, .. } => percent,
        _ => unreachable!(),
    };
    assert_eq!(at(DownloadPhase::Manifest, 0, 0), 0);
    assert!(at(DownloadPhase::ClientJar, 0, 10) < at(DownloadPhase::AssetObjects, 0, 10));
    assert_eq!(at(DownloadPhase::AssetObjects, 0, 100), 6);
    assert_eq!(at(DownloadPhase::AssetObjects, 100, 100), 100);
    assert_eq!(at(DownloadPhase::AssetObjects, 500, 100), 100);
    assert_eq!(at(DownloadPhase::AssetObjects, 0, 0), 100);
    assert_eq!(at(DownloadPhase::Java, 0, 0), 0);
    assert_eq!(at(DownloadPhase::Java, 0, 100), 0);
    assert_eq!(at(DownloadPhase::Java, 50, 100), 50);
    assert_eq!(at(DownloadPhase::Java, 100, 100), 100);
    assert_eq!(at(DownloadPhase::Java, 500, 100), 100);
}

#[test]
fn version_1_21_11_is_ready_only_with_its_reports() {
    let dir = scratch("modern");
    let id = "1.21.11";
    let version = dir.join("versions").join(id);
    fs::create_dir_all(&version).unwrap();
    fs::write(version.join(format!("{id}.jar")), jar_bytes()).unwrap();
    fs::write(
        version.join(format!("{id}.json")),
        br#"{"assetIndex":{"id":"29"}}"#,
    )
    .unwrap();
    let indexes = dir.join("assets").join("indexes");
    fs::create_dir_all(&indexes).unwrap();
    fs::write(indexes.join("29.json"), b"{}").unwrap();

    let existing = MinecraftDir::at(&dir);
    let empty = scratch("modern-empty");
    assert!(!is_version_installed(&dir, id));
    assert_eq!(
        resolve_version(Some(&existing), &empty, id),
        GameFiles::Missing
    );

    let reports = version.join("reports");
    fs::create_dir_all(&reports).unwrap();
    fs::write(reports.join("blocks.json"), b"{}").unwrap();
    assert!(!is_version_installed(&dir, id));
    fs::write(reports.join("items.json"), b"{}").unwrap();
    assert!(is_version_installed(&dir, id));
    assert_eq!(
        resolve_version(Some(&existing), &empty, id),
        GameFiles::Existing
    );
    assert_eq!(resolve_version(None, &dir, id), GameFiles::Own(dir.clone()));
    for dir in [dir, empty] {
        let _ = fs::remove_dir_all(dir);
    }
}
