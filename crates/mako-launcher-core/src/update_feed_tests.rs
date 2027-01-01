use std::collections::HashMap;
#[cfg(unix)]
use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};
use std::thread;

use base64::Engine as _;
use serde_json::json;

use super::*;

const INSTALLER: &[u8] = b"MZ installer body";
const IMAGE: &[u8] = b"\x7fELF appimage body";

struct Keys {
    pk: minisign::PublicKey,
    sk: minisign::SecretKey,
}

impl Keys {
    fn new() -> Self {
        let pair = minisign::KeyPair::generate_unencrypted_keypair().expect("keypair");
        Self {
            pk: pair.pk,
            sk: pair.sk,
        }
    }

    fn pubkey(&self) -> String {
        let text = self.pk.to_box().expect("public key box").into_string();
        base64::engine::general_purpose::STANDARD.encode(text)
    }

    fn sign_with(&self, data: &[u8], comment: &str) -> String {
        let signature = minisign::sign(
            Some(&self.pk),
            &self.sk,
            Cursor::new(data),
            Some(comment),
            None,
        )
        .expect("signature");
        base64::engine::general_purpose::STANDARD.encode(signature.into_string())
    }

    fn sign(&self, data: &[u8], version: &str) -> String {
        self.sign_with(
            data,
            &format!("timestamp:1\tfile:update\tversion:{version}"),
        )
    }
}

struct Route {
    status: u16,
    body: Vec<u8>,
    length: bool,
}

struct Server {
    addr: SocketAddr,
    routes: Arc<Mutex<HashMap<String, Route>>>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let routes: Arc<Mutex<HashMap<String, Route>>> = Arc::default();
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let (shared_routes, shared_seen) = (routes.clone(), seen.clone());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (routes, seen) = (shared_routes.clone(), shared_seen.clone());
                thread::spawn(move || answer(stream, &routes, &seen));
            }
        });
        Self { addr, routes, seen }
    }

    fn put(&self, path: &str, status: u16, body: &[u8], length: bool) {
        self.routes.lock().expect("routes").insert(
            path.to_string(),
            Route {
                status,
                body: body.to_vec(),
                length,
            },
        );
    }

    fn serve(&self, path: &str, body: &[u8]) {
        self.put(path, 200, body, true);
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().expect("seen").clone()
    }

    fn settings(&self, keys: &Keys) -> Settings {
        let endpoint = format!(
            "http://{}/{{channel}}/latest.json?target={{{{target}}}}&arch={{{{arch}}}}&current_version={{{{current_version}}}}",
            self.addr
        );
        Settings::parse(Some(&endpoint), Some(&keys.pubkey()), true)
            .expect("settings")
            .expect("enabled")
    }
}

fn answer(
    stream: std::net::TcpStream,
    routes: &Mutex<HashMap<String, Route>>,
    seen: &Mutex<Vec<String>>,
) {
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    if reader.read_line(&mut request).unwrap_or(0) == 0 {
        return;
    }
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 2 {
        line.clear();
    }
    let target = request.split_whitespace().nth(1).unwrap_or("/").to_string();
    seen.lock().expect("seen").push(target.clone());
    let path = target.split('?').next().unwrap_or("/");
    let response = {
        let routes = routes.lock().expect("routes");
        match routes.get(path) {
            Some(route) => {
                let mut head = format!("HTTP/1.1 {} X\r\nConnection: close\r\n", route.status);
                if route.length {
                    head.push_str(&format!("Content-Length: {}\r\n", route.body.len()));
                }
                head.push_str("\r\n");
                let mut bytes = head.into_bytes();
                bytes.extend_from_slice(&route.body);
                bytes
            }
            None => {
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            }
        }
    };
    let mut stream = reader.into_inner();
    let _ = stream.write_all(&response);
}

fn windows_target() -> Target {
    Target::new("windows", "x86_64")
}

fn feed(server: &Server, keys: &Keys, current: &str, kind: InstallKind) -> Feed {
    Feed::with_target(&server.settings(keys), current, kind, windows_target()).expect("feed")
}

fn entry(url: &str, signature: &str) -> serde_json::Value {
    json!({
        "url": url,
        "signature": signature,
        "files": { "url": "https://updates.example.test/files.json", "signature": "list" },
    })
}

fn manifest(version: &str, platforms: &[(&str, serde_json::Value)]) -> Vec<u8> {
    let platforms: serde_json::Map<String, serde_json::Value> = platforms
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    serde_json::to_vec(&json!({
        "version": version,
        "notes": "Faster start",
        "pub_date": "2026-12-08T10:00:00Z",
        "platforms": platforms,
    }))
    .expect("manifest")
}

struct Published {
    server: Server,
    keys: Keys,
}

impl Published {
    fn new(version: &str, kind_key: &str, payload: &[u8]) -> Self {
        let server = Server::start();
        let keys = Keys::new();
        server.serve("/file", payload);
        let signature = keys.sign(payload, version);
        let body = manifest(
            version,
            &[(kind_key, entry(&server.url("/file"), &signature))],
        );
        server.serve("/stable/latest.json", &body);
        Self { server, keys }
    }
}

#[test]
fn platform_keys_try_the_installer_key_first() {
    assert_eq!(
        platform_keys(&windows_target(), InstallKind::Nsis),
        ["windows-x86_64-nsis", "windows-x86_64"]
    );
    assert_eq!(
        platform_keys(&Target::new("linux", "x86_64"), InstallKind::AppImage),
        ["linux-x86_64-appimage", "linux-x86_64"]
    );
    assert_eq!(
        platform_keys(&Target::new("linux", "aarch64"), InstallKind::Other),
        ["linux-aarch64"]
    );
    assert_eq!(
        platform_keys(&Target::new("darwin", "aarch64"), InstallKind::App),
        ["darwin-aarch64-app", "darwin-aarch64"]
    );
}

#[test]
fn reads_a_tauri_shaped_manifest_and_asks_with_the_filled_endpoint() {
    let published = Published::new("0.2.0", "windows-x86_64-nsis", INSTALLER);
    let feed = feed(
        &published.server,
        &published.keys,
        "0.1.26",
        InstallKind::Nsis,
    );
    let release = feed
        .check(Channel::Stable)
        .expect("check")
        .expect("an update");
    assert_eq!(release.version, "0.2.0");
    assert_eq!(release.current_version, "0.1.26");
    assert_eq!(release.notes.as_deref(), Some("Faster start"));
    assert_eq!(release.pub_date.as_deref(), Some("2026-12-08T10:00:00Z"));
    assert_eq!(release.platform_key, "windows-x86_64-nsis");
    assert_eq!(release.target, "windows-x86_64");
    assert_eq!(release.download_url.as_str(), published.server.url("/file"));
    assert!(release.raw_json["platforms"]["windows-x86_64-nsis"]["files"].is_object());
    assert_eq!(
        published.server.seen(),
        ["/stable/latest.json?target=windows&arch=x86_64&current_version=0.1.26"]
    );
}

#[test]
fn prefers_the_installer_entry_and_falls_back_to_the_plain_one() {
    let server = Server::start();
    let keys = Keys::new();
    let both = manifest(
        "0.2.0",
        &[
            ("windows-x86_64", entry("http://127.0.0.1:1/plain", "s")),
            ("windows-x86_64-nsis", entry("http://127.0.0.1:1/nsis", "s")),
        ],
    );
    server.serve("/stable/latest.json", &both);
    let release = feed(&server, &keys, "0.1.0", InstallKind::Nsis)
        .check(Channel::Stable)
        .expect("check")
        .expect("update");
    assert_eq!(release.platform_key, "windows-x86_64-nsis");
    let release = feed(&server, &keys, "0.1.0", InstallKind::Other)
        .check(Channel::Stable)
        .expect("check")
        .expect("update");
    assert_eq!(release.platform_key, "windows-x86_64");

    let plain = manifest(
        "0.2.0",
        &[("windows-x86_64", entry("http://127.0.0.1:1/plain", "s"))],
    );
    server.serve("/stable/latest.json", &plain);
    let release = feed(&server, &keys, "0.1.0", InstallKind::Nsis)
        .check(Channel::Stable)
        .expect("check")
        .expect("update");
    assert_eq!(release.platform_key, "windows-x86_64");
}

#[test]
fn reads_the_dynamic_single_platform_format() {
    let server = Server::start();
    let keys = Keys::new();
    let body = serde_json::to_vec(&json!({
        "version": "v0.3.0",
        "url": "http://127.0.0.1:1/file",
        "signature": "sig",
    }))
    .expect("json");
    server.serve("/stable/latest.json", &body);
    let release = feed(&server, &keys, "0.1.0", InstallKind::Nsis)
        .check(Channel::Stable)
        .expect("check")
        .expect("update");
    assert_eq!(release.version, "0.3.0");
    assert_eq!(release.signature, "sig");
}

#[test]
fn equal_and_lower_versions_are_ignored() {
    let server = Server::start();
    let keys = Keys::new();
    let entries = [("windows-x86_64-nsis", entry("http://127.0.0.1:1/f", "s"))];
    for (offered, current, newer) in [
        ("0.2.0", "0.2.0", false),
        ("0.1.9", "0.2.0", false),
        ("0.2.0+abc", "0.2.0", false),
        ("0.2.0-beta.1", "0.2.0", false),
        ("0.10.0", "0.9.0", true),
        ("0.2.1-beta.1", "0.2.0", true),
    ] {
        server.serve("/stable/latest.json", &manifest(offered, &entries));
        let found = feed(&server, &keys, current, InstallKind::Nsis)
            .check(Channel::Stable)
            .expect("check");
        assert_eq!(found.is_some(), newer, "{offered} over {current}");
    }
}

#[test]
fn a_missing_platform_is_an_error_only_for_a_newer_version() {
    let server = Server::start();
    let keys = Keys::new();
    let other = [("linux-x86_64", entry("http://127.0.0.1:1/f", "s"))];
    server.serve("/stable/latest.json", &manifest("0.2.0", &other));
    let error = feed(&server, &keys, "0.1.0", InstallKind::Nsis)
        .check(Channel::Stable)
        .expect_err("no platform");
    assert!(matches!(error, FeedError::NoPlatform(keys) if keys.len() == 2));
    assert!(
        feed(&server, &keys, "0.2.0", InstallKind::Nsis)
            .check(Channel::Stable)
            .expect("check")
            .is_none()
    );
}

#[test]
fn plain_http_downloads_are_refused_unless_the_test_override_is_on() {
    let keys = Keys::new();
    let https = Settings::parse(
        Some("https://updates.example.test/{channel}/latest.json"),
        Some(&keys.pubkey()),
        false,
    )
    .expect("settings")
    .expect("enabled");
    let secure =
        Feed::with_target(&https, "0.1.0", InstallKind::Nsis, windows_target()).expect("feed");
    let offer = |url: &str| {
        let raw: serde_json::Value = serde_json::from_slice(&manifest(
            "0.2.0",
            &[("windows-x86_64-nsis", entry(url, "s"))],
        ))
        .expect("json");
        parse_remote(&raw).map(|remote| (remote, raw))
    };
    let (remote, raw) = offer("http://updates.example.test/setup.exe").expect("remote");
    assert!(matches!(
        secure.release_from(remote, raw),
        Err(FeedError::Insecure)
    ));
    let (remote, raw) = offer("ftp://updates.example.test/setup.exe").expect("remote");
    assert!(matches!(
        secure.release_from(remote, raw),
        Err(FeedError::Insecure)
    ));
    let (remote, raw) = offer("https://updates.example.test/setup.exe").expect("remote");
    assert!(secure.release_from(remote, raw).expect("https").is_some());

    let server = Server::start();
    let local = server.settings(&keys);
    let permissive =
        Feed::with_target(&local, "0.1.0", InstallKind::Nsis, windows_target()).expect("feed");
    let (remote, raw) = offer("http://127.0.0.1:1/setup.exe").expect("remote");
    assert!(
        permissive
            .release_from(remote, raw)
            .expect("http allowed")
            .is_some()
    );
}

#[test]
fn bad_manifests_are_errors() {
    let server = Server::start();
    let keys = Keys::new();
    for body in [
        &b"not json"[..],
        br#"{"version":"x.y","platforms":{}}"#,
        br#"{"version":"1.0.0"}"#,
        br#"{"version":"1.0.0","platforms":{"windows-x86_64":{"url":"u"}}}"#,
    ] {
        server.serve("/stable/latest.json", body);
        let error = feed(&server, &keys, "0.1.0", InstallKind::Nsis)
            .check(Channel::Stable)
            .expect_err("bad manifest");
        assert!(matches!(error, FeedError::Manifest(_)), "{error}");
    }
}

#[test]
fn experimental_falls_back_to_stable_and_no_content_means_no_update() {
    let server = Server::start();
    let keys = Keys::new();
    let entries = [("windows-x86_64-nsis", entry("http://127.0.0.1:1/f", "s"))];
    server.serve("/stable/latest.json", &manifest("0.2.0", &entries));
    let feed = feed(&server, &keys, "0.1.0", InstallKind::Nsis);
    let release = feed
        .check(Channel::Experimental)
        .expect("check")
        .expect("update");
    assert_eq!(release.version, "0.2.0");
    assert_eq!(server.seen().len(), 2);

    server.serve("/experimental/latest.json", &manifest("0.3.0", &entries));
    let release = feed
        .check(Channel::Experimental)
        .expect("check")
        .expect("update");
    assert_eq!(release.version, "0.3.0");
    assert_eq!(server.seen().len(), 3);

    server.put("/experimental/latest.json", 204, b"", true);
    assert!(feed.check(Channel::Experimental).expect("check").is_none());
}

#[test]
fn an_unreachable_server_is_offline_and_missing_manifests_are_not() {
    let keys = Keys::new();
    let server = Server::start();
    let empty = feed(&server, &keys, "0.1.0", InstallKind::Nsis)
        .check(Channel::Stable)
        .expect_err("nothing served");
    assert!(matches!(empty, FeedError::ReleaseNotFound));
    assert!(!empty.is_offline());
    server.put("/stable/latest.json", 503, b"", true);
    let down = feed(&server, &keys, "0.1.0", InstallKind::Nsis)
        .check(Channel::Stable)
        .expect_err("server error");
    assert!(down.is_offline());
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    let endpoint = format!("http://127.0.0.1:{port}/{{channel}}/latest.json");
    let settings = Settings::parse(Some(&endpoint), Some(&keys.pubkey()), true)
        .expect("settings")
        .expect("enabled");
    let feed =
        Feed::with_target(&settings, "0.1.0", InstallKind::Nsis, windows_target()).expect("feed");
    assert!(feed.check(Channel::Stable).expect_err("down").is_offline());
}

#[test]
fn verify_accepts_only_the_signed_bytes_key_and_version() {
    let keys = Keys::new();
    let other = Keys::new();
    let signature = keys.sign(b"payload", "1.2.3");
    let pubkey = keys.pubkey();
    verify(b"payload", &signature, &pubkey, "1.2.3").expect("good");
    verify(b"payload", &signature, &pubkey, "v1.2.3").expect("same version");
    assert!(matches!(
        verify(b"payloaD", &signature, &pubkey, "1.2.3"),
        Err(FeedError::Signature)
    ));
    assert!(matches!(
        verify(b"payload", &signature, &other.pubkey(), "1.2.3"),
        Err(FeedError::Signature)
    ));
    assert!(matches!(
        verify(
            b"payload",
            &other.sign(b"payload", "1.2.3"),
            &pubkey,
            "1.2.3"
        ),
        Err(FeedError::Signature)
    ));
    assert!(matches!(
        verify(b"payload", &signature, &pubkey, "9.9.9"),
        Err(FeedError::SignedVersion)
    ));
    let unversioned = keys.sign_with(b"payload", "timestamp:1\tfile:update");
    assert!(matches!(
        verify(b"payload", &unversioned, &pubkey, "1.2.3"),
        Err(FeedError::SignedVersion)
    ));
    for junk in ["", "!!!", "bm90IGEga2V5"] {
        assert!(matches!(
            verify(b"payload", junk, &pubkey, "1.2.3"),
            Err(FeedError::Signature)
        ));
        assert!(matches!(
            verify(b"payload", &signature, junk, "1.2.3"),
            Err(FeedError::Signature)
        ));
    }
}

#[test]
fn downloads_report_progress_and_verify_the_signature() {
    let published = Published::new("0.2.0", "windows-x86_64-nsis", INSTALLER);
    let feed = feed(
        &published.server,
        &published.keys,
        "0.1.0",
        InstallKind::Nsis,
    );
    let release = feed.check(Channel::Stable).expect("check").expect("update");
    let mut chunks = Vec::new();
    let bytes = feed
        .download(&release, &mut |chunk, total| chunks.push((chunk, total)))
        .expect("download");
    assert_eq!(bytes, INSTALLER);
    assert_eq!(
        chunks.iter().map(|(chunk, _)| chunk).sum::<usize>(),
        INSTALLER.len()
    );
    assert!(
        chunks
            .iter()
            .all(|(_, total)| *total == Some(INSTALLER.len() as u64))
    );
}

#[test]
fn a_bad_signature_or_other_key_discards_the_download() {
    let published = Published::new("0.2.0", "windows-x86_64-nsis", INSTALLER);
    let feed = feed(
        &published.server,
        &published.keys,
        "0.1.0",
        InstallKind::Nsis,
    );
    let mut release = feed.check(Channel::Stable).expect("check").expect("update");

    published.server.serve("/file", b"MZ tampered body!");
    assert!(matches!(
        feed.download(&release, &mut |_, _| {}),
        Err(FeedError::Signature)
    ));

    published.server.serve("/file", INSTALLER);
    release.signature = Keys::new().sign(INSTALLER, "0.2.0");
    assert!(matches!(
        feed.download(&release, &mut |_, _| {}),
        Err(FeedError::Signature)
    ));

    release.signature = published.keys.sign(INSTALLER, "0.1.5");
    assert!(matches!(
        feed.download(&release, &mut |_, _| {}),
        Err(FeedError::SignedVersion)
    ));

    release.signature = "garbage".into();
    assert!(matches!(
        feed.download(&release, &mut |_, _| {}),
        Err(FeedError::Signature)
    ));
}

#[test]
fn an_oversized_download_is_refused_with_and_without_a_length() {
    let published = Published::new("0.2.0", "windows-x86_64-nsis", INSTALLER);
    let limited = feed(
        &published.server,
        &published.keys,
        "0.1.0",
        InstallKind::Nsis,
    )
    .with_download_limit(8);
    let release = limited
        .check(Channel::Stable)
        .expect("check")
        .expect("update");
    let mut seen = 0usize;
    assert!(matches!(
        limited.download(&release, &mut |chunk, _| seen += chunk),
        Err(FeedError::TooLarge(8))
    ));
    assert_eq!(seen, 0);

    published.server.put("/file", 200, INSTALLER, false);
    assert!(matches!(
        limited.download(&release, &mut |_, _| {}),
        Err(FeedError::TooLarge(8))
    ));
    assert_eq!(MAX_DOWNLOAD_BYTES, 512 * 1024 * 1024);
}

#[test]
fn a_signed_file_of_the_wrong_kind_is_refused() {
    let published = Published::new("0.2.0", "windows-x86_64-nsis", IMAGE);
    let feed = feed(
        &published.server,
        &published.keys,
        "0.1.0",
        InstallKind::Nsis,
    );
    let release = feed.check(Channel::Stable).expect("check").expect("update");
    assert!(matches!(
        feed.download(&release, &mut |_, _| {}),
        Err(FeedError::Format)
    ));
    assert!(check_payload(InstallKind::AppImage, IMAGE).is_ok());
    assert!(check_payload(InstallKind::Nsis, INSTALLER).is_ok());
    assert!(check_payload(InstallKind::App, b"\x1f\x8b\x08 app").is_ok());
    assert!(matches!(
        check_payload(InstallKind::App, IMAGE),
        Err(FeedError::Format)
    ));
    assert!(matches!(
        check_payload(InstallKind::Other, INSTALLER),
        Err(FeedError::Unsupported)
    ));
    assert!(matches!(
        install(InstallKind::Other, "0.2.0", INSTALLER),
        Err(FeedError::Unsupported)
    ));
    assert!(matches!(
        install(InstallKind::Nsis, "0.2.0", IMAGE),
        Err(FeedError::Format)
    ));
}

#[test]
fn an_installer_that_windows_blocks_is_named_as_such() {
    let blocked = installer_start_error(std::io::Error::from_raw_os_error(4551));
    assert_eq!(blocked.friendly(), update::BLOCKED_BY_WINDOWS);
    let other = installer_start_error(std::io::Error::from_raw_os_error(2));
    assert!(matches!(other, FeedError::Io(_)));
}

#[test]
fn nsis_arguments_match_the_passive_restart_form_of_the_plugin() {
    assert_eq!(nsis_arguments(&[], None), "/P /UPDATE /R /ARGS");
    let folder = Path::new(r"C:\Games\Mako Launcher");
    assert_eq!(
        nsis_arguments(&["--flag".to_string()], Some(folder)),
        r"/P /UPDATE /R /ARGS --flag /D=C:\Games\Mako Launcher"
    );
    let args = [
        "--flag".to_string(),
        r"C:\Program Files\x y".into(),
        "a/b".into(),
        String::new(),
        r"C:\My Dir\".into(),
        r#"say "hi""#.into(),
    ];
    assert_eq!(
        nsis_arguments(&args, None),
        [
            "/P /UPDATE /R /ARGS --flag",
            r#""C:\Program Files\x y""#,
            r#""a/b""#,
            r#""""#,
            r#""C:\My Dir\\""#,
            r#""say \"hi\"""#,
        ]
        .join(" ")
    );
}

#[test]
fn replacing_a_file_swaps_the_content_and_leaves_no_staging_file() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("Mako.AppImage");
    fs::write(&target, b"old").expect("write");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&target, fs::Permissions::from_mode(0o750)).expect("mode");
    }
    #[cfg(unix)]
    let mut old_handle = File::open(&target).expect("open");
    replace_file(&target, b"new content").expect("replace");
    assert_eq!(fs::read(&target).expect("read"), b"new content");
    let names: Vec<_> = fs::read_dir(dir.path())
        .expect("list")
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(names, ["Mako.AppImage"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&target).expect("meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o750);
        let mut still_old = String::new();
        old_handle.read_to_string(&mut still_old).expect("old");
        assert_eq!(still_old, "old");
    }
}

#[test]
fn replacing_a_missing_file_fails_and_creates_nothing() {
    let dir = tempfile::tempdir().expect("dir");
    assert!(replace_file(&dir.path().join("none.AppImage"), b"new").is_err());
    assert!(replace_file(dir.path(), b"new").is_err());
    assert_eq!(fs::read_dir(dir.path()).expect("list").count(), 0);
}

#[cfg(unix)]
#[test]
fn replacing_through_a_link_updates_the_real_file_and_keeps_the_link() {
    let dir = tempfile::tempdir().expect("dir");
    let real = dir.path().join("real.AppImage");
    let link = dir.path().join("link.AppImage");
    fs::write(&real, b"old").expect("write");
    std::os::unix::fs::symlink(&real, &link).expect("link");
    replace_file(&link, b"new").expect("replace");
    assert_eq!(fs::read(&real).expect("read"), b"new");
    assert!(fs::symlink_metadata(&link).expect("meta").is_symlink());
}

#[test]
fn a_waiting_download_is_read_back_and_verified_again() {
    let dir = tempfile::tempdir().expect("dir");
    let waiting = Waiting::new(Some(dir.path().to_path_buf()), INSTALLER.to_vec());
    assert!(matches!(waiting, Waiting::File(_)));
    assert_eq!(waiting.read().expect("read"), INSTALLER);
    let missing = Waiting::new(Some(dir.path().join("gone")), INSTALLER.to_vec());
    assert!(matches!(missing, Waiting::Memory(_)));
    assert_eq!(missing.read().expect("read"), INSTALLER);

    let keys = Keys::new();
    let changed = FullUpdate {
        kind: InstallKind::Nsis,
        version: "0.2.0".into(),
        signature: keys.sign(INSTALLER, "0.2.0"),
        pubkey: keys.pubkey(),
        download: Waiting::new(Some(dir.path().to_path_buf()), b"MZ other".to_vec()),
    };
    assert!(matches!(changed.run(), Err(FeedError::Signature)));
}

#[test]
fn a_missing_feed_means_no_update_on_macos_and_a_failure_elsewhere() {
    let keys = Keys::new();
    let server = Server::start();
    let updates = updates_for(&server, &keys, true);
    run_check(&updates, InstallKind::Other, Channel::Stable, true, true);
    let phase = updates.view().phase;
    if cfg!(target_os = "macos") {
        assert_eq!(phase, Phase::UpToDate);
    } else {
        assert!(matches!(phase, Phase::Failed { .. }));
    }
}

fn updates_for(server: &Server, keys: &Keys, can_install: bool) -> Arc<Updates> {
    let updates = Updates::new(Some(server.settings(keys)), can_install, "0.1.0".into());
    assert!(updates.begin_check());
    Arc::new(updates)
}

fn host_manifest(published: &Published, version: &str, payload: &[u8]) {
    let host = Target::current().expect("host target");
    let key = format!("{}-nsis", host.name());
    let signature = published.keys.sign(payload, version);
    let body = manifest(
        version,
        &[(
            key.as_str(),
            json!({ "url": published.server.url("/file"), "signature": signature }),
        )],
    );
    published.server.serve("/stable/latest.json", &body);
    published.server.serve("/file", payload);
}

#[test]
fn run_check_stages_a_verified_full_update() {
    let published = Published::new("0.2.0", "none", INSTALLER);
    host_manifest(&published, "0.2.0", INSTALLER);
    let dir = tempfile::tempdir().expect("dir");
    let updates = Arc::new(
        Updates::new(
            Some(published.server.settings(&published.keys)),
            true,
            "0.1.0".to_string(),
        )
        .with_delta_dir(Some(dir.path().to_path_buf())),
    );
    assert!(updates.begin_check());
    run_check(&updates, InstallKind::Nsis, Channel::Stable, true, false);
    assert_eq!(
        updates.view().phase,
        Phase::Ready {
            version: "0.2.0".into()
        }
    );
    assert!(
        published
            .server
            .seen()
            .iter()
            .any(|target| target == "/file")
    );
    assert!(updates.begin_install(true).is_err());
}

#[cfg(not(windows))]
#[test]
fn an_update_that_cannot_be_installed_is_downloaded_again_only_on_request() {
    let published = Published::new("0.2.0", "none", INSTALLER);
    host_manifest(&published, "0.2.0", INSTALLER);
    let updates = updates_for(&published.server, &published.keys, true);
    let check = |updates: &Arc<Updates>, manual| {
        run_check(updates, InstallKind::Nsis, Channel::Stable, true, manual);
        let seen = published.server.seen();
        let downloads = seen.iter().filter(|path| *path == "/file").count();
        (updates.view().phase, downloads)
    };
    let version = || "0.2.0".to_string();
    let ready = Phase::Ready { version: version() };
    let available = Phase::Available { version: version() };
    assert_eq!(check(&updates, false), (ready.clone(), 1));

    let dir = tempfile::tempdir().expect("dir");
    let marker = dir.path().join("update-target");
    let staged = updates.begin_install(false).expect("staged");
    // A Windows installer does not run here.
    assert_eq!(updates.finish_install(staged, &marker, &marker), None);
    assert!(updates.failed() && !marker.exists());

    assert!(updates.begin_check());
    assert_eq!(check(&updates, false), (available.clone(), 1));
    assert!(updates.begin_check());
    assert_eq!(check(&updates, true), (ready, 2));
    let other_channel = Arc::new(updates.for_channel_change());
    assert!(other_channel.begin_check());
    assert_eq!(check(&other_channel, false), (available, 2));
}

#[test]
fn run_check_reports_each_outcome_in_the_state_machine() {
    let published = Published::new("0.2.0", "none", INSTALLER);
    host_manifest(&published, "0.2.0", INSTALLER);

    let updates = updates_for(&published.server, &published.keys, true);
    run_check(&updates, InstallKind::Nsis, Channel::Stable, false, false);
    assert_eq!(
        updates.view().phase,
        Phase::Available {
            version: "0.2.0".into()
        }
    );
    assert!(
        !published.server.seen().iter().any(|path| path == "/file"),
        "no download while automatic updates are off"
    );

    let updates = updates_for(&published.server, &published.keys, false);
    run_check(&updates, InstallKind::Nsis, Channel::Stable, true, true);
    assert_eq!(
        updates.view().phase,
        Phase::Available {
            version: "0.2.0".into()
        }
    );

    let updates = updates_for(&published.server, &published.keys, true);
    run_check(&updates, InstallKind::Nsis, Channel::Stable, true, true);
    assert_eq!(
        updates.view().phase,
        Phase::Ready {
            version: "0.2.0".into()
        }
    );

    host_manifest(&published, "0.1.0", INSTALLER);
    let updates = updates_for(&published.server, &published.keys, true);
    run_check(&updates, InstallKind::Nsis, Channel::Stable, true, true);
    assert_eq!(updates.view().phase, Phase::UpToDate);

    host_manifest(&published, "0.2.0", INSTALLER);
    let other = Keys::new();
    let host = Target::current().expect("host target");
    let forged = manifest(
        "0.2.0",
        &[(
            format!("{}-nsis", host.name()).as_str(),
            entry(
                &published.server.url("/file"),
                &other.sign(INSTALLER, "0.2.0"),
            ),
        )],
    );
    published.server.serve("/stable/latest.json", &forged);
    let updates = updates_for(&published.server, &published.keys, true);
    run_check(&updates, InstallKind::Nsis, Channel::Stable, true, true);
    assert!(matches!(
        updates.view().phase,
        Phase::Failed { message } if message.contains("signature check")
    ));

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    let endpoint = format!("http://127.0.0.1:{port}/{{channel}}/latest.json");
    let settings =
        Settings::parse(Some(&endpoint), Some(&published.keys.pubkey()), true).expect("settings");
    let updates = Arc::new(Updates::new(settings, true, "0.1.0".into()));
    assert!(updates.begin_check());
    run_check(&updates, InstallKind::Nsis, Channel::Stable, true, true);
    assert_eq!(updates.view().phase, Phase::Offline);
}
