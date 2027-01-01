use std::time::{Duration, UNIX_EPOCH};

use mako_mods::{ModConfig, Placement};

use crate::apply::apply_live_at;
use crate::saved::SavedFiles;
use crate::testutil::TempDir;
use crate::{
    Client, ImportReport, ItemValue, ModChange, Player, list_backups, preview_live, undo, undo_live,
};

fn player() -> Player {
    Player {
        uuid: None,
        name: "MakoDev".into(),
    }
}

fn sample() -> ImportReport {
    ImportReport {
        client: Client::Lunar,
        profile: Some("pvp".into()),
        minecraft_version: None,
        option_lines: vec!["fov:95".into(), "gamma:1".into()],
        sounds: Vec::new(),
        servers: Vec::new(),
        mod_changes: vec![ModChange {
            id: mako_mods::FPS,
            enabled: Some(true),
            placement: Some(Placement {
                x: 0.25,
                y: 0.5,
                scale: 1.5,
            }),
            crosshair: None,
            settings: Vec::new(),
        }],
        unmapped: Vec::new(),
        packs: Vec::new(),
        pack_dirs: Default::default(),
    }
}

const MEMORY: &str = "fov:70\nrenderDistance:12\n";

#[test]
fn live_apply_changes_memory_and_backs_up_the_memory_state() {
    let tmp = TempDir::new();
    tmp.write("options.txt", "fov:60\n");
    let config = ModConfig::default();
    let plan = preview_live(&sample(), MEMORY, &config, &SavedFiles::default());
    let fov = plan.item("option:fov").unwrap();
    assert_eq!(
        fov.current,
        Some(ItemValue::Text {
            text: "70".into(),
            shown: "70°".into()
        })
    );
    let at = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let live = apply_live_at(
        &plan,
        &tmp.0,
        &player(),
        MEMORY,
        &config,
        &SavedFiles::default(),
        at,
    )
    .unwrap();
    let options = live.options.unwrap();
    assert!(options.contains("fov:95") && options.contains("renderDistance:12"));
    let new_config = live.config.unwrap();
    assert!(new_config.enabled(mako_mods::FPS));
    assert!(new_config.placement(mako_mods::FPS).is_some());
    let backup = live.applied.backup.unwrap();
    assert_eq!(backup.files, ["options.txt", "mods/offline-MakoDev.json"]);
    assert_eq!(
        std::fs::read_to_string(tmp.0.join("options.txt")).unwrap(),
        "fov:60\n"
    );
    assert!(!tmp.0.join("mods").join("offline-MakoDev.json").exists());
    assert_eq!(list_backups(&tmp.0).unwrap(), std::slice::from_ref(&backup));

    std::fs::write(tmp.0.join("options.txt"), &options).unwrap();
    std::fs::create_dir_all(tmp.0.join("mods")).unwrap();
    std::fs::write(
        tmp.0.join("mods").join("offline-MakoDev.json"),
        new_config.to_json(),
    )
    .unwrap();
    let restored = undo_live(&tmp.0, &backup.id, &player()).unwrap();
    assert_eq!(restored.options, MEMORY);
    assert_eq!(restored.config, ModConfig::default());
    assert!(!tmp.0.join("mods").join("offline-MakoDev.json").exists());
    assert!(list_backups(&tmp.0).unwrap().is_empty());
}

#[test]
fn live_apply_with_nothing_new_makes_no_backup() {
    let tmp = TempDir::new();
    let config = ModConfig::default();
    let plan = preview_live(&sample(), MEMORY, &config, &SavedFiles::default());
    let at = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let first = apply_live_at(
        &plan,
        &tmp.0,
        &player(),
        MEMORY,
        &config,
        &SavedFiles::default(),
        at,
    )
    .unwrap();
    let options = first.options.unwrap();
    let config = first.config.unwrap();
    let again = preview_live(&sample(), &options, &config, &SavedFiles::default());
    assert_eq!(again.pending().count(), 0);
    let second = apply_live_at(
        &again,
        &tmp.0,
        &player(),
        &options,
        &config,
        &SavedFiles::default(),
        at,
    )
    .unwrap();
    assert_eq!(second.applied.backup, None);
    assert_eq!(second.options, None);
    assert_eq!(second.config, None);
    assert_eq!(list_backups(&tmp.0).unwrap().len(), 1);
}

#[test]
fn live_undo_cannot_restore_another_players_mod_settings() {
    let tmp = TempDir::new();
    tmp.write("options.txt", "fov:60\n");
    let config = ModConfig::default();
    let plan = preview_live(&sample(), MEMORY, &config, &SavedFiles::default());
    let at = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let live = apply_live_at(
        &plan,
        &tmp.0,
        &player(),
        MEMORY,
        &config,
        &SavedFiles::default(),
        at,
    )
    .unwrap();
    let backup = live.applied.backup.unwrap();
    let other = Player {
        uuid: None,
        name: "Other".into(),
    };
    assert!(matches!(
        undo_live(&tmp.0, &backup.id, &other),
        Err(crate::ApplyError::OtherPlayer)
    ));
    assert_eq!(list_backups(&tmp.0).unwrap(), [backup]);
    assert_eq!(
        std::fs::read_to_string(tmp.0.join("options.txt")).unwrap(),
        "fov:60\n"
    );
}

#[test]
fn a_live_backup_can_be_undone_from_the_launcher() {
    let tmp = TempDir::new();
    tmp.write("options.txt", "fov:60\n");
    let config = ModConfig::default();
    let plan = preview_live(&sample(), MEMORY, &config, &SavedFiles::default());
    let at = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let live = apply_live_at(
        &plan,
        &tmp.0,
        &player(),
        MEMORY,
        &config,
        &SavedFiles::default(),
        at,
    )
    .unwrap();
    std::fs::write(tmp.0.join("options.txt"), live.options.unwrap()).unwrap();
    let backup = live.applied.backup.unwrap();
    undo(&tmp.0, &backup.id, false).unwrap();
    assert_eq!(
        std::fs::read_to_string(tmp.0.join("options.txt")).unwrap(),
        MEMORY
    );
}

#[test]
fn live_apply_needs_an_absolute_folder() {
    let config = ModConfig::default();
    let plan = preview_live(&sample(), MEMORY, &config, &SavedFiles::default());
    let at = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    assert!(
        apply_live_at(
            &plan,
            std::path::Path::new("relative"),
            &player(),
            MEMORY,
            &config,
            &SavedFiles::default(),
            at
        )
        .is_err()
    );
}
