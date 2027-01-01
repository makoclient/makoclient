use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;

use super::*;

/// Canned answers by URL; anything else is "offline". Records every URL asked for.
#[derive(Default)]
struct FakeNet {
    answers: HashMap<String, Vec<u8>>,
    asked: RefCell<Vec<String>>,
}

impl FakeNet {
    fn with(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self {
        self.answers.insert(url.to_string(), body.into());
        self
    }
}

impl Net for FakeNet {
    fn get(&self, url: &str, _timeout: Option<Duration>) -> Result<Box<dyn Read>> {
        self.asked.borrow_mut().push(url.to_string());
        match self.answers.get(url) {
            Some(body) => Ok(Box::new(Cursor::new(body.clone()))),
            None => bail!(OFFLINE),
        }
    }
}

fn places(temp: &tempfile::TempDir) -> Places {
    Places {
        manifest: temp.path().join("launcher").join("modrinth-packs.json"),
        pack_dir: temp.path().join("minecraft").join("resourcepacks"),
        game_version: "1.8.9",
    }
}

const PACK_ID: &str = "AbCd1234";
const FILE_URL: &str = "https://cdn.modrinth.com/data/AbCd1234/versions/v2/Cool%20Pack.zip";
const PACK_BYTES: &[u8] = b"PK\x03\x04 pretend zip";

fn versions_json(url: &str, filename: &str, sha512: &str, size: u64) -> String {
    serde_json::json!([
        {
            "id": "old1", "version_number": "1.0", "date_published": "2023-01-01T00:00:00.000000Z",
            "files": [{ "url": "https://cdn.modrinth.com/old.zip", "filename": "Old.zip", "primary": true,
                        "size": 1, "hashes": { "sha512": "00" } }]
        },
        {
            "id": "new2", "version_number": "2.0", "date_published": "2024-05-01T00:00:00.000000Z",
            "files": [
                { "url": "https://cdn.modrinth.com/extra.txt", "filename": "readme.txt", "primary": false,
                  "size": 1, "hashes": {} },
                { "url": url, "filename": filename, "primary": true, "size": size,
                  "hashes": { "sha512": sha512 } }
            ]
        }
    ])
    .to_string()
}

fn sha512_hex(bytes: &[u8]) -> String {
    hex_lower(&Sha512::digest(bytes))
}

fn net_for(url: &str, filename: &str, sha512: &str, body: &[u8]) -> FakeNet {
    FakeNet::default()
        .with(
            &versions_url("1.8.9", PACK_ID),
            versions_json(url, filename, sha512, body.len() as u64),
        )
        .with(url, body)
}

#[test]
fn licenses_read_as_words() {
    assert_eq!(
        license_name("LicenseRef-All-Rights-Reserved"),
        "All rights reserved"
    );
    assert_eq!(license_name("MIT"), "MIT");
    assert_eq!(license_name("CC-BY-NC-SA-4.0"), "CC BY-NC-SA 4.0");
    assert_eq!(license_name("GPL-3.0-or-later"), "GPL 3.0 or later");
    assert_eq!(license_name("LicenseRef-Custom"), "Custom license");
    assert_eq!(license_name("LicenseRef-My-Own"), "Custom license");
    assert_eq!(license_name(""), "No license given");
    assert_eq!(license_name("EUPL-1.2"), "EUPL-1.2");
}

#[test]
fn only_modrinth_cdn_urls_are_trusted() {
    assert!(is_cdn_url("https://cdn.modrinth.com/data/x/icon.png"));
    assert!(!is_cdn_url("http://cdn.modrinth.com/data/x/icon.png"));
    assert!(!is_cdn_url("https://cdn.modrinth.com.evil.example/x.zip"));
    assert!(!is_cdn_url("https://evil.example/cdn.modrinth.com/x.zip"));
    assert!(!is_cdn_url("https://user@cdn.modrinth.com/x.zip"));
    assert!(!is_cdn_url("https://cdn.modrinth.com:8443/x.zip"));
    assert!(!is_cdn_url("file:///etc/passwd"));
    assert!(!is_cdn_url("not a url"));
}

#[test]
fn ids_are_checked() {
    assert!(valid_id("AbCd1234"));
    assert!(valid_id("faithful-32x"));
    assert!(!valid_id(""));
    assert!(!valid_id("../x"));
    assert!(!valid_id("a b"));
}

#[test]
fn the_search_url_is_fixed_to_1_8_9_resource_packs() {
    let url = search_url("1.8.9", "  faithful 32x ", "downloads", 40);
    let parsed = url::Url::parse(&url).unwrap();
    assert_eq!(parsed.host_str(), Some(API_HOST));
    let pairs: HashMap<_, _> = parsed.query_pairs().into_owned().collect();
    assert_eq!(pairs["query"], "faithful 32x");
    assert_eq!(
        pairs["facets"],
        r#"[["project_type:resourcepack"],["versions:1.8.9"]]"#
    );
    assert_eq!(pairs["index"], "downloads");
    assert_eq!(pairs["limit"], "20");
    assert_eq!(pairs["offset"], "40");
    let odd: HashMap<_, _> = url::Url::parse(&search_url("1.8.9", "", "evil&x=1", 999_999))
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect();
    assert!(!odd.contains_key("query"));
    assert_eq!(odd["index"], "relevance");
    assert_eq!(odd["offset"], "10000");
    assert_eq!(
        versions_url("1.8.9", "AbCd1234"),
        "https://api.modrinth.com/v2/project/AbCd1234/version?game_versions=%5B%221.8.9%22%5D"
    );
}

#[test]
fn search_maps_hits_and_marks_installed_packs() {
    let temp = tempfile::tempdir().unwrap();
    let places = places(&temp);
    fs::create_dir_all(&places.pack_dir).unwrap();
    fs::write(places.pack_dir.join("Cool.zip"), b"x").unwrap();
    let mut manifest = Manifest::default();
    manifest.add(
        "1.8.9",
        InstalledPack {
            id: PACK_ID.into(),
            title: "Cool".into(),
            file: "Cool.zip".into(),
            dir: places.pack_dir.clone(),
            version: "1".into(),
            license_id: String::new(),
            license: String::new(),
        },
    );
    manifest.save(&places.manifest).unwrap();
    let body = serde_json::json!({
        "hits": [
            { "project_id": PACK_ID, "title": "Cool", "author": "ann", "description": "Nice",
              "downloads": 12, "icon_url": "https://cdn.modrinth.com/i.png", "license": "MIT" },
            { "project_id": "Other123", "title": "Other", "author": "bob", "description": "",
              "downloads": 3, "icon_url": "https://evil.example/i.png",
              "license": "LicenseRef-All-Rights-Reserved" },
            { "project_id": "../bad", "title": "Bad" }
        ],
        "total_hits": 41, "offset": 0, "limit": 20
    });
    let url = search_url("1.8.9", "", "relevance", 0);
    let net = FakeNet::default().with(&url, body.to_string());
    let page = search(&net, &places, "", "relevance", 0);
    assert_eq!(page.reach, Reach::Fresh);
    assert_eq!(page.total, 41);
    assert_eq!(page.packs.len(), 2);
    assert_eq!(page.packs[0].installed.as_deref(), Some("Cool.zip"));
    assert_eq!(page.packs[0].license, "MIT");
    assert_eq!(page.packs[1].license, "All rights reserved");
    assert_eq!(page.packs[1].icon_url, None);
    assert_eq!(page.installed.len(), 1);
}

#[test]
fn search_offline_still_lists_installed_packs() {
    let temp = tempfile::tempdir().unwrap();
    let page = search(&FakeNet::default(), &places(&temp), "x", "newest", 20);
    assert_eq!(page.reach, Reach::Unavailable);
    assert!(page.message.unwrap().contains("Modrinth is offline"));
    assert_eq!(page.offset, 20);
}

#[test]
fn install_checks_the_hash_writes_the_file_and_records_it() {
    let temp = tempfile::tempdir().unwrap();
    let places = places(&temp);
    let net = net_for(
        FILE_URL,
        "Cool Pack.zip",
        &sha512_hex(PACK_BYTES),
        PACK_BYTES,
    );
    let name = install(&net, &places, PACK_ID, "Cool Pack", "MIT").unwrap();
    assert_eq!(name, "Cool Pack.zip");
    assert_eq!(fs::read(places.pack_dir.join(&name)).unwrap(), PACK_BYTES);
    let present = Manifest::load(&places.manifest).present("1.8.9");
    assert_eq!(present.len(), 1);
    assert_eq!(present[0].version, "2.0");
    assert_eq!(present[0].license, "MIT");
    assert!(!net.asked.borrow().iter().any(|u| u.contains("old.zip")));
    let leftovers: Vec<_> = fs::read_dir(&places.pack_dir).unwrap().collect();
    assert_eq!(leftovers.len(), 1);

    // Installing again replaces our own file instead of making a copy.
    assert_eq!(
        install(&net, &places, PACK_ID, "Cool Pack", "MIT").unwrap(),
        name
    );
    assert_eq!(fs::read_dir(&places.pack_dir).unwrap().count(), 1);
}

#[test]
fn install_never_overwrites_the_players_own_pack() {
    let temp = tempfile::tempdir().unwrap();
    let places = places(&temp);
    fs::create_dir_all(&places.pack_dir).unwrap();
    fs::write(places.pack_dir.join("Cool Pack.zip"), b"mine").unwrap();
    let net = net_for(
        FILE_URL,
        "Cool Pack.zip",
        &sha512_hex(PACK_BYTES),
        PACK_BYTES,
    );
    let name = install(&net, &places, PACK_ID, "Cool Pack", "MIT").unwrap();
    assert_eq!(name, "Cool Pack (2).zip");
    assert_eq!(
        fs::read(places.pack_dir.join("Cool Pack.zip")).unwrap(),
        b"mine"
    );

    remove(&places, PACK_ID).unwrap();
    assert!(!places.pack_dir.join("Cool Pack (2).zip").exists());
    assert_eq!(
        fs::read(places.pack_dir.join("Cool Pack.zip")).unwrap(),
        b"mine"
    );
    assert!(remove(&places, PACK_ID).is_err());
    assert!(remove(&places, "Unknown1").is_err());
}

#[test]
fn a_name_with_colour_codes_installs_and_an_older_install_can_still_be_removed() {
    let temp = tempfile::tempdir().unwrap();
    let places = places(&temp);
    let net = net_for(
        FILE_URL,
        "! §bOverflow [32x] edit.zip",
        &sha512_hex(PACK_BYTES),
        PACK_BYTES,
    );
    let name = install(&net, &places, PACK_ID, "Overflow", "MIT").unwrap();
    assert_eq!(name, "! Overflow [32x] edit.zip");
    assert!(places.pack_dir.join(&name).is_file());

    let old = places.pack_dir.join("§6Old.zip");
    fs::write(&old, b"a").unwrap();
    let mut manifest = Manifest::load(&places.manifest);
    manifest.add(
        "1.8.9",
        InstalledPack {
            id: "Older123".into(),
            title: "Old".into(),
            file: "§6Old.zip".into(),
            dir: places.pack_dir.clone(),
            version: "1".into(),
            license_id: String::new(),
            license: String::new(),
        },
    );
    manifest.save(&places.manifest).unwrap();
    remove(&places, "Older123").unwrap();
    assert!(!old.exists());
}

#[test]
fn a_wrong_hash_keeps_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let places = places(&temp);
    let net = net_for(FILE_URL, "Cool Pack.zip", &sha512_hex(b"other"), PACK_BYTES);
    let error = install(&net, &places, PACK_ID, "Cool Pack", "MIT").unwrap_err();
    assert!(format!("{error:#}").contains("checksum"));
    assert_eq!(fs::read_dir(&places.pack_dir).unwrap().count(), 0);
    assert!(Manifest::load(&places.manifest).present("1.8.9").is_empty());
}

#[test]
fn other_hosts_and_bad_names_are_refused_before_downloading() {
    let temp = tempfile::tempdir().unwrap();
    let places = places(&temp);
    let evil = "https://evil.example/Cool.zip";
    let net = net_for(evil, "Cool.zip", &sha512_hex(PACK_BYTES), PACK_BYTES);
    assert!(install(&net, &places, PACK_ID, "Cool", "MIT").is_err());
    assert!(!net.asked.borrow().iter().any(|u| u == evil));

    let net = net_for(FILE_URL, "Cool.exe", &sha512_hex(PACK_BYTES), PACK_BYTES);
    assert!(install(&net, &places, PACK_ID, "Cool", "MIT").is_err());
    assert!(!net.asked.borrow().iter().any(|u| u == FILE_URL));

    assert!(install(&net, &places, "../x", "Cool", "MIT").is_err());
    assert!(net.asked.borrow().iter().all(|u| !u.contains("..")));
}

struct Watched(FakeNet, RefCell<Vec<(u64, u64)>>);

impl Net for Watched {
    fn get(&self, url: &str, timeout: Option<Duration>) -> Result<Box<dyn Read>> {
        assert_eq!(timeout.is_none(), url == FILE_URL, "{url}");
        self.0.get(url, timeout)
    }

    fn progress(&self, done: u64, total: u64) {
        self.1.borrow_mut().push((done, total));
    }
}

#[test]
fn a_download_reports_progress_and_has_no_overall_time_limit() {
    let temp = tempfile::tempdir().unwrap();
    let places = places(&temp);
    let net = net_for(
        FILE_URL,
        "Cool Pack.zip",
        &sha512_hex(PACK_BYTES),
        PACK_BYTES,
    );
    let net = Watched(net, RefCell::default());
    install(&net, &places, PACK_ID, "Cool Pack", "MIT").unwrap();
    let size = PACK_BYTES.len() as u64;
    assert_eq!(net.1.borrow().last(), Some(&(size, size)));
}

#[test]
fn size_is_capped_by_the_listing_and_while_streaming() {
    let temp = tempfile::tempdir().unwrap();
    let places = places(&temp);
    let net = FakeNet::default().with(
        &versions_url("1.8.9", PACK_ID),
        versions_json(FILE_URL, "Big.zip", &sha512_hex(b"x"), MAX_PACK_BYTES + 1),
    );
    let error = install(&net, &places, PACK_ID, "Big", "MIT").unwrap_err();
    assert!(format!("{error:#}").contains("too big"));

    let body = vec![7u8; 100];
    let expected = Expected::Sha512(sha512_hex(&body));
    let mut out = Vec::new();
    assert!(copy_checked(Cursor::new(&body), &mut out, 99, &expected).is_err());
    let mut out = Vec::new();
    assert_eq!(
        copy_checked(Cursor::new(&body), &mut out, 100, &expected).unwrap(),
        100
    );
}

#[test]
fn sha1_is_the_fallback_and_bad_hashes_count_as_none() {
    let sha1 = hex_lower(&Sha1::digest(b"abc"));
    let hashes = Hashes {
        sha512: Some("not hex".into()),
        sha1: Some(sha1.to_uppercase()),
    };
    assert_eq!(expected_hash(&hashes), Some(Expected::Sha1(sha1.clone())));
    let mut out = Vec::new();
    assert!(copy_checked(Cursor::new(b"abc"), &mut out, 10, &Expected::Sha1(sha1)).is_ok());
    assert_eq!(expected_hash(&Hashes::default()), None);
}

#[test]
fn icons_come_only_from_the_cdn_and_are_capped() {
    let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
    let ok = "https://cdn.modrinth.com/data/x/icon.png";
    let big = "https://cdn.modrinth.com/data/y/icon.png";
    let net = FakeNet::default()
        .with(ok, png)
        .with(big, {
            let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
            b.resize(MAX_ICON_BYTES as usize + 1, 0);
            b
        })
        .with("https://evil.example/i.png", b"\x89PNG\r\n\x1a\n".to_vec());
    assert!(
        icon(&net, ok)
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    assert_eq!(icon(&net, big), None);
    assert_eq!(icon(&net, "https://evil.example/i.png"), None);
    assert_eq!(net.asked.borrow().len(), 2);
}

#[test]
fn the_manifest_adds_removes_and_forgets_deleted_files() {
    let temp = tempfile::tempdir().unwrap();
    let places = places(&temp);
    fs::create_dir_all(&places.pack_dir).unwrap();
    fs::write(places.pack_dir.join("a.zip"), b"a").unwrap();
    let mut manifest = Manifest::default();
    for (id, file) in [("a", "a.zip"), ("b", "b.zip")] {
        manifest.add(
            "1.8.9",
            InstalledPack {
                id: id.into(),
                title: id.into(),
                file: file.into(),
                dir: places.pack_dir.clone(),
                version: "1".into(),
                license_id: String::new(),
                license: String::new(),
            },
        );
    }
    manifest.save(&places.manifest).unwrap();
    let loaded = Manifest::load(&places.manifest);
    assert_eq!(
        loaded
            .present("1.8.9")
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["a"]
    );
    let mut loaded = loaded;
    assert!(loaded.remove("1.8.9", "a").is_some());
    assert!(loaded.remove("1.8.9", "a").is_none());
    assert!(
        Manifest::load(&temp.path().join("missing.json"))
            .present("1.8.9")
            .is_empty()
    );
}

#[test]
fn each_game_version_keeps_its_own_install_of_a_pack() {
    let temp = tempfile::tempdir().unwrap();
    let places = places(&temp);
    fs::create_dir_all(&places.pack_dir).unwrap();
    fs::write(places.pack_dir.join("old.zip"), b"a").unwrap();
    fs::write(places.pack_dir.join("new.zip"), b"b").unwrap();
    let mut manifest = Manifest::default();
    for (version, file) in [("1.8.9", "old.zip"), ("1.21.11", "new.zip")] {
        manifest.add(
            version,
            InstalledPack {
                id: PACK_ID.into(),
                title: "Cool".into(),
                file: file.into(),
                dir: places.pack_dir.clone(),
                version: "1".into(),
                license_id: String::new(),
                license: String::new(),
            },
        );
    }
    assert_eq!(manifest.present("1.8.9")[0].file, "old.zip");
    assert_eq!(manifest.present("1.21.11")[0].file, "new.zip");
    assert!(search_url("1.21.11", "", "relevance", 0).contains("versions%3A1.21.11"));
}
