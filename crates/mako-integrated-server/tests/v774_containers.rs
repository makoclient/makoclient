#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use mako_integrated_server::v774::{
    FlatBlocks, ItemPatch, LocalServer, SavedBlockEntityV774, SavedItemV774, SavedSlotV774,
    SavesV774, ServerConfig, WorldTypeV774, read_block_entities, write_block_entities,
};
use mako_integrated_server::{GameMode, now_ms};
use mako_world_v774::{BlockRegistry, ItemRegistry};

const BLOCKS_REPORT: &[u8] = br#"{
    "minecraft:air": {"states": [{"id": 0, "default": true}]},
    "minecraft:stone": {"states": [{"id": 1, "default": true}]}
}"#;
const ITEMS_REPORT: &[u8] = br#"{"minecraft:dirt": {}, "minecraft:coal": {}}"#;

fn slot(index: i64, item: &str, count: i64) -> SavedSlotV774 {
    SavedSlotV774 {
        slot: index,
        stack: SavedItemV774 {
            item: item.into(),
            count,
            patch: ItemPatch::default(),
        },
    }
}

#[test]
fn chest_and_furnace_contents_survive_loading_and_saving_a_world() {
    let temp = tempfile::tempdir().unwrap();
    let saves = SavesV774::new(Some(temp.path().join("saves-1.21.11")));
    let (folder, _) = saves
        .create(
            "Containers",
            0,
            GameMode::Survival,
            WorldTypeV774::Flat,
            now_ms(),
        )
        .unwrap();
    let dir = saves.dir(&folder).unwrap();
    let chest = SavedBlockEntityV774 {
        position: [3, -60, 4],
        kind: "chest".into(),
        slots: vec![slot(0, "minecraft:dirt", 64), slot(26, "minecraft:coal", 3)],
        ..SavedBlockEntityV774::default()
    };
    let furnace = SavedBlockEntityV774 {
        position: [-5, -60, 2],
        kind: "furnace".into(),
        slots: vec![slot(1, "minecraft:coal", 7)],
        burn_left: 900,
        burn_total: 1600,
        cook: 42,
        cook_total: 200,
    };
    write_block_entities(&dir, &[chest.clone(), furnace.clone()]).unwrap();

    let blocks = Arc::new(BlockRegistry::from_blocks_report(BLOCKS_REPORT).unwrap());
    let items = Arc::new(ItemRegistry::from_items_report(ITEMS_REPORT).unwrap());
    let target = saves
        .open_locked(&folder, blocks.clone(), items.clone())
        .unwrap();
    let flat = FlatBlocks::from_registry(&blocks);
    let server = LocalServer::spawn_saved(ServerConfig::default(), flat, target).unwrap();
    server.shutdown().unwrap();

    let mut saved = read_block_entities(&dir).unwrap();
    saved.sort_by_key(|record| record.position);
    let mut expected = vec![chest, furnace];
    expected.sort_by_key(|record| record.position);
    assert_eq!(saved, expected, "what was loaded is written back");
}

#[test]
fn an_empty_container_list_removes_the_file() {
    let temp = tempfile::tempdir().unwrap();
    let record = SavedBlockEntityV774 {
        position: [0, 0, 0],
        kind: "chest".into(),
        ..SavedBlockEntityV774::default()
    };
    write_block_entities(temp.path(), &[record]).unwrap();
    assert_eq!(read_block_entities(temp.path()).unwrap().len(), 1);
    write_block_entities(temp.path(), &[]).unwrap();
    assert!(read_block_entities(temp.path()).unwrap().is_empty());
}
