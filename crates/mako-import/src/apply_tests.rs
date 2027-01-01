use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mako_mods::{ModConfig, Placement};
use serde_json::json;

use crate::apply::{apply_at, valid_backup_id};
use crate::saved::SavedFiles;
use crate::testutil::TempDir;
use crate::{
    ApplyError, Client, Group, ImportReport, ItemValue, ModChange, Player, apply, detect, import,
    list_backups, preview, undo,
};

const PLACE: Placement = Placement {
    x: 0.25,
    y: 0.5,
    scale: 1.5,
};

fn player() -> Player {
    Player {
        uuid: None,
        name: "MakoDev".into(),
    }
}

fn mods_file(tmp: &TempDir) -> PathBuf {
    tmp.0.join("mods").join("offline-MakoDev.json")
}

fn report(lines: &[&str], mod_changes: Vec<ModChange>) -> ImportReport {
    ImportReport {
        client: Client::Lunar,
        profile: Some("pvp".into()),
        minecraft_version: None,
        option_lines: lines.iter().map(|line| line.to_string()).collect(),
        mod_changes,
        sounds: Vec::new(),
        servers: Vec::new(),
        unmapped: Vec::new(),
        packs: Vec::new(),
        pack_dirs: Default::default(),
    }
}

fn change(id: &'static str, enabled: Option<bool>, placement: Option<Placement>) -> ModChange {
    ModChange {
        id,
        enabled,
        placement,
        crosshair: None,
        settings: Vec::new(),
    }
}

fn sample() -> ImportReport {
    report(
        &["fov:95", "renderDistance:8", "gamma:1", "key_key.jump:57"],
        vec![
            change(mako_mods::FPS, Some(true), Some(PLACE)),
            change(mako_mods::KEYSTROKES, Some(true), None),
        ],
    )
}

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000 + seconds)
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in std::fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.insert(path.clone(), read(&path));
            }
        }
    }
    files
}

#[test]
fn the_diff_shows_current_and_imported_values() {
    let tmp = TempDir::new();
    tmp.write("options.txt", "fov:70\nrenderDistance:8.0\n");
    let plan = preview(&sample(), &tmp.0, &player()).unwrap();
    let groups: Vec<Group> = plan.groups.iter().map(|group| group.group).collect();
    assert_eq!(
        groups,
        [Group::Video, Group::Controls, Group::Mods, Group::Hud]
    );
    let fov = plan.item("option:fov").unwrap();
    assert_eq!(fov.label, "FOV");
    assert_eq!(
        fov.current,
        Some(ItemValue::Text {
            text: "70".into(),
            shown: "70°".into()
        })
    );
    assert_eq!(
        fov.imported,
        ItemValue::Text {
            text: "95".into(),
            shown: "95°".into()
        }
    );
    assert!(fov.selected && !fov.unchanged);
    assert!(plan.item("option:renderDistance").unwrap().unchanged);
    assert_eq!(plan.item("option:gamma").unwrap().current, None);
    let jump = plan.item("key:key.jump").unwrap();
    assert_eq!(jump.group, Group::Controls);
    assert_eq!(jump.imported, ItemValue::Key { codes: vec![57] });
    let fps = plan.item("mod:fps").unwrap();
    assert_eq!(fps.current, Some(ItemValue::Switch { on: false }));
    assert_eq!(fps.imported, ItemValue::Switch { on: true });
    let hud = plan.item("hud:fps").unwrap();
    assert!(hud.best_effort && hud.selected && !hud.unchanged);
    assert_eq!(
        hud.imported,
        ItemValue::Placement {
            x: 0.25,
            y: 0.5,
            scale: 1.5
        }
    );
    assert!(plan.item("hud:keystrokes").is_none());

    let value = serde_json::to_value(&plan).unwrap();
    assert_eq!(value["source"], "lunar");
    assert_eq!(value["label"], "Lunar Client");
    assert_eq!(value["groups"][0]["group"], "video");
    assert_eq!(
        value["groups"][0]["items"][0],
        json!({
            "id": "option:fov",
            "group": "video",
            "label": "FOV",
            "current": {"kind": "text", "text": "70", "shown": "70°"},
            "imported": {"kind": "text", "text": "95", "shown": "95°"},
            "selected": true,
            "unchanged": false,
            "best_effort": false,
        })
    );
}

#[test]
fn only_selected_items_are_applied() {
    let tmp = TempDir::new();
    tmp.write("options.txt", "fov:70\nrenderDistance:4\n");
    let mut plan = preview(&sample(), &tmp.0, &player()).unwrap();
    plan.select_only(&["option:fov", "mod:fps", "mod:nothing"]);
    let applied = apply_at(&plan, &tmp.0, &player(), false, at(0)).unwrap();
    assert_eq!(applied.applied, ["option:fov", "mod:fps"]);
    assert_eq!(
        read(&tmp.0.join("options.txt")),
        b"fov:95\nrenderDistance:4\n"
    );
    let config = ModConfig::load(&mods_file(&tmp)).unwrap();
    assert!(config.enabled(mako_mods::FPS));
    assert!(!config.enabled(mako_mods::KEYSTROKES));
    assert_eq!(
        config.placement(mako_mods::FPS),
        ModConfig::default().placement(mako_mods::FPS)
    );
    let backup = applied.backup.unwrap();
    assert_eq!(backup.items, ["option:fov", "mod:fps"]);
    assert_eq!(backup.files, ["options.txt", "mods/offline-MakoDev.json"]);
    assert_eq!(backup.source, "lunar");
    assert_eq!(backup.profile.as_deref(), Some("pvp"));
}

#[test]
fn line_order_and_other_lines_are_kept() {
    let tmp = TempDir::new();
    let before = "version:47\nfov:70\nmakoFarDistance:64\nrenderDistance:8\nlastServer:play.example.net:25565\n";
    tmp.write("options.txt", before);
    let plan = preview(
        &report(&["renderDistance:12", "gamma:1", "fov:95"], Vec::new()),
        &tmp.0,
        &player(),
    )
    .unwrap();
    apply_at(&plan, &tmp.0, &player(), false, at(0)).unwrap();
    assert_eq!(
        String::from_utf8(read(&tmp.0.join("options.txt"))).unwrap(),
        "version:47\nfov:95\nmakoFarDistance:64\nrenderDistance:12\nlastServer:play.example.net:25565\ngamma:1\n"
    );
    assert!(!mods_file(&tmp).exists());
}

#[test]
fn applying_the_same_plan_twice_changes_nothing_the_second_time() {
    let tmp = TempDir::new();
    tmp.write("options.txt", "fov:70\n");
    let plan = preview(&sample(), &tmp.0, &player()).unwrap();
    let first = apply_at(&plan, &tmp.0, &player(), false, at(0)).unwrap();
    assert!(first.backup.is_some());
    let files = snapshot(&tmp.0);
    let second = apply_at(&plan, &tmp.0, &player(), false, at(10)).unwrap();
    assert_eq!(second.backup, None);
    assert!(second.applied.is_empty());
    assert_eq!(snapshot(&tmp.0), files);
    let again = preview(&sample(), &tmp.0, &player()).unwrap();
    assert!(again.items().all(|item| item.unchanged));
    assert_eq!(list_backups(&tmp.0).unwrap().len(), 1);
}

#[test]
fn undo_of_the_newest_backup_gives_byte_identical_files() {
    let tmp = TempDir::new();
    let options = "fov:70\r\n# keep me\r\nrenderDistance:8";
    let mods = r#"{ "mods": {"fps": {"enabled": false}},   "extra": [1, 2] }"#;
    tmp.write("options.txt", options);
    tmp.write("mods/offline-MakoDev.json", mods);
    let plan = preview(&sample(), &tmp.0, &player()).unwrap();
    let backup = apply_at(&plan, &tmp.0, &player(), false, at(0))
        .unwrap()
        .backup
        .unwrap();
    assert_ne!(read(&tmp.0.join("options.txt")), options.as_bytes());
    assert_ne!(read(&mods_file(&tmp)), mods.as_bytes());
    let undone = undo(&tmp.0, &backup.id, false).unwrap();
    assert_eq!(undone, backup);
    assert_eq!(read(&tmp.0.join("options.txt")), options.as_bytes());
    assert_eq!(read(&mods_file(&tmp)), mods.as_bytes());
    assert!(list_backups(&tmp.0).unwrap().is_empty());
    assert!(matches!(
        undo(&tmp.0, &backup.id, false),
        Err(ApplyError::BackupMissing)
    ));
}

#[test]
fn undo_deletes_files_the_import_created() {
    let tmp = TempDir::new();
    let plan = preview(&sample(), &tmp.0, &player()).unwrap();
    let backup = apply_at(&plan, &tmp.0, &player(), false, at(0))
        .unwrap()
        .backup
        .unwrap();
    assert!(tmp.0.join("options.txt").is_file());
    assert!(mods_file(&tmp).is_file());
    undo(&tmp.0, &backup.id, false).unwrap();
    assert!(!tmp.0.join("options.txt").exists());
    assert!(!mods_file(&tmp).exists());
}

#[test]
fn only_the_five_newest_backups_are_kept() {
    let tmp = TempDir::new();
    let mut ids = Vec::new();
    for step in 0..7u64 {
        let fov = format!("fov:{}", 80 + step);
        let plan = preview(&report(&[fov.as_str()], Vec::new()), &tmp.0, &player()).unwrap();
        let applied = apply_at(&plan, &tmp.0, &player(), false, at(step)).unwrap();
        ids.push(applied.backup.unwrap().id);
    }
    let listed: Vec<String> = list_backups(&tmp.0)
        .unwrap()
        .into_iter()
        .map(|backup| backup.id)
        .collect();
    let newest: Vec<String> = ids.iter().rev().take(5).cloned().collect();
    assert_eq!(listed, newest);
    for old in &ids[..2] {
        assert!(!tmp.0.join("import-backup").join(old).exists(), "{old}");
    }
    assert_eq!(read(&tmp.0.join("options.txt")), b"fov:86\n");
}

#[test]
fn backups_in_the_same_second_get_their_own_folder() {
    let tmp = TempDir::new();
    let first = preview(&report(&["fov:80"], Vec::new()), &tmp.0, &player()).unwrap();
    let a = apply_at(&first, &tmp.0, &player(), false, at(0)).unwrap();
    let second = preview(&report(&["fov:90"], Vec::new()), &tmp.0, &player()).unwrap();
    let b = apply_at(&second, &tmp.0, &player(), false, at(0)).unwrap();
    let (a, b) = (a.backup.unwrap().id, b.backup.unwrap().id);
    assert_eq!(a, "20270115T080000Z-lunar");
    assert_eq!(b, "20270115T080000Z-lunar-2");
    assert!(valid_backup_id(&a) && valid_backup_id(&b));
}

#[test]
fn bad_backup_ids_are_refused() {
    let tmp = TempDir::new();
    for bad in [
        "",
        "..",
        "../x",
        "20270115T080000Z",
        "20270115T080000Z-",
        "20270115T080000Z-Lunar",
        "20270115T080000Z-lunar/../../x",
        "20270115T080000Z-lunar\\..\\x",
        "x20270115T080000Z-lunar",
        "20270115X080000Z-lunar",
        "20270115T080000Z-lunar-",
    ] {
        assert!(!valid_backup_id(bad), "{bad}");
        assert!(
            matches!(undo(&tmp.0, bad, false), Err(ApplyError::BadBackupId)),
            "{bad}"
        );
    }
    assert!(matches!(
        undo(&tmp.0, "20270115T080000Z-lunar", false),
        Err(ApplyError::BackupMissing)
    ));
}

#[test]
fn a_manifest_cannot_point_outside_the_config_folder() {
    let tmp = TempDir::new();
    let id = "20270115T080000Z-lunar";
    for path in [
        "../evil.txt",
        "mods/../../evil.json",
        "mods/a/b.json",
        "other.txt",
    ] {
        let manifest = json!({
            "version": 1,
            "source": "lunar",
            "label": "Lunar Client",
            "profile": null,
            "created": "2027-01-15T08:00:00Z",
            "created_ms": 0,
            "files": [{"path": path, "existed": true}],
            "items": [],
        });
        tmp.write(
            &format!("import-backup/{id}/manifest.json"),
            &manifest.to_string(),
        );
        tmp.write(&format!("import-backup/{id}/0.bak"), "x");
        assert!(
            matches!(undo(&tmp.0, id, false), Err(ApplyError::BadBackup)),
            "{path}"
        );
    }
    assert!(!tmp.0.join("evil.txt").exists());
    assert!(!tmp.0.parent().unwrap().join("evil.txt").exists());
    assert!(!tmp.0.join("other.txt").exists());
}

#[test]
fn apply_and_undo_are_refused_while_the_client_runs() {
    let tmp = TempDir::new();
    let plan = preview(&sample(), &tmp.0, &player()).unwrap();
    assert!(matches!(
        apply(&plan, &tmp.0, &player(), true),
        Err(ApplyError::ClientRunning)
    ));
    assert!(snapshot(&tmp.0).is_empty());
    let backup = apply_at(&plan, &tmp.0, &player(), false, at(0))
        .unwrap()
        .backup
        .unwrap();
    assert!(matches!(
        undo(&tmp.0, &backup.id, true),
        Err(ApplyError::ClientRunning)
    ));
    assert_eq!(list_backups(&tmp.0).unwrap().len(), 1);
}

#[test]
fn a_relative_config_folder_is_refused() {
    let relative = Path::new("mako-client");
    assert!(matches!(
        preview(&sample(), relative, &player()),
        Err(ApplyError::BadConfigDir)
    ));
    assert!(matches!(
        list_backups(relative),
        Err(ApplyError::BadConfigDir)
    ));
}

#[test]
fn a_broken_mod_file_is_not_overwritten() {
    let tmp = TempDir::new();
    tmp.write("mods/offline-MakoDev.json", "{not json");
    assert!(matches!(
        preview(&sample(), &tmp.0, &player()),
        Err(ApplyError::ModConfig(_))
    ));
    assert_eq!(read(&mods_file(&tmp)), b"{not json");
}

#[test]
fn source_folders_are_unchanged_after_apply() {
    let source = TempDir::new();
    source.write(
        ".lunarclient/settings/game/profile_manager.json",
        r#"[{"name":"pvp","active":true}]"#,
    );
    source.write(
        ".lunarclient/settings/game/pvp/mods.json",
        r#"{"FPS":{"enabled":true,"x":70.0,"y":46.0,"position":"topLeft"},"ZOOM":{"enabled":true}}"#,
    );
    source.write(
        ".lunarclient/profiles/1.8/options.txt",
        "fov:90.0\nkey_key.jump:key.keyboard.space\n",
    );
    source.write(
        ".lunarclient/profiles/1.8/optionsLC.txt",
        r#"{"key_Zoom Key":"key.keyboard.c"}"#,
    );
    let before = snapshot(&source.0);
    let config = TempDir::new();
    let install = detect(&source.env())
        .into_iter()
        .find(|install| install.client == Client::Lunar)
        .unwrap();
    let plan = preview(&import(&install), &config.0, &player()).unwrap();
    assert!(plan.item("mod:zoom:key").is_some());
    let applied = apply_at(&plan, &config.0, &player(), false, at(0)).unwrap();
    assert!(applied.applied.contains(&"option:fov".to_string()));
    assert!(applied.applied.contains(&"hud:fps".to_string()));
    assert_eq!(snapshot(&source.0), before);
    assert_eq!(
        read(&config.0.join("options.txt")),
        b"fov:90\nkey_key.jump:57\n"
    );
}

#[test]
fn a_lunar_import_from_the_launcher_game_folder_applies_once_and_then_changes_nothing() {
    let source = TempDir::new();
    let game = source.0.join("game");
    source.write(
        ".lunarclient/settings/launcher.json",
        &json!({"settings": {"gameDirectory": game.to_str().unwrap()}}).to_string(),
    );
    source.write(
        "game/options.txt",
        "fov:0.625\nguiScale:3\nrenderDistance:64\nkey_key.sprint:29\nkey_of.key.zoom:44\n\
         toggleSprint:true\nsoundCategory_master:0.3\n",
    );
    let config = TempDir::new();
    let install = detect(&source.env())
        .into_iter()
        .find(|install| install.client == Client::Lunar)
        .unwrap();
    let report = import(&install);
    let plan = preview(&report, &config.0, &player()).unwrap();
    let applied = apply_at(&plan, &config.0, &player(), false, at(0)).unwrap();
    for id in [
        "option:fov",
        "option:guiScale",
        "option:renderDistance",
        "key:key.sprint",
        "mod:zoom:key",
        "sound:master",
    ] {
        assert!(applied.applied.contains(&id.to_string()), "{id}");
    }
    let options = String::from_utf8(read(&config.0.join("options.txt"))).unwrap();
    assert!(options.contains("guiScale:3\n"));
    assert!(options.contains("renderDistance:64\n"));
    assert!(options.contains("key_key.sprint:29\n"));
    let again = preview(&report, &config.0, &player()).unwrap();
    assert_eq!(again.pending().count(), 0);
}

#[test]
fn the_player_file_matches_the_client_rules() {
    let file = |uuid: Option<&str>, name: &str| {
        Player {
            uuid: uuid.map(str::to_string),
            name: name.to_string(),
        }
        .file_name()
    };
    assert_eq!(
        file(Some("069A79F4-44E9-4726-A5BE-FCA90E38AAF5"), "Notch"),
        "069a79f444e94726a5befca90e38aaf5.json"
    );
    assert_eq!(file(None, "MakoDev"), "offline-MakoDev.json");
    assert_eq!(file(Some("short"), "../../evil"), "offline-evil.json");
    assert_eq!(file(None, "..."), "offline-player.json");
    assert_eq!(
        file(None, &"a".repeat(40)),
        format!("offline-{}.json", "a".repeat(16))
    );
    for (uuid, name) in [
        (Some("069a79f4-44e9-4726-a5be-fca90e38aaf5"), "Notch"),
        (None, "Tokenizer"),
        (None, "a/b"),
    ] {
        assert_eq!(file(uuid, name), mako_mods::player_file(uuid, name));
    }
}

#[test]
fn signed_in_players_get_their_uuid_file() {
    let tmp = TempDir::new();
    let notch = Player {
        uuid: Some("069a79f4-44e9-4726-a5be-fca90e38aaf5".into()),
        name: "Notch".into(),
    };
    let plan = preview(&sample(), &tmp.0, &notch).unwrap();
    let backup = apply_at(&plan, &tmp.0, &notch, false, at(0))
        .unwrap()
        .backup
        .unwrap();
    assert!(
        tmp.0
            .join("mods")
            .join("069a79f444e94726a5befca90e38aaf5.json")
            .is_file()
    );
    assert!(
        backup
            .files
            .contains(&"mods/069a79f444e94726a5befca90e38aaf5.json".to_string())
    );
}

#[test]
fn unmapped_reasons_serialize_for_the_launcher() {
    let mut source = report(&[], Vec::new());
    source.unmapped = vec![
        crate::Unmapped {
            item: "REACH_DISPLAY".into(),
            reason: crate::Reason::NotAllowed,
        },
        crate::Unmapped {
            item: "LIGHTING".into(),
            reason: crate::Reason::NeedsCheck(mako_mods::FULLBRIGHT),
        },
    ];
    let tmp = TempDir::new();
    let plan = preview(&source, &tmp.0, &player()).unwrap();
    assert_eq!(
        serde_json::to_value(&plan.unmapped).unwrap(),
        json!([
            {"item": "REACH_DISPLAY", "reason": {"kind": "not_allowed"}},
            {"item": "LIGHTING", "reason": {"kind": "needs_check", "mod": mako_mods::FULLBRIGHT}},
        ])
    );
}

fn saved_report() -> ImportReport {
    let mut report = report(&["resourcePacks:[\"Top.zip\",\"Base\"]"], Vec::new());
    report.sounds = vec![("master".into(), 0.5), ("music".into(), 0.25)];
    report.servers = vec![
        crate::ServerImport {
            name: "Hypixel".into(),
            address: "mc.hypixel.net".into(),
            accept_textures: Some(true),
        },
        crate::ServerImport {
            name: "Known".into(),
            address: "known.net".into(),
            accept_textures: None,
        },
    ];
    report
}

const SETTINGS: &str = r#"{"sound":{"master":0.5,"music":1.0},"video":{"fov":90}}"#;
const SERVERS: &str = r#"[{"name":"Mine","address":"KNOWN.net"}]"#;

#[test]
fn sounds_servers_and_packs_are_previewed_then_applied_and_undone() {
    let tmp = TempDir::new();
    tmp.write("options.txt", "resourcePacks:[]\n");
    tmp.write("settings.json", SETTINGS);
    tmp.write("servers.json", SERVERS);
    let before = snapshot(&tmp.0);
    let plan = preview(&saved_report(), &tmp.0, &player()).unwrap();
    assert_eq!(snapshot(&tmp.0), before);
    let groups: Vec<Group> = plan.groups.iter().map(|group| group.group).collect();
    assert_eq!(groups, [Group::Sound, Group::Packs, Group::Servers]);
    let item = |id: &str| plan.item(id).unwrap();
    assert!(item("sound:master").unchanged);
    assert!(!item("sound:music").unchanged);
    assert_eq!(
        item("sound:music").current,
        Some(ItemValue::Text {
            text: "1".into(),
            shown: "100%".into()
        })
    );
    assert_eq!(
        item("option:resourcePacks").imported,
        ItemValue::Text {
            text: "[\"Top.zip\",\"Base\"]".into(),
            shown: "Top.zip, Base".into()
        }
    );
    assert!(!item("server:mc.hypixel.net").unchanged);
    assert!(item("server:known.net").unchanged);

    let applied = apply_at(&plan, &tmp.0, &player(), false, at(0)).unwrap();
    assert_eq!(
        applied.applied,
        [
            "sound:music",
            "option:resourcePacks",
            "server:mc.hypixel.net"
        ]
    );
    let backup = applied.backup.unwrap();
    assert_eq!(
        backup.files,
        ["options.txt", "settings.json", "servers.json"]
    );
    let options = String::from_utf8(read(&tmp.0.join("options.txt"))).unwrap();
    assert_eq!(options, "resourcePacks:[\"Top.zip\",\"Base\"]\n");
    let settings: serde_json::Value =
        serde_json::from_slice(&read(&tmp.0.join("settings.json"))).unwrap();
    assert_eq!(settings["sound"], json!({"master": 0.5, "music": 0.25}));
    assert_eq!(settings["video"]["fov"], 90);
    let servers: serde_json::Value =
        serde_json::from_slice(&read(&tmp.0.join("servers.json"))).unwrap();
    assert_eq!(
        servers,
        json!([
            {"name": "Mine", "address": "KNOWN.net"},
            {"name": "Hypixel", "address": "mc.hypixel.net", "packs": "enabled"}
        ])
    );

    undo(&tmp.0, &backup.id, false).unwrap();
    assert_eq!(snapshot(&tmp.0), before);
}

#[test]
fn deselected_servers_and_sounds_are_not_written() {
    let tmp = TempDir::new();
    tmp.write("settings.json", SETTINGS);
    tmp.write("servers.json", SERVERS);
    let before = snapshot(&tmp.0);
    let mut plan = preview(&saved_report(), &tmp.0, &player()).unwrap();
    plan.select_only(&["sound:master", "server:known.net"]);
    let applied = apply_at(&plan, &tmp.0, &player(), false, at(0)).unwrap();
    assert_eq!(applied.applied, Vec::<String>::new());
    assert!(applied.backup.is_none());
    assert_eq!(snapshot(&tmp.0), before);
}

#[test]
fn live_import_writes_servers_and_hands_sound_to_the_game() {
    let tmp = TempDir::new();
    tmp.write("settings.json", SETTINGS);
    let mut saved = crate::read_saved(&tmp.0).unwrap();
    saved.sound.insert("music".into(), 0.8);
    let plan = crate::preview_live(&saved_report(), "", &ModConfig::default(), &saved);
    let live = crate::apply::apply_live_at(
        &plan,
        &tmp.0,
        &player(),
        "",
        &ModConfig::default(),
        &saved,
        at(0),
    )
    .unwrap();
    assert_eq!(live.sound, [("music".to_string(), 0.25)]);
    assert!(live.servers_changed);
    assert!(live.options.is_some());
    assert_eq!(read(&tmp.0.join("settings.json")), SETTINGS.as_bytes());
    assert!(tmp.0.join("servers.json").is_file());
    let backup = live.applied.backup.unwrap();
    let restored = crate::undo_live(&tmp.0, &backup.id, &player()).unwrap();
    assert!(restored.servers_changed);
    assert!(!tmp.0.join("servers.json").exists());
    let sound = restored.sound.unwrap();
    assert_eq!(sound.get("music"), Some(&0.8));
    assert_eq!(sound.get("master"), Some(&0.5));
    let _: SavedFiles = saved;
}

#[test]
fn an_imported_crosshair_drawing_is_applied_and_listed_in_the_diff() {
    let tmp = TempDir::new();
    let mut pixels = mako_mods::CrosshairPixels::EMPTY;
    pixels.set(7, 7, true);
    pixels.set(7, 8, true);
    let mut crosshair = change(mako_mods::CUSTOM_CROSSHAIR, Some(true), None);
    crosshair.crosshair = Some(pixels);
    let plan = preview(&report(&[], vec![crosshair]), &tmp.0, &player()).unwrap();
    let item = plan.item("mod:custom_crosshair:pixels").unwrap();
    assert_eq!(item.label, "Custom crosshair: Drawing");
    assert!(matches!(
        &item.imported,
        ItemValue::Text { shown, .. } if shown == "Drawing, 2 pixels"
    ));
    apply_at(&plan, &tmp.0, &player(), false, at(0)).unwrap();
    let config = ModConfig::load(&mods_file(&tmp)).unwrap();
    assert_eq!(config.crosshair_pixels(), Some(pixels));
    assert!(config.enabled(mako_mods::CUSTOM_CROSSHAIR));
}

#[test]
fn packs_are_copied_to_both_games_and_undo_removes_them() {
    let tmp = TempDir::new();
    tmp.write("source/Pack.zip", "PK-pack");
    let mut report = report(&[], Vec::new());
    report.packs = vec![crate::PackImport {
        name: "Pack.zip".into(),
        from: tmp.0.join("source/Pack.zip"),
        legacy: true,
        modern: true,
    }];
    report.pack_dirs = crate::PackDirs {
        legacy: Some(tmp.0.join("old/resourcepacks")),
        modern: Some(tmp.0.join("new/resourcepacks")),
    };
    let config = tmp.0.join("config");
    let plan = preview(&report, &config, &player()).unwrap();
    assert!(!plan.item("pack:Pack.zip").unwrap().unchanged);
    let applied = apply_at(&plan, &config, &player(), false, at(0)).unwrap();
    assert_eq!(applied.applied, ["pack:Pack.zip"]);
    for folder in ["old", "new"] {
        let copy = tmp.0.join(folder).join("resourcepacks/Pack.zip");
        assert_eq!(read(&copy), b"PK-pack");
    }
    let again = preview(&report, &config, &player()).unwrap();
    assert!(again.item("pack:Pack.zip").unwrap().unchanged);
    undo(&config, &applied.backup.unwrap().id, false).unwrap();
    assert!(!tmp.0.join("old/resourcepacks/Pack.zip").exists());
    assert!(!tmp.0.join("new/resourcepacks/Pack.zip").exists());
    assert!(tmp.0.join("source/Pack.zip").is_file());
}
