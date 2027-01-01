//! Makes the worlds of the version this is built with, by its own way: the server opens what is
//! laid out here, a player looks at it, and the server saves everything when it closes.

use std::fs;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use mako_integrated_server::GameMode;
use mako_integrated_server::v774::{
    ItemPatch, LocalServer, PlayerDataV774, SavedContainerV774, SavedItemEntityV774, SavedItemV774,
    SavedMobV774, SavedMobsV774, SavedOrbV774, SavedSlotV774, SavedStoveV774, SavedVitalsV774,
    SavesV774, WorldTypeV774, read_meta, read_player, write_containers, write_item_entities,
    write_meta, write_mobs, write_player,
};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::serverbound::SignUpdate;
use mako_protocol::v774::slot::{DataComponent, Slot};

use serde_json::json;

use super::player::{Client, Pos, block_pos, key, look, program, read_command};

use super::{PLAYER, game, open};

const CREATED: i64 = 1_767_000_000_000;
/// The fourth day, light enough that no monsters come.
const MORNING: i64 = 77_000;
/// More than 32 bits, and below zero.
const SEED: i64 = -7_489_375_462_958_107_353;
/// Blocks side by side in one section, so many that it needs a large palette.
const KINDS_OF_BLOCKS: u32 = 64;
const GROUND: i32 = -60;
const SIGN: Pos = [1, GROUND, -2];
const COMMAND: Pos = [-2, GROUND, -2];

/// A chest with something in every corner of the format, a furnace at work, a sign, mobs.
const HOUSE: [(Pos, &str); 15] = [
    ([3, GROUND, 2], "chest[facing=north,type=single]"),
    ([0, GROUND, 3], "chest[facing=north,type=right]"),
    ([-1, GROUND, 3], "chest[facing=north,type=left]"),
    ([-3, GROUND, 2], "barrel[facing=up,open=false]"),
    ([3, GROUND, -2], "furnace[facing=south,lit=true]"),
    (SIGN, "oak_sign[rotation=0,waterlogged=false]"),
    (COMMAND, "command_block[conditional=false,facing=up]"),
    (
        [-4, GROUND, 0],
        "red_bed[facing=north,occupied=false,part=foot]",
    ),
    (
        [-4, GROUND, -1],
        "red_bed[facing=north,occupied=false,part=head]",
    ),
    ([5, GROUND, 5], "oak_log[axis=x]"),
    ([6, GROUND - 1, 6], "air"),
    ([6, -64, 6], "diamond_ore"),
    ([5, 319, 5], "stone"),
    ([-1000, 100, 2000], "water[level=0]"),
    ([1_000_000, 0, -1_000_000], "gold_ore"),
];
const HOUSE_WINDOWS: [Pos; 5] = [
    [3, GROUND, 2],
    [0, GROUND, 3],
    [-1, GROUND, 3],
    [-3, GROUND, 2],
    [3, GROUND, -2],
];

fn stack(item: &str, count: i64) -> SavedItemV774 {
    SavedItemV774 {
        item: format!("minecraft:{item}"),
        count,
        patch: ItemPatch::default(),
    }
}

/// A used bow with a name.
fn bow() -> SavedItemV774 {
    let slot = Slot {
        count: 1,
        item_id: 1,
        added: vec![
            DataComponent::Damage(12),
            DataComponent::CustomName(Nbt::String("Old friend".into())),
        ],
        removed: Vec::new(),
    };
    let mut bytes = Vec::new();
    slot.write(&mut bytes).unwrap();
    let mut saved = stack("bow", 1);
    saved.patch.data = Some(STANDARD_NO_PAD.encode(bytes));
    saved
}

fn slots(stacks: Vec<(i64, SavedItemV774)>) -> Vec<SavedSlotV774> {
    let slot = |(slot, stack)| SavedSlotV774 { slot, stack };
    stacks.into_iter().map(slot).collect()
}

fn container(position: Pos, items: Vec<(i64, SavedItemV774)>) -> SavedContainerV774 {
    SavedContainerV774 {
        position,
        items: slots(items),
        furnace: None,
    }
}

fn containers() -> Vec<SavedContainerV774> {
    let stove = SavedContainerV774 {
        furnace: Some(SavedStoveV774 {
            lit_left: 20_000,
            lit_total: 20_000,
            cook: 0,
            cook_total: 200,
            experience_hundredths: 70,
        }),
        ..container(
            [3, GROUND, -2],
            vec![(1, stack("coal", 5)), (2, stack("iron_ingot", 2))],
        )
    };
    vec![
        container([3, GROUND, 2], vec![(0, stack("stone", 64)), (26, bow())]),
        container(
            [0, GROUND, 3],
            vec![(0, stack("dirt", 1)), (26, stack("coal", 2))],
        ),
        container(
            [-1, GROUND, 3],
            vec![(0, stack("apple", 3)), (26, stack("bread", 4))],
        ),
        container([-3, GROUND, 2], vec![(13, stack("diamond", 99))]),
        stove,
    ]
}

fn on_the_ground() -> Vec<SavedItemEntityV774> {
    let item = |position, age, stack| SavedItemEntityV774 {
        position,
        velocity: [0.0; 3],
        age,
        pickup_delay: 0,
        stack,
    };
    vec![
        item([12.5, f64::from(GROUND), 12.5], 100, stack("diamond", 7)),
        item([-12.5, f64::from(GROUND), 12.5], 2000, bow()),
    ]
}

/// The cow stays where the player is. The others are so far away that they stand still.
fn mobs() -> SavedMobsV774 {
    let mob = |kind: &str, position, health| SavedMobV774 {
        kind: format!("minecraft:{kind}"),
        position,
        yaw: 0.0,
        health,
        age: 500,
        persistent: true,
        colour: 0,
        sheared: false,
        growth: 0,
        breed_wait: 0,
        rides: false,
        ridden: false,
        gear: None,
    };
    let (ground, far) = (f64::from(GROUND), 200.5);
    let orb = |value, count, age| SavedOrbV774 {
        position: [far, ground, -far],
        velocity: [0.0; 3],
        value,
        count,
        age,
    };
    SavedMobsV774 {
        orbs: vec![orb(37, 1, 100), orb(7, 3, 2000)],
        mobs: vec![
            SavedMobV774 {
                growth: 12_000,
                ..mob("cow", [-10.5, ground, -10.5], 7.0)
            },
            SavedMobV774 {
                colour: 14,
                sheared: true,
                breed_wait: 3000,
                ..mob("sheep", [far, ground, far], 5.0)
            },
            SavedMobV774 {
                ridden: true,
                ..mob("chicken", [-far, ground, far], 4.0)
            },
            SavedMobV774 {
                growth: 24_000,
                rides: true,
                gear: Some(slots(vec![
                    (0, stack("iron_sword", 1)),
                    (5, stack("iron_helmet", 1)),
                ])),
                ..mob("zombie", [-far, ground + 0.35, far - 0.1], 11.0)
            },
        ],
        populated: (-3..=3)
            .flat_map(|x| (-3..=3).map(move |z| [x, z]))
            .collect(),
        ..SavedMobsV774::default()
    }
}

fn player(position: [f64; 3]) -> PlayerDataV774 {
    let mut data = PlayerDataV774::new();
    data.vitals = Some(SavedVitalsV774 {
        health: 13.5,
        food: 15,
        saturation: 2.5,
        exhaustion: 1.25,
        food_timer: 3,
        fall_distance: 0.0,
        air: 300,
        fire: 0,
    });
    data.mode = Some(0);
    let [x, y, z] = position;
    data.position = Some(mako_integrated_server::PlayerState {
        x,
        y,
        z,
        yaw: 90.0,
        pitch: -20.0,
    });
    data.selected = 4;
    data.inventory = slots(vec![
        (0, bow()),
        (8, stack("bread", 9)),
        (9, stack("oak_log", 33)),
        (35, stack("iron_ingot", 64)),
        (36, stack("iron_boots", 1)),
        (37, stack("iron_leggings", 1)),
        (38, stack("iron_chestplate", 1)),
        (39, stack("iron_helmet", 1)),
        (40, stack("shield", 1)),
    ]);
    data.experience = 160;
    data.score = 175;
    data.bed = Some([-4, GROUND, -1]);
    data.recipes = Some(vec!["minecraft:oak_planks".into()]);
    data
}

fn build(server: &LocalServer, blocks: &[(Pos, &str)]) {
    let registry = game::blocks();
    for (at, name) in blocks {
        let state = registry.state_by_name(&format!("minecraft:{name}"));
        server
            .set_block(block_pos(*at), state.expect(name))
            .unwrap();
    }
}

/// Writes the sign and the command block like a player.
fn write_texts(server: &LocalServer) {
    let mut client = Client::join(server, PLAYER);
    for front in [true, false] {
        client.click(SIGN);
        client.send(&SignUpdate {
            position: block_pos(SIGN),
            front,
            lines: ["Home", "sweet", "", "\u{e4}\u{1f600}"].map(String::from),
        });
    }
    client.send(&program(COMMAND, "say old times"));
    client.rest();
}

/// The highest block of a column.
fn top(server: &LocalServer, x: i32, z: i32) -> i32 {
    let filled = |y: &i32| server.block(x, *y, z).unwrap() != Some(0);
    (-64..320).rev().find(filled).unwrap()
}

/// Makes the world `kind` and puts its folder at `to`.
pub fn write(kind: &str, to: &Path) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("saves");
    let saves = SavesV774::new(Some(root.clone()));
    let flat = matches!(kind, "flat" | "hardcore");
    let world = if flat {
        WorldTypeV774::Flat
    } else {
        WorldTypeV774::Generated
    };
    let (folder, _) = saves
        .create(kind, SEED, GameMode::Survival, world, CREATED)
        .unwrap();
    let dir = root.join(&folder);
    let mut meta = read_meta(&dir).unwrap();
    meta.time_of_day = MORNING;
    meta.difficulty = 3;
    // Without rain there is no lightning that could change the land.
    meta.weather.raining = kind != "hardcore";
    meta.weather.thundering = kind == "hardcore";
    meta.weather.rain_ticks = 9000;
    meta.weather.thunder_ticks = 20_000;
    if kind == "vanilla" {
        // What the switch for the vanilla generator does to a new world.
        (meta.format, meta.generator) = (3, 3);
    }
    write_meta(&dir, &meta).unwrap();
    if kind == "hardcore" {
        saves.set_hardcore(&folder).unwrap();
    } else {
        saves.set_commands(&folder, true).unwrap();
    }

    let server = open(&root, &folder);
    let registry = game::blocks();
    let named = |state| {
        registry
            .state_name(state)
            .unwrap()
            .replace("minecraft:", "")
    };
    let palette: Vec<String> = (1..=KINDS_OF_BLOCKS).map(named).collect();
    let (blocks, windows, stand): (Vec<(Pos, &str)>, Vec<Pos>, _) = if flat {
        let stand = [0.5, f64::from(GROUND), 0.5];
        let row = (0..).zip(&palette);
        let rows = row.map(|(i, name)| ([16 + i % 16, GROUND, 16 + i / 16], name.as_str()));
        let blocks = HOUSE.into_iter().chain(rows).collect();
        (blocks, HOUSE_WINDOWS.to_vec(), stand)
    } else {
        let y = top(&server, 8, 8);
        let camp = vec![
            ([8, y, 8], "stone"),
            ([8, y + 1, 8], "air"),
            ([8, y + 2, 8], "air"),
            ([9, y + 1, 8], "chest[facing=west,type=single]"),
            ([9, y + 2, 8], "air"),
            ([10, y + 1, 8], "oak_log[axis=z]"),
            ([6, y, 8], "air"),
            ([6, y - 1, 8], "air"),
            ([8, 300, 8], "stone"),
            ([-637, 20, 500], "air"),
            ([-637, 21, 500], "diamond_ore"),
            ([-637, -60, 500], "air"),
        ];
        (camp, vec![[9, y + 1, 8]], [8.5, f64::from(y + 1), 8.5])
    };
    build(&server, &blocks);
    server.shutdown().unwrap();

    if kind == "flat" {
        let mut creative = player(stand);
        creative.mode = Some(1);
        write_player(&dir, PLAYER, &creative).unwrap();
        let server = open(&root, &folder);
        write_texts(&server);
        server.shutdown().unwrap();
        fs::write(
            dir.join("maps.json"),
            r#"{"next_id":2,"scales":{"0":1,"1":3}}"#,
        )
        .unwrap();
    }
    if flat {
        write_containers(&dir, &containers()).unwrap();
        write_item_entities(&dir, &on_the_ground()).unwrap();
        write_mobs(&dir, &mobs()).unwrap();
    } else {
        write_containers(&dir, &[container(windows[0], vec![(4, stack("apple", 6))])]).unwrap();
    }
    write_player(&dir, PLAYER, &player(stand)).unwrap();

    let server = open(&root, &folder);
    let places: Vec<Pos> = blocks.iter().map(|(at, _)| *at).collect();
    let items = game::items();
    let mut seen = look(&server, PLAYER, &places, &windows, (&registry, &items));
    if kind == "flat" {
        let command = read_command(&server, PLAYER, COMMAND);
        seen["commands"] = json!({ key(COMMAND): command });
    }
    server.shutdown().unwrap();
    // The server brings these back to normal at once.
    let mut last = read_player(&dir, PLAYER).unwrap().unwrap();
    if let Some(vitals) = &mut last.vitals {
        vitals.fall_distance = 1.5;
        vitals.air = 250;
        vitals.fire = -7;
    }
    write_player(&dir, PLAYER, &last).unwrap();

    fs::create_dir_all(to.join("players")).unwrap();
    for from in [dir.clone(), dir.join("players")] {
        for file in fs::read_dir(from).unwrap() {
            let path = file.unwrap().path();
            let name = path.strip_prefix(&dir).unwrap();
            if path.is_file() && name != Path::new("session.lock") {
                fs::copy(&path, to.join(name)).unwrap();
            }
        }
    }
    let seen = serde_json::to_string_pretty(&seen).unwrap();
    fs::write(to.join("seen.json"), seen + "\n").unwrap();
}
