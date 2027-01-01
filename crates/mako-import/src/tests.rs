use std::time::{Duration, SystemTime};

use mako_mods::{KeyBind, SettingValue};
use serde_json::json;

use crate::nbt;
use crate::testutil::TempDir;
use crate::{Client, Env, ImportReport, Install, ModChange, Reason, Support, detect, import};

const PROFILES: &str = r#"[
    {"name":"default","displayName":"Default","active":false,"default":true},
    {"name":"pvp","displayName":"PvP","active":true,"default":false}
]"#;

fn find(tmp: &TempDir, client: Client) -> Install {
    detect(&tmp.env())
        .into_iter()
        .find(|install| install.client == client)
        .unwrap()
}

fn run(tmp: &TempDir, client: Client) -> ImportReport {
    import(&find(tmp, client))
}

fn change<'a>(report: &'a ImportReport, id: &str) -> Option<&'a ModChange> {
    report.mod_changes.iter().find(|change| change.id == id)
}

fn listed(report: &ImportReport, item: &str, reason: Reason) -> bool {
    report
        .unmapped
        .iter()
        .any(|u| u.item == item && u.reason == reason)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

fn lunar_fixture(tmp: &TempDir, pvp_mods: &str) {
    tmp.write(".lunarclient/settings/game/profile_manager.json", PROFILES);
    tmp.write(".lunarclient/settings/game/pvp/mods.json", pvp_mods);
}

#[test]
fn lunar_imports_the_active_profile_only() {
    let tmp = TempDir::new();
    tmp.write(".lunarclient/settings/game/profile_manager.json", PROFILES);
    tmp.write(
        ".lunarclient/settings/game/default/mods.json",
        r#"{"version":40,"CPS":{"enabled":true}}"#,
    );
    tmp.write(
        ".lunarclient/settings/game/pvp/mods.json",
        r#"{"version":40,"FPS":{"enabled":true,"x":70.0,"y":46.0,"position":"topLeft"}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(report.client, Client::Lunar);
    assert_eq!(report.profile.as_deref(), Some("pvp"));
    assert!(change(&report, mako_mods::CPS).is_none());
    let fps = change(&report, mako_mods::FPS).unwrap();
    assert_eq!(fps.enabled, Some(true));
    let placement = fps.placement.unwrap();
    assert!(near(placement.x, (70.0 - 2.0) / 422.0));
    assert!(near(placement.y, (46.0 - 2.0) / 252.0));
    assert_eq!(placement.scale, 1.0);
}

#[test]
fn lunar_falls_back_to_the_default_profile_when_none_is_active() {
    let tmp = TempDir::new();
    tmp.write(
        ".lunarclient/settings/game/profile_manager.json",
        r#"[{"name":"main","active":false,"default":true}]"#,
    );
    tmp.write(
        ".lunarclient/settings/game/main/mods.json",
        r#"{"PING":{"enabled":true}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(report.profile.as_deref(), Some("main"));
    assert_eq!(
        change(&report, mako_mods::PING).unwrap().enabled,
        Some(true)
    );
}

#[test]
fn both_anchor_spellings_give_the_same_placement() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{
            "CPS":{"enabled":true,"x":-10.0,"y":20.0,"position":"topRight"},
            "PING":{"enabled":true,"x":-10.0,"y":20.0,"position":"top_right"},
            "ARMORSTATUS":{"enabled":true,"x":0.0,"y":0.0,"position":"middleCenter"},
            "COORDINATES":{"enabled":true,"x":0.0,"y":0.0,"position":"middle_center"}
        }"#,
    );
    let report = run(&tmp, Client::Lunar);
    let place = |id| change(&report, id).unwrap().placement.unwrap();
    for id in [mako_mods::CPS, mako_mods::PING] {
        assert!(near(place(id).x, (416.0 - 2.0) / 422.0), "{id}");
        assert!(near(place(id).y, (20.0 - 2.0) / 252.0), "{id}");
    }
    for id in [mako_mods::ARMOR_STATUS, mako_mods::COORDINATES] {
        assert!(near(place(id).x, 0.5), "{id}");
        assert!(near(place(id).y, 0.5), "{id}");
    }
}

#[test]
fn a_missing_enabled_value_means_not_changed() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{
            "FPS":{"x":5.0,"y":5.0,"position":"topLeft"},
            "KEYSTROKES":{"enabled":false},
            "CPS":{}
        }"#,
    );
    let report = run(&tmp, Client::Lunar);
    let fps = change(&report, mako_mods::FPS).unwrap();
    assert_eq!(fps.enabled, None);
    assert!(fps.placement.is_some());
    assert_eq!(
        change(&report, mako_mods::KEYSTROKES).unwrap().enabled,
        Some(false)
    );
    assert!(change(&report, mako_mods::CPS).is_none());
}

#[test]
fn positions_outside_the_screen_are_clamped() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"FPS":{"enabled":true,"x":9999.0,"y":-500.0,"position":"topLeft"}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    let placement = change(&report, mako_mods::FPS).unwrap().placement.unwrap();
    assert_eq!((placement.x, placement.y), (1.0, 0.0));
}

#[test]
fn toggle_sneak_feeds_both_toggle_mods_and_stacks_the_sneak_line_under_the_sprint_line() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"TOGGLE_SNEAK":{"enabled":true,"x":1.0,"y":1.0,"position":"topLeft"},
            "GLINT_COLORIZER":{"enabled":false},"SHINY_POTS":{"enabled":true},
            "CROSSHAIR":{"enabled":true,"customCrosshair":"LCCH-1-abc"}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    let sprint = change(&report, mako_mods::TOGGLE_SPRINT).unwrap();
    let sneak = change(&report, mako_mods::TOGGLE_SNEAK).unwrap();
    assert_eq!(sprint.enabled, Some(true));
    assert_eq!(sneak.enabled, Some(true));
    let (sprint, sneak) = (sprint.placement.unwrap(), sneak.placement.unwrap());
    assert!(near(sprint.x, 0.0) && near(sprint.y, 0.0));
    assert!(near(sneak.x, 0.0));
    assert!(near(sneak.y, (1.0 + 14.0 - 2.0) / 252.0));
    assert_eq!(
        change(&report, mako_mods::GLINT_COLOR).unwrap().enabled,
        Some(true)
    );
    assert_eq!(
        change(&report, mako_mods::CUSTOM_CROSSHAIR)
            .unwrap()
            .enabled,
        Some(true)
    );
}

#[test]
fn forbidden_mods_are_never_enabled_and_unknown_ones_are_listed() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{
            "REACH_DISPLAY":{"enabled":true},
            "HITBOX":{"enabled":true,"x":1.0,"y":1.0,"position":"topLeft"},
            "MINIMAP":{"enabled":true},
            "SOME_NEW_MOD":{"enabled":true},
            "OFF_MOD":{"enabled":false},
            "KEYSTROKE_KEY_W":{"x":1.0,"y":1.0,"position":"topLeft"},
            "ARMORSTATUS_HELMET_CHILD":{"enabled":true,"x":1.0,"y":2.0,"position":"topLeft"},
            "LIGHTING":{"enabled":true},
            "FPS":{"enabled":true}
        }"#,
    );
    let report = run(&tmp, Client::Lunar);
    let ids: Vec<&str> = report.mod_changes.iter().map(|c| c.id).collect();
    assert_eq!(ids, [mako_mods::FPS]);
    assert!(listed(&report, "REACH_DISPLAY", Reason::NotAllowed));
    assert!(listed(
        &report,
        "HITBOX",
        Reason::NeedsCheck(mako_mods::HITBOX)
    ));
    assert!(listed(&report, "MINIMAP", Reason::NotAllowed));
    assert!(listed(&report, "SOME_NEW_MOD", Reason::NoMakoMod));
    assert!(listed(
        &report,
        "LIGHTING",
        Reason::NeedsCheck(mako_mods::FULLBRIGHT)
    ));
    for hidden in ["OFF_MOD", "KEYSTROKE_KEY_W", "ARMORSTATUS_HELMET_CHILD"] {
        assert!(
            !report.unmapped.iter().any(|u| u.item == hidden),
            "{hidden}"
        );
    }
}

#[test]
fn lunar_options_and_mod_keys_are_converted() {
    let tmp = TempDir::new();
    lunar_fixture(&tmp, "{}");
    tmp.write(
        ".lunarclient/profiles/1.8/options.txt",
        "fov:90.0\nkey_key.forward:key.keyboard.w\nkey_key.attack:key.mouse.left\nrenderDistance:10\n",
    );
    tmp.write(
        ".lunarclient/profiles/1.8/optionsLC.txt",
        r#"{"fov":"100.0","key_key.jump":"key.keyboard.space","key_Zoom Key":"key.keyboard.z","key_Freelook":"key.mouse.4","key_Other Key":"key.keyboard.k","key_Unbound":"key.keyboard.unknown"}"#,
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(
        report.option_lines,
        [
            "fov:100",
            "key_key.forward:17",
            "key_key.attack:-100",
            "renderDistance:10",
            "key_key.jump:57",
        ]
    );
    let zoom = change(&report, mako_mods::ZOOM).unwrap();
    assert_eq!(zoom.enabled, None);
    assert_eq!(
        zoom.settings,
        [("key", SettingValue::Key(KeyBind::single(44)))]
    );
    let freelook = change(&report, mako_mods::FREELOOK).unwrap();
    assert_eq!(
        freelook.settings,
        [("key", SettingValue::Key(KeyBind::single(-97)))]
    );
    assert!(listed(&report, "key_Other Key", Reason::NoEquivalent));
    assert!(!report.unmapped.iter().any(|u| u.item == "key_Unbound"));
}

#[test]
fn oversized_and_broken_files_are_skipped_not_fatal() {
    let tmp = TempDir::new();
    tmp.write(".lunarclient/settings/game/profile_manager.json", PROFILES);
    tmp.write(
        ".lunarclient/settings/game/pvp/mods.json",
        &" ".repeat((1 << 20) + 1),
    );
    tmp.write(".lunarclient/profiles/1.8/optionsLC.txt", "{oops");
    tmp.write(".lunarclient/profiles/1.8/options.txt", "fov:80\n");
    let report = run(&tmp, Client::Lunar);
    assert!(report.mod_changes.is_empty());
    assert!(listed(
        &report,
        "settings/game/pvp/mods.json",
        Reason::TooLarge
    ));
    assert!(listed(
        &report,
        "profiles/1.8/optionsLC.txt",
        Reason::BadFormat
    ));
    assert_eq!(report.option_lines, ["fov:80"]);

    let broken = TempDir::new();
    broken.write(
        ".lunarclient/settings/game/profile_manager.json",
        "not json",
    );
    let report = run(&broken, Client::Lunar);
    assert_eq!(report.profile, None);
    assert!(listed(
        &report,
        "settings/game/profile_manager.json",
        Reason::BadFormat
    ));
}

#[test]
fn a_bad_profile_name_never_leaves_the_game_folder() {
    let tmp = TempDir::new();
    tmp.write(
        ".lunarclient/settings/game/profile_manager.json",
        r#"[{"name":"../../..","active":true}]"#,
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(report.profile, None);
    assert!(report.mod_changes.is_empty());
}

fn dawn_fixture(tmp: &TempDir, id: &str) {
    dawn_profile(tmp, id, "1.8.9");
    let game = format!(".dawn/profiles/{id}/.minecraft");
    tmp.write(
        &format!("{game}/feather/configuration/current.profile"),
        "fight\n",
    );
    tmp.write(
        &format!("{game}/feather/configuration/profiles/fight.json"),
        r#"{
            "fps":{"enabled":"true","hudAnchor":"top_right","hudRelativeX":"-10","hudRelativeY":"4","hudScale":"1.5"},
            "keystrokes":{"enabled":"false","keyOpenGui":"74","name":"x"},
            "reachDisplay":{"enabled":"true"},
            "hitbox":{"enabled":"true"},
            "perspective":{"enabled":"true"},
            "toggleSprint":{"enabled":"true"},
            "weirdMod":{"enabled":"true"},
            "cps":{"hudAnchor":"nowhere","hudRelativeX":"1","hudRelativeY":"1"}
        }"#,
    );
    tmp.write(
        &format!("{game}/feather/mc_options_v2.txt"),
        "version:4671\nfov:90\nkey_key.forward:key.keyboard.up\nkey_key.jump:57\n",
    );
}

#[test]
fn dawn_reads_string_values_from_the_selected_profile() {
    let tmp = TempDir::new();
    dawn_fixture(&tmp, "p1");
    let install = find(&tmp, Client::Dawn);
    assert_eq!(install.game_dir, tmp.path(".dawn/profiles/p1/.minecraft"));
    let report = import(&install);
    let fps = change(&report, mako_mods::FPS).unwrap();
    assert_eq!(fps.enabled, Some(true));
    let placement = fps.placement.unwrap();
    assert!(near(placement.x, (389.0 - 2.0) / 395.0));
    assert!(near(placement.y, (4.0 - 2.0) / 245.0));
    assert_eq!(placement.scale, 1.5);
    assert_eq!(
        change(&report, mako_mods::KEYSTROKES).unwrap().enabled,
        Some(false)
    );
    assert!(change(&report, mako_mods::CPS).is_none());
    assert!(change(&report, mako_mods::TOGGLE_SPRINT).is_some());
    assert!(change(&report, mako_mods::FREELOOK).is_none());
    assert!(listed(&report, "reachDisplay", Reason::NotAllowed));
    assert!(listed(
        &report,
        "hitbox",
        Reason::NeedsCheck(mako_mods::HITBOX)
    ));
    assert!(listed(
        &report,
        "perspective",
        Reason::NeedsCheck(mako_mods::FREELOOK)
    ));
    assert!(listed(
        &report,
        "toggleSprint",
        Reason::NeedsCheck(mako_mods::TOGGLE_SNEAK)
    ));
    assert!(listed(&report, "weirdMod", Reason::NoMakoMod));
    assert!(listed(
        &report,
        "keystrokes.keyOpenGui",
        Reason::KeyCodesUnknown
    ));
    assert_eq!(report.option_lines, ["fov:90", "key_key.forward:200"]);
    assert!(listed(&report, "key_key.jump", Reason::KeyCodesUnknown));
}

#[test]
fn dawn_without_a_current_profile_uses_default() {
    let tmp = TempDir::new();
    dawn_profile(&tmp, "p1", "1.8.9");
    tmp.write(
        ".dawn/profiles/p1/.minecraft/feather/configuration/profiles/default.json",
        r#"{"ping":{"enabled":"true"}}"#,
    );
    let report = run(&tmp, Client::Dawn);
    assert_eq!(
        change(&report, mako_mods::PING).unwrap().enabled,
        Some(true)
    );
}

fn dawn_profile(tmp: &TempDir, id: &str, version: &str) {
    tmp.write(
        &format!(".dawn/profiles/{id}/profile.json"),
        &json!({
            "schemaVersion": 3,
            "profile": {
                "id": id,
                "kind": "Custom",
                "name": id,
                "minecraftVersion": version,
                "loader": {"kind": "Fabric", "version": "0.16.14"}
            }
        })
        .to_string(),
    );
}

#[test]
fn dawn_top_level_version_is_still_read() {
    let tmp = TempDir::new();
    tmp.write(
        ".dawn/profiles/old/profile.json",
        r#"{"minecraftVersion":"1.8.9"}"#,
    );
    let install = find(&tmp, Client::Dawn);
    assert_eq!(install.minecraft_version.as_deref(), Some("1.8.9"));
}

#[test]
fn dawn_prefers_a_1_8_9_profile_even_when_a_newer_one_exists() {
    let tmp = TempDir::new();
    dawn_profile(&tmp, "a-old", "1.8.9");
    dawn_profile(&tmp, "z-new", "1.21.11");
    let install = find(&tmp, Client::Dawn);
    assert_eq!(install.profile.as_deref(), Some("a-old"));
    assert_eq!(install.minecraft_version.as_deref(), Some("1.8.9"));
    assert_eq!(
        install.game_dir,
        tmp.path(".dawn/profiles/a-old/.minecraft")
    );
    tmp.write(
        ".dawn/profiles/a-old/.minecraft/feather/configuration/profiles/default.json",
        r#"{"fps":{"enabled":"true"}}"#,
    );
    tmp.write(
        ".dawn/profiles/a-old/.minecraft/feather/mc_options_v2.txt",
        "key_key.forward:key.keyboard.w\n",
    );
    let report = import(&install);
    assert_eq!(report.profile.as_deref(), Some("a-old"));
    assert_eq!(report.option_lines, ["key_key.forward:17"]);
    assert!(change(&report, mako_mods::FPS).is_some());
}

#[test]
fn dawn_other_versions_import_video_and_mods_but_no_key_binds() {
    let tmp = TempDir::new();
    dawn_profile(&tmp, "only", "1.21.11");
    tmp.write(
        ".dawn/profiles/only/.minecraft/feather/configuration/profiles/default.json",
        r#"{"cps":{"enabled":"true"}}"#,
    );
    tmp.write(
        ".dawn/profiles/only/.minecraft/options.txt",
        "fov:80\nkey_key.forward:key.keyboard.w\n",
    );
    let report = run(&tmp, Client::Dawn);
    assert_eq!(report.option_lines, ["fov:80"]);
    assert!(listed(&report, "key binds", Reason::KeyBindsSkipped));
    assert_eq!(change(&report, mako_mods::CPS).unwrap().enabled, Some(true));
}

fn dawn_synced_profile(tmp: &TempDir, id: &str, version: &str, membership: serde_json::Value) {
    tmp.write(
        &format!(".dawn/profiles/{id}/profile.json"),
        &json!({
            "schemaVersion": 4,
            "profile": {
                "id": id,
                "kind": "Custom",
                "name": "Dawn",
                "minecraftVersion": version,
                "loader": {"kind": "Fabric", "version": "0.20.1"},
                "settings": {"tags": [], "autoSyncMembership": membership}
            }
        })
        .to_string(),
    );
}

const DAWN_GROUP: &str = ".dawn/auto-sync/groups/default";

#[test]
fn dawn_auto_sync_profiles_read_the_shared_group_folder() {
    let tmp = TempDir::new();
    let member = json!({"kind": "Member", "groupId": "default"});
    dawn_synced_profile(&tmp, "dawn-performance", "26.4.1", member);
    tmp.write(
        ".dawn/profiles/dawn-performance/private-game-content/options.txt",
        "fov:1.0\n",
    );
    tmp.write(
        &format!("{DAWN_GROUP}/feather/configuration/current.profile"),
        "default",
    );
    tmp.write(
        &format!("{DAWN_GROUP}/feather/configuration/profiles/default.json"),
        r#"{
            "**SelectedPresets**":{"module":{"id":"default","version":1,"fallback":false}},
            "fps":{"**ArbitraryData**":{},"enabled":"true"},
            "cps":{"**ArbitraryData**":{}},
            "ping":{"**ArbitraryData**":{},"hudRelativeY":"-3.0","hudAnchor":"bottom_center","hudRelativeX":"-160.0"}
        }"#,
    );
    tmp.write(
        &format!("{DAWN_GROUP}/feather/mc_options_v2.txt"),
        "version:5141\nfov:0.5\nkey_key.forward:key.keyboard.w\nsoundCategory_master:0.5\n",
    );
    tmp.write_bytes(&format!("{DAWN_GROUP}/servers.dat"), &hypixel_servers());
    let install = find(&tmp, Client::Dawn);
    assert_eq!(install.game_dir, tmp.path(DAWN_GROUP));
    let report = import(&install);
    assert_eq!(report.profile.as_deref(), Some("dawn-performance"));
    assert_eq!(report.option_lines, ["fov:90"]);
    assert_eq!(report.sounds, [("master".to_string(), 0.5)]);
    assert!(!report.servers.is_empty());
    assert_eq!(change(&report, mako_mods::FPS).unwrap().enabled, Some(true));
    assert!(change(&report, mako_mods::CPS).is_none());
    let ping = change(&report, mako_mods::PING).unwrap();
    assert_eq!(ping.enabled, None);
    assert!(ping.placement.is_some());
}

#[test]
fn dawn_launcher_options_never_replace_the_options_of_the_game() {
    let tmp = TempDir::new();
    let member = json!({"kind": "Member", "groupId": "default"});
    dawn_synced_profile(&tmp, "p1", "1.8.9", member);
    let game = format!("{DAWN_GROUP}/feather/mc_options_v2.txt");
    let launcher = format!("{DAWN_GROUP}/options.txt");
    tmp.write(&launcher, "renderDistance:2\n");
    assert_eq!(run(&tmp, Client::Dawn).option_lines, ["renderDistance:2"]);
    tmp.write(
        &game,
        "version:5141\nrenderDistance:12\nkey_key.forward:key.keyboard.w\n",
    );
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    tmp.set_modified(&game, old);
    tmp.set_modified(&launcher, old + Duration::from_secs(1000));
    assert_eq!(
        run(&tmp, Client::Dawn).option_lines,
        ["renderDistance:12", "key_key.forward:17"]
    );
}

#[test]
fn dawn_uses_the_profile_folder_without_a_usable_group() {
    for membership in [
        json!({"kind": "Member", "groupId": "missing"}),
        json!({"kind": "Member", "groupId": "../default"}),
        json!({"kind": "Independent", "groupId": "default"}),
        json!(null),
    ] {
        let tmp = TempDir::new();
        tmp.write(&format!("{DAWN_GROUP}/options.txt"), "fov:80\n");
        dawn_synced_profile(&tmp, "p1", "1.8.9", membership.clone());
        assert_eq!(
            find(&tmp, Client::Dawn).game_dir,
            tmp.path(".dawn/profiles/p1/.minecraft"),
            "{membership}"
        );
    }
}

fn hypixel_servers() -> Vec<u8> {
    nbt::write::servers(&[
        &[
            ("name", Some("Hypixel"), None),
            ("ip", Some("mc.hypixel.net"), None),
            ("acceptTextures", None, Some(1)),
        ],
        &[
            ("name", Some("Minemen"), None),
            ("ip", Some("minemen.club"), None),
        ],
    ])
}

const MODERN_OPTIONS: &str = "version:3953\nfov:0.5\nguiScale:2\nmouseSensitivity:0.25\n\
    soundCategory_master:0.4\nsoundCategory_music:0.0\nsoundCategory_voice:1.0\n\
    resourcePacks:[\"vanilla\",\"file/Low.zip\",\"file/High\"]\nkey_key.jump:key.keyboard.space\n";

#[test]
fn badlion_reads_the_game_folder_it_plays_in() {
    let tmp = TempDir::new();
    tmp.write(".minecraft/bac/settings.txt", "anything");
    tmp.write(
        ".minecraft/options.txt",
        "fov:85.0\nguiScale:3\nsoundCategory_master:0.5\nresourcePacks:[\"Top.zip\",\"Base\"]\n",
    );
    tmp.write_bytes(".minecraft/servers.dat", &hypixel_servers());
    let install = find(&tmp, Client::Badlion);
    assert_eq!(install.support, Support::Supported);
    assert_eq!(install.game_dir, tmp.path(".minecraft"));
    let report = import(&install);
    assert_eq!(
        report.option_lines,
        [
            "fov:85",
            "guiScale:3",
            "resourcePacks:[\"Top.zip\",\"Base\"]"
        ]
    );
    assert_eq!(report.sounds, [("master".to_string(), 0.5)]);
    assert_eq!(
        report
            .servers
            .iter()
            .map(|server| server.address.as_str())
            .collect::<Vec<_>>(),
        ["mc.hypixel.net", "minemen.club"]
    );
    assert_eq!(report.servers[0].accept_textures, Some(true));
    assert!(listed(
        &report,
        "Badlion Client mod settings",
        Reason::NotSupportedYet
    ));
}

#[test]
fn badlion_markers_on_both_systems_are_found() {
    for marker in [".badlion/x", "Badlion Client/x"] {
        let tmp = TempDir::new();
        tmp.write(marker, "");
        assert_eq!(find(&tmp, Client::Badlion).game_dir, tmp.path(".minecraft"));
    }
}

#[test]
fn labymod_reads_modern_options_and_servers() {
    for folder in ["LabyMod", "labymod-neo"] {
        let tmp = TempDir::new();
        tmp.write(&format!(".minecraft/{folder}/configs/settings.json"), "{}");
        tmp.write(".minecraft/options.txt", MODERN_OPTIONS);
        tmp.write_bytes(".minecraft/servers.dat", &hypixel_servers());
        let report = run(&tmp, Client::Labymod);
        assert_eq!(
            report.option_lines,
            [
                "fov:90",
                "guiScale:2",
                "mouseSensitivity:0.25",
                "resourcePacks:[\"High\",\"Low.zip\"]",
                "key_key.jump:57"
            ]
        );
        assert_eq!(
            report.sounds,
            [("master".to_string(), 0.4), ("music".to_string(), 0.0)]
        );
        assert_eq!(report.servers.len(), 2);
        assert!(listed(&report, "soundCategory_voice", Reason::NoEquivalent));
        assert!(listed(
            &report,
            "LabyMod mod settings",
            Reason::NotSupportedYet
        ));
    }
}

#[test]
fn a_broken_servers_dat_is_reported_and_the_rest_still_imports() {
    let tmp = TempDir::new();
    tmp.write(".minecraft/options.txt", "fov:70\n");
    tmp.write_bytes(".minecraft/servers.dat", &[0x1f, 0x8b, 8, 0, 0]);
    let report = run(&tmp, Client::Vanilla);
    assert_eq!(report.option_lines, ["fov:70"]);
    assert!(report.servers.is_empty());
    assert!(listed(&report, "servers.dat", Reason::BadFormat));
}

#[test]
fn lunar_servers_come_from_its_profile_then_the_shared_folder() {
    let tmp = TempDir::new();
    tmp.write(".lunarclient/settings/game/profile_manager.json", "[]");
    tmp.write(
        ".lunarclient/profiles/1.8/options.txt",
        "soundCategory_weather:0.2\n",
    );
    tmp.write_bytes(".minecraft/servers.dat", &hypixel_servers());
    let report = run(&tmp, Client::Lunar);
    assert_eq!(report.sounds, [("weather".to_string(), 0.2)]);
    assert_eq!(report.servers.len(), 2);
    tmp.write_bytes(
        ".lunarclient/profiles/1.8/servers.dat",
        &nbt::write::servers(&[&[("ip", Some("lunar.gg"), None)]]),
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(report.servers.len(), 1);
    assert_eq!(report.servers[0].address, "lunar.gg");
}

#[test]
fn dawn_reads_sounds_and_servers_from_its_game_folder() {
    let tmp = TempDir::new();
    dawn_profile(&tmp, "p1", "1.8.9");
    tmp.write(
        ".dawn/profiles/p1/.minecraft/feather/mc_options_v2.txt",
        "soundCategory_hostile:0.6\nresourcePacks:[\"vanilla\",\"file/Pack.zip\"]\n",
    );
    tmp.write_bytes(
        ".dawn/profiles/p1/.minecraft/servers.dat",
        &hypixel_servers(),
    );
    let report = run(&tmp, Client::Dawn);
    assert_eq!(report.option_lines, ["resourcePacks:[\"Pack.zip\"]"]);
    assert_eq!(report.sounds, [("hostile".to_string(), 0.6)]);
    assert_eq!(report.servers.len(), 2);
}

#[test]
fn vanilla_options_keep_lwjgl2_codes_and_convert_names() {
    let tmp = TempDir::new();
    tmp.write(
        ".minecraft/options.txt",
        "fov:90.0\nkey_key.jump:57\nkey_key.sneak:54\nkey_key.chat:key.keyboard.t\nrenderDistance:8\nunknown:1\n",
    );
    let report = run(&tmp, Client::Vanilla);
    assert_eq!(
        report.option_lines,
        [
            "fov:90",
            "key_key.jump:57",
            "key_key.chat:20",
            "renderDistance:8"
        ]
    );
    assert!(listed(&report, "key_key.sneak", Reason::ReservedKey));
    assert!(report.mod_changes.is_empty());
}

#[test]
fn detect_finds_every_client_in_a_fixed_order() {
    let tmp = TempDir::new();
    assert!(detect(&tmp.env()).is_empty());
    assert!(detect(&Env::default()).is_empty());
    tmp.write(".lunarclient/settings/game/profile_manager.json", "[]");
    dawn_profile(&tmp, "p1", "1.8.9");
    tmp.write(".minecraft/bac/x.txt", "");
    tmp.write(".minecraft/LabyMod/x.txt", "");
    tmp.write(".minecraft/options.txt", "fov:70\n");
    let clients: Vec<Client> = detect(&tmp.env())
        .iter()
        .map(|install| install.client)
        .collect();
    assert_eq!(
        clients,
        [
            Client::Lunar,
            Client::Dawn,
            Client::Badlion,
            Client::Labymod,
            Client::Vanilla
        ]
    );
}

#[test]
fn the_vanilla_folder_can_be_overridden() {
    let tmp = TempDir::new();
    tmp.write("custom/options.txt", "fov:70\n");
    let env = Env {
        home: None,
        appdata: None,
        minecraft_dir: Some(tmp.0.join("custom")),
        launcher_minecraft_dir: None,
    };
    let found = detect(&env);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].client, Client::Vanilla);
}

#[test]
fn the_vanilla_folder_is_the_first_one_with_an_options_file() {
    let tmp = TempDir::new();
    tmp.write("empty/x.txt", "");
    tmp.write("launcher/options.txt", "fov:70\n");
    let env = Env {
        home: Some(tmp.0.join("appdata")),
        appdata: Some(tmp.0.join("appdata")),
        minecraft_dir: Some(tmp.0.join("empty")),
        launcher_minecraft_dir: Some(tmp.0.join("launcher")),
    };
    let found = detect(&env);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].game_dir, tmp.0.join("launcher"));
    let standard = if cfg!(target_os = "macos") {
        "appdata/Library/Application Support/minecraft"
    } else {
        "appdata/.minecraft"
    };
    tmp.write(&format!("{standard}/options.txt"), "fov:80\n");
    let found = detect(&env);
    assert_eq!(found[0].game_dir, tmp.0.join(standard));
}

#[test]
fn env_reads_the_usual_variables() {
    let env = Env::from_vars(|key| match key {
        "HOME" | "USERPROFILE" => Some("/home/x".into()),
        "APPDATA" => Some("/appdata".into()),
        "MAKO_MINECRAFT_DIR" => Some("".into()),
        _ => None,
    });
    assert_eq!(env.home.as_deref(), Some(std::path::Path::new("/home/x")));
    assert_eq!(
        env.appdata.as_deref(),
        Some(std::path::Path::new("/appdata"))
    );
    assert_eq!(env.minecraft_dir, None);
}

#[test]
fn account_files_are_never_opened() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"FPS":{"enabled":true,"x":1.0,"y":1.0,"position":"topLeft"}}"#,
    );
    tmp.write(".lunarclient/profiles/1.8/options.txt", "fov:80\n");
    dawn_fixture(&tmp, "p1");
    tmp.write(".minecraft/options.txt", "fov:70\n");

    let collect =
        |tmp: &TempDir| -> Vec<ImportReport> { detect(&tmp.env()).iter().map(import).collect() };
    let before = collect(&tmp);
    assert_eq!(before.len(), 3);

    let huge = "x".repeat(3 << 20);
    for path in [
        ".lunarclient/settings/game/accounts.json",
        ".lunarclient/settings/game/pvp/accounts.local.json",
        ".lunarclient/accounts.json",
        ".lunarclient/creds/credentials.json",
        ".dawn/profiles/p1/.minecraft/feather/accounts.json",
        ".dawn/accounts.json",
        ".dawn/profiles/p1/accounts.json",
        ".minecraft/launcher_accounts.json",
        ".minecraft/launcher_accounts_microsoft_store.json",
        ".minecraft/_IAS_ACCOUNTS.json",
    ] {
        tmp.write(path, &huge);
    }
    assert_eq!(collect(&tmp), before);
}

const LEGACY_OPTIONS: &str = "fov:0.625\nguiScale:2\nrenderDistance:64\nmaxFps:260\n\
    soundCategory_master:0.5\nkey_key.forward:17\nkey_key.sprint:29\nkey_key.attack:-100\n\
    key_of.key.zoom:46\nkey_Waypoint Menu:50\nkey_Mod Menu:54\nkey_Sprint Keybind:0\n\
    resourcePacks:[\"Top.zip\",\"Bottom.zip\"]\n";

fn key_setting(report: &ImportReport, id: &str) -> Option<SettingValue> {
    change(report, id)?
        .settings
        .iter()
        .find(|(key, _)| *key == "key")
        .map(|(_, value)| *value)
}

fn launcher_game_folder(tmp: &TempDir, folder: &str) {
    let path = tmp.0.join(folder);
    tmp.write(
        ".lunarclient/settings/launcher.json",
        &json!({"settings": {"gameDirectory": path.to_str().unwrap()}}).to_string(),
    );
}

#[test]
fn lunar_reads_the_game_folder_named_in_the_launcher_settings() {
    let tmp = TempDir::new();
    launcher_game_folder(&tmp, "custom game");
    tmp.write("custom game/options.txt", LEGACY_OPTIONS);
    tmp.write(
        "custom game/optionsLC.txt",
        r#"{"key_Freelook":"19","lastLaunchedVersion":"v1_8"}"#,
    );
    tmp.write_bytes("custom game/servers.dat", &hypixel_servers());
    tmp.write(
        ".lunarclient/profiles/1.8/options.txt",
        "version:4790\nguiScale:0\nfov:0.0\nkey_key.forward:key.keyboard.w\n",
    );
    tmp.write_bytes(
        ".minecraft/servers.dat",
        &nbt::write::servers(&[&[("ip", Some("old.example"), None)]]),
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(
        report.option_lines,
        [
            "fov:95",
            "guiScale:2",
            "renderDistance:64",
            "maxFps:260",
            "key_key.forward:17",
            "key_key.sprint:29",
            "key_key.attack:-100",
            "resourcePacks:[\"Top.zip\",\"Bottom.zip\"]",
        ]
    );
    assert_eq!(report.sounds, [("master".to_string(), 0.5)]);
    let addresses: Vec<&str> = report
        .servers
        .iter()
        .map(|server| server.address.as_str())
        .collect();
    assert_eq!(addresses, ["mc.hypixel.net", "minemen.club"]);
}

#[test]
fn lunar_mod_keys_accept_legacy_key_codes() {
    let tmp = TempDir::new();
    launcher_game_folder(&tmp, "game");
    tmp.write("game/options.txt", LEGACY_OPTIONS);
    tmp.write(
        "game/optionsLC.txt",
        r#"{"key_Freelook":"19","key_Zoom Key":"key.keyboard.z","lastLaunchedVersion":"v1_8"}"#,
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(
        key_setting(&report, mako_mods::ZOOM),
        Some(SettingValue::Key(KeyBind::single(44)))
    );
    assert_eq!(
        key_setting(&report, mako_mods::FREELOOK),
        Some(SettingValue::Key(KeyBind::single(19)))
    );
    assert_eq!(
        key_setting(&report, mako_mods::WAYPOINTS),
        Some(SettingValue::Key(KeyBind::single(50)))
    );
    assert!(listed(&report, "key_Mod Menu", Reason::NoEquivalent));
    assert!(
        !report
            .unmapped
            .iter()
            .any(|u| u.item == "key_Sprint Keybind")
    );
}

#[test]
fn lunar_optifine_zoom_key_is_used_when_lunar_has_none() {
    let tmp = TempDir::new();
    tmp.write(".lunarclient/settings/game/profile_manager.json", "[]");
    tmp.write(
        ".lunarclient/profiles/1.8/options.txt",
        "key_of.key.zoom:46\n",
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(
        key_setting(&report, mako_mods::ZOOM),
        Some(SettingValue::Key(KeyBind::single(46)))
    );
}

#[test]
fn lunar_numeric_key_codes_are_ignored_in_modern_option_files() {
    let tmp = TempDir::new();
    tmp.write(
        ".lunarclient/profiles/1.8/options.txt",
        "version:4790\nkey_key.jump:57\nkey_key.forward:key.keyboard.w\n",
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(report.option_lines, ["key_key.forward:17"]);
    assert!(listed(&report, "key_key.jump", Reason::KeyCodesUnknown));
}

#[test]
fn lunar_without_launcher_settings_uses_the_freshest_options_folder() {
    let tmp = TempDir::new();
    tmp.write(".lunarclient/settings/game/profile_manager.json", "[]");
    tmp.write(".lunarclient/profiles/1.8/options.txt", "guiScale:1\n");
    tmp.write(".minecraft/options.txt", "guiScale:3\n");
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let new = old + Duration::from_secs(1000);
    tmp.set_modified(".lunarclient/profiles/1.8/options.txt", old);
    tmp.set_modified(".minecraft/options.txt", new);
    assert_eq!(run(&tmp, Client::Lunar).option_lines, ["guiScale:3"]);
    tmp.set_modified(
        ".lunarclient/profiles/1.8/options.txt",
        new + Duration::from_secs(1000),
    );
    assert_eq!(run(&tmp, Client::Lunar).option_lines, ["guiScale:1"]);
}

#[test]
fn lunar_launcher_game_folder_wins_even_when_another_folder_is_newer() {
    let tmp = TempDir::new();
    launcher_game_folder(&tmp, "game");
    tmp.write("game/options.txt", "guiScale:2\n");
    tmp.write(".minecraft/options.txt", "guiScale:3\n");
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    tmp.set_modified("game/options.txt", old);
    tmp.set_modified(".minecraft/options.txt", old + Duration::from_secs(1000));
    assert_eq!(run(&tmp, Client::Lunar).option_lines, ["guiScale:2"]);
}

#[test]
fn lunar_launcher_settings_that_are_unusable_fall_back_to_the_profile_folder() {
    for launcher in [
        r#"{"settings":{"gameDirectory":"relative/path"}}"#,
        r#"{"settings":{"gameDirectory":5}}"#,
        r#"{"settings":{}}"#,
    ] {
        let tmp = TempDir::new();
        tmp.write(".lunarclient/settings/launcher.json", launcher);
        tmp.write(".lunarclient/profiles/1.8/options.txt", "guiScale:1\n");
        assert_eq!(run(&tmp, Client::Lunar).option_lines, ["guiScale:1"]);
    }
}

#[test]
fn lunar_profile_mod_keys_override_the_options_file_and_ignore_unbound_ones() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"ZOOM":{"options":{"zoomKeybind":"KEY_Z"}},
            "FREELOOK":{"options":{"freelook":"KEY_NONE"}},
            "WAYPOINTS":{"options":{"addWaypoint":"KEY_N"}}}"#,
    );
    tmp.write(
        ".lunarclient/profiles/1.8/optionsLC.txt",
        r#"{"key_Zoom Key":"key.keyboard.c","key_Freelook":"key.keyboard.left.alt"}"#,
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(
        key_setting(&report, mako_mods::ZOOM),
        Some(SettingValue::Key(KeyBind::single(44)))
    );
    assert_eq!(
        key_setting(&report, mako_mods::FREELOOK),
        Some(SettingValue::Key(KeyBind::single(56)))
    );
    assert_eq!(key_setting(&report, mako_mods::WAYPOINTS), None);
}

#[test]
fn lunar_own_controls_are_listed_when_bound() {
    let tmp = TempDir::new();
    lunar_fixture(&tmp, "{}");
    tmp.write(
        ".lunarclient/settings/game/pvp/controls.json",
        r#"{"emoteWheelKeybind":"KEY_G","toggleChat":"KEY_NONE","toggleChatShift":false,"addWaypoint":"KEY_NONE"}"#,
    );
    let report = run(&tmp, Client::Lunar);
    assert!(listed(&report, "emoteWheelKeybind", Reason::NoEquivalent));
    for quiet in ["toggleChat", "toggleChatShift", "addWaypoint"] {
        assert!(!report.unmapped.iter().any(|u| u.item == quiet), "{quiet}");
    }
}

#[test]
fn toggle_options_turn_on_the_toggle_mods_without_overriding_a_choice_made_in_the_client() {
    let tmp = TempDir::new();
    tmp.write(".lunarclient/settings/game/profile_manager.json", "[]");
    tmp.write(
        ".lunarclient/profiles/1.8/optionsLC.txt",
        r#"{"toggleSprint":"true","toggleCrouch":"true"}"#,
    );
    let report = run(&tmp, Client::Lunar);
    for id in [mako_mods::TOGGLE_SPRINT, mako_mods::TOGGLE_SNEAK] {
        assert_eq!(change(&report, id).unwrap().enabled, Some(true), "{id}");
    }

    let tmp = TempDir::new();
    lunar_fixture(&tmp, r#"{"TOGGLE_SNEAK":{"enabled":false}}"#);
    tmp.write(
        ".lunarclient/profiles/1.8/optionsLC.txt",
        r#"{"toggleSprint":"true","toggleCrouch":"false"}"#,
    );
    let report = run(&tmp, Client::Lunar);
    for id in [mako_mods::TOGGLE_SPRINT, mako_mods::TOGGLE_SNEAK] {
        assert_eq!(change(&report, id).unwrap().enabled, Some(false), "{id}");
    }
}

#[test]
fn lunar_hud_scale_comes_from_the_mod_options() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"POTION_EFFECTS":{"enabled":true,"position":"middleLeft","x":2.0,"y":-27.0,
            "options":{"scale":1.5}},
            "PING":{"enabled":true,"position":"topLeft","x":1.0,"y":1.0}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    let scale = |id| change(&report, id).unwrap().placement.unwrap().scale;
    assert_eq!(scale(mako_mods::POTION_STATUS), 1.5);
    assert_eq!(scale(mako_mods::PING), 1.0);
}

#[test]
fn lunar_potion_exclusions_import_into_potion_status_filters() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"POTION_EFFECTS":{"enabled":true,"options":{
            "excludePerm":true,
            "excludeFireRes":true,
            "excludeNightVision":true,
            "excludeSpeed":false
        }}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    let settings = &change(&report, mako_mods::POTION_STATUS).unwrap().settings;
    let get = |key| settings.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    assert_eq!(get("hide_permanent"), Some(SettingValue::Bool(true)));
    assert_eq!(
        get("effect_fire_resistance"),
        Some(SettingValue::Bool(false))
    );
    assert_eq!(get("effect_night_vision"), Some(SettingValue::Bool(false)));
    assert_eq!(get("effect_speed"), Some(SettingValue::Bool(true)));
}

#[test]
fn dawn_reads_the_freshest_of_its_options_file_and_the_game_options() {
    let tmp = TempDir::new();
    dawn_profile(&tmp, "p1", "1.8.9");
    tmp.write(
        ".dawn/profiles/p1/.minecraft/feather/mc_options_v2.txt",
        "version:4671\nguiScale:1\ntoggleSprint:true\n",
    );
    tmp.write(
        ".dawn/profiles/p1/.minecraft/options.txt",
        "guiScale:2\nkey_key.jump:57\n",
    );
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let new = old + Duration::from_secs(1000);
    tmp.set_modified(
        ".dawn/profiles/p1/.minecraft/feather/mc_options_v2.txt",
        old,
    );
    tmp.set_modified(".dawn/profiles/p1/.minecraft/options.txt", new);
    let report = run(&tmp, Client::Dawn);
    assert_eq!(report.option_lines, ["guiScale:2", "key_key.jump:57"]);
    assert!(change(&report, mako_mods::TOGGLE_SPRINT).is_none());
    tmp.set_modified(
        ".dawn/profiles/p1/.minecraft/feather/mc_options_v2.txt",
        new + Duration::from_secs(1000),
    );
    let report = run(&tmp, Client::Dawn);
    assert_eq!(report.option_lines, ["guiScale:1"]);
    assert_eq!(
        change(&report, mako_mods::TOGGLE_SPRINT).unwrap().enabled,
        Some(true)
    );
}

#[test]
fn badlion_gui_scale_above_the_vanilla_steps_is_clamped() {
    let tmp = TempDir::new();
    tmp.write(".minecraft/bac/settings.txt", "anything");
    tmp.write(
        ".minecraft/options.txt",
        "guiScale:5\nrenderDistance:48\nforceUnicodeFont:true\n",
    );
    let report = run(&tmp, Client::Badlion);
    assert_eq!(
        report.option_lines,
        ["guiScale:3", "renderDistance:48", "forceUnicodeFont:true"]
    );
}

fn place_of(report: &ImportReport, id: &str) -> mako_mods::Placement {
    change(report, id).unwrap().placement.unwrap()
}

fn setting_of(report: &ImportReport, id: &str, key: &str) -> Option<SettingValue> {
    change(report, id)?
        .settings
        .iter()
        .find(|(known, _)| *known == key)
        .map(|(_, value)| *value)
}

#[test]
fn lunar_hud_positions_follow_the_gui_scale_of_the_game_options() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"FPS":{"enabled":true,"x":-10.0,"y":10.0,"position":"topRight"}}"#,
    );
    tmp.write(".lunarclient/profiles/1.8/options.txt", "guiScale:2\n");
    let report = run(&tmp, Client::Lunar);
    let p = place_of(&report, mako_mods::FPS);
    assert!(near(p.x, (960.0 - 10.0 - 54.0 - 2.0) / 902.0));
    assert!(near(p.y, (10.0 - 2.0) / 522.0));

    tmp.write(".lunarclient/profiles/1.8/options.txt", "guiScale:9\n");
    let report = run(&tmp, Client::Lunar);
    let p = place_of(&report, mako_mods::FPS);
    assert!(near(p.x, (640.0 - 10.0 - 54.0 - 2.0) / 582.0));
}

#[test]
fn lunar_child_elements_carry_the_position_of_ping_and_toggle_sneak() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"PING":{"enabled":true,"PING_HUD":{"x":70.0,"y":86.0,"position":"topLeft"}},
            "TOGGLE_SNEAK":{"enabled":true,
              "TOGGLE_SNEAK_HUD_CHILD":{"x":-28.0,"y":15.0,"position":"topRight"}}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    let ping = place_of(&report, mako_mods::PING);
    assert!(near(ping.x, (70.0 - 2.0) / 422.0));
    assert!(near(ping.y, (86.0 - 2.0) / 252.0));
    let sprint = place_of(&report, mako_mods::TOGGLE_SPRINT);
    assert!(near(sprint.x, (480.0 - 28.0 - 54.0 - 2.0) / 422.0));
    assert!(near(sprint.y, (15.0 - 2.0) / 252.0));
    let sneak = place_of(&report, mako_mods::TOGGLE_SNEAK);
    assert!(near(sneak.x, sprint.x));
    assert!(near(sneak.y, (15.0 + 14.0 - 2.0) / 252.0));
}

#[test]
fn a_bottom_anchored_toggle_sneak_stacks_upward() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"TOGGLE_SNEAK":{"enabled":true,"TOGGLE_SNEAK_HUD_CHILD":{
              "options":{"iconMode":true},"x":-130.5,"y":-4.0,"position":"bottomCenterLeft"}}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    let sprint = place_of(&report, mako_mods::TOGGLE_SPRINT);
    assert!(near(sprint.x, (240.0 - 130.5 - 54.0 - 2.0) / 422.0));
    assert!(near(sprint.y, (270.0 - 4.0 - 14.0 - 2.0) / 252.0));
    let sneak = place_of(&report, mako_mods::TOGGLE_SNEAK);
    assert!(near(sneak.y, (270.0 - 4.0 - 14.0 - 14.0 - 2.0) / 252.0));
}

#[test]
fn a_mod_with_its_own_position_ignores_the_child_position() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"PING":{"enabled":true,"x":100.0,"y":50.0,"position":"topLeft",
              "PING_HUD":{"x":70.0,"y":86.0,"position":"topLeft"}}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    let p = place_of(&report, mako_mods::PING);
    assert!(near(p.x, (100.0 - 2.0) / 422.0));
    assert!(near(p.y, (50.0 - 2.0) / 252.0));
}

#[test]
fn lunar_armor_rows_place_the_block_from_the_row_on_the_anchored_edge() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"ARMORSTATUS":{"enabled":true,
              "ARMORSTATUS_HELMET_CHILD":{"y":-60.0,"position":"bottomRight"},
              "ARMORSTATUS_BOOTS_CHILD":{"y":-15.0,"position":"bottomRight"}}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    let p = place_of(&report, mako_mods::ARMOR_STATUS);
    assert!(near(p.x, 1.0));
    assert!(near(p.y, (270.0 - 15.0 - 90.0 - 2.0) / 176.0));

    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"ARMORSTATUS":{"enabled":true,
              "ARMORSTATUS_HELMET_CHILD":{"x":5.0,"y":20.0,"position":"topLeft"},
              "ARMORSTATUS_BOOTS_CHILD":{"x":5.0,"y":65.0,"position":"topLeft"}}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    let p = place_of(&report, mako_mods::ARMOR_STATUS);
    assert!(near(p.x, (5.0 - 2.0) / 430.0));
    assert!(near(p.y, (20.0 - 2.0) / 176.0));
}

#[test]
fn a_child_without_a_position_gives_no_placement() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"ARMORSTATUS":{"enabled":true,
              "ARMORSTATUS_HELD_ITEM_CHILD":{"options":{"durabilityPosition":"left"}}}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    assert!(
        change(&report, mako_mods::ARMOR_STATUS)
            .unwrap()
            .placement
            .is_none()
    );
}

#[test]
fn a_child_scale_wins_over_the_parent_scale() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"PING":{"enabled":true,"options":{"scale":2.0},
              "PING_HUD":{"x":1.0,"y":1.0,"position":"topLeft","options":{"scale":"1.5"}}}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(place_of(&report, mako_mods::PING).scale, 1.5);
}

#[test]
fn a_custom_lunar_crosshair_is_decoded_into_the_pixel_grid() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"CROSSHAIR":{"enabled":true,
            "CROSSHAIR_NORMAL":{"options":{"crosshairMode":"crosshairModeCustom"},
                                "customCrosshair":"LCCH-5-hHxCAA=="},
            "CROSSHAIR_ENEMY":{"options":{"crosshairMode":"crosshairModeCustom"},
                               "customCrosshair":"LCCH-1-AQ=="}}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    let crosshair = change(&report, mako_mods::CUSTOM_CROSSHAIR).unwrap();
    assert_eq!(crosshair.enabled, Some(true));
    let pixels = crosshair.crosshair.unwrap();
    let lit: Vec<(usize, usize)> = (0..mako_mods::CROSSHAIR_GRID)
        .flat_map(|y| (0..mako_mods::CROSSHAIR_GRID).map(move |x| (x, y)))
        .filter(|&(x, y)| pixels.is_set(x, y))
        .collect();
    assert_eq!(
        lit,
        [
            (7, 5),
            (7, 6),
            (5, 7),
            (6, 7),
            (7, 7),
            (8, 7),
            (9, 7),
            (7, 8),
            (7, 9)
        ]
    );
}

#[test]
fn a_preset_lunar_crosshair_or_a_broken_code_gives_no_drawing() {
    for normal in [
        r#"{"options":{"crosshairMode":"crosshairModeDefault"},"customCrosshair":"LCCH-5-hHxCAA=="}"#,
        r#"{"customCrosshair":"LCCH-5-hHxCAA=="}"#,
        r#"{"options":{"crosshairMode":"crosshairModeCustom"},"customCrosshair":"LCCH-5-!!"}"#,
        r#"{"options":{"crosshairMode":"crosshairModeCustom"},"customCrosshair":"LCCH-1-AA=="}"#,
    ] {
        let tmp = TempDir::new();
        lunar_fixture(
            &tmp,
            &format!(r#"{{"CROSSHAIR":{{"enabled":true,"CROSSHAIR_NORMAL":{normal}}}}}"#),
        );
        let report = run(&tmp, Client::Lunar);
        let crosshair = change(&report, mako_mods::CUSTOM_CROSSHAIR).unwrap();
        assert_eq!(crosshair.crosshair, None, "{normal}");
    }
}

#[test]
fn lunar_hud_style_options_become_mako_settings() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"FPS":{"enabled":true,"options":{"background":false,
              "backgroundColor":{"value":1543767044,"chroma":false}}},
            "CPS":{"enabled":true,"options":{"rightClick":false,
              "backgroundColor":{"value":1543767044,"chroma":true}}},
            "PING":{"enabled":true,"PING_HUD":{"options":{"background":false}}},
            "COORDINATES":{"enabled":true,"options":{"showDirection":"false"}}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(
        setting_of(&report, mako_mods::FPS, "background"),
        Some(SettingValue::Bool(false))
    );
    assert_eq!(
        setting_of(&report, mako_mods::FPS, "background_color"),
        Some(SettingValue::Color(0x0404_045c))
    );
    assert_eq!(
        setting_of(&report, mako_mods::CPS, "right"),
        Some(SettingValue::Bool(false))
    );
    assert_eq!(
        setting_of(&report, mako_mods::CPS, "background_color"),
        None
    );
    assert_eq!(
        setting_of(&report, mako_mods::PING, "background"),
        Some(SettingValue::Bool(false))
    );
    assert_eq!(
        setting_of(&report, mako_mods::COORDINATES, "facing"),
        Some(SettingValue::Bool(false))
    );
}

#[test]
fn lunar_time_changer_and_block_outline_options_become_mako_settings() {
    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"TIME_CHANGER":{"enabled":true,"options":{"timeChangerTime":"-6000"}},
            "BLOCK_OUTLINE":{"enabled":true,"options":{"blockOutlineWidth":"3.0",
              "blockOutlineColor":{"value":-16733526}}}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(
        setting_of(&report, mako_mods::ENVIRONMENT, "time"),
        Some(SettingValue::Choice(5))
    );
    assert_eq!(
        setting_of(&report, mako_mods::ENVIRONMENT, "custom_time"),
        Some(SettingValue::Number(18_000.0))
    );
    assert_eq!(
        setting_of(&report, mako_mods::BLOCK_OUTLINE, "thickness"),
        Some(SettingValue::Number(3.0))
    );
    assert_eq!(
        setting_of(&report, mako_mods::BLOCK_OUTLINE, "color"),
        Some(SettingValue::Color(0x00aa_aaff))
    );

    let tmp = TempDir::new();
    lunar_fixture(
        &tmp,
        r#"{"TIME_CHANGER":{"enabled":false,"options":{"timeChangerTime":11565}}}"#,
    );
    let report = run(&tmp, Client::Lunar);
    assert_eq!(
        setting_of(&report, mako_mods::ENVIRONMENT, "custom_time"),
        None
    );
}

#[test]
fn dawn_takes_the_profile_that_has_settings_and_the_packs_of_every_profile() {
    let tmp = TempDir::new();
    dawn_profile(&tmp, "a-empty", "1.8.9");
    dawn_profile(&tmp, "b-modern", "1.21.11");
    let game = ".dawn/profiles/b-modern/.minecraft";
    tmp.write(
        &format!("{game}/options.txt"),
        "version:4671\nmouseSensitivity:0.3\nkey_key.forward:key.keyboard.w\n\
         resourcePacks:[\"vanilla\",\"file/New.zip\"]\n",
    );
    tmp.write(&format!("{game}/resourcepacks/New.zip"), "PK");
    tmp.write(
        ".dawn/profiles/a-empty/.minecraft/resourcepacks/Old.zip",
        "PK",
    );
    let report = run(&tmp, Client::Dawn);
    assert_eq!(report.profile.as_deref(), Some("b-modern"));
    assert_eq!(
        report.option_lines,
        ["mouseSensitivity:0.3", "resourcePacks:[\"New.zip\"]"]
    );
    let packs: Vec<_> = report
        .packs
        .iter()
        .map(|pack| (pack.name.as_str(), pack.legacy, pack.modern))
        .collect();
    assert_eq!(packs, [("New.zip", false, true), ("Old.zip", true, false)]);
}

#[test]
fn lunar_with_only_a_newer_profile_still_imports_its_settings_and_packs() {
    let tmp = TempDir::new();
    tmp.write(".lunarclient/settings/game/profile_manager.json", "[]");
    tmp.write(
        ".lunarclient/profiles/1.21/options.txt",
        "version:4671\nfov:0.5\nresourcePacks:[\"file/New.zip\"]\n",
    );
    tmp.write(".lunarclient/profiles/1.21/resourcepacks/New.zip", "PK");
    let report = run(&tmp, Client::Lunar);
    assert_eq!(
        report.option_lines,
        ["fov:90", "resourcePacks:[\"New.zip\"]"]
    );
    assert_eq!(report.packs.len(), 1);
    assert!(report.packs[0].modern && !report.packs[0].legacy);
}

#[test]
fn feather_is_read_from_the_game_folder_it_uses() {
    let tmp = TempDir::new();
    tmp.write(".minecraft/options.txt", "fov:70\nkey_key.jump:57\n");
    tmp.write(
        ".minecraft/feather/configuration/profiles/default.json",
        r#"{"cps":{"enabled":"true"}}"#,
    );
    let report = run(&tmp, Client::Feather);
    assert_eq!(report.option_lines, ["fov:70", "key_key.jump:57"]);
    assert_eq!(change(&report, mako_mods::CPS).unwrap().enabled, Some(true));
}
