//! Experience on the ground belongs to the world: it is saved and comes back. The real server keeps
//! place, motion, value and age of an orb in the file of its chunk (`tools/server-probe/orexp.py`,
//! run 53168766877).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mako_integrated_server::v774::{
    EntityIds, FlatBlocks, LocalConnection, LocalServer, PlayerDataV774, SavesV774, ServerConfig,
    WorldTypeV774, write_player,
};
use mako_integrated_server::{GameMode, now_ms};
use mako_protocol::packet::{Handshake, NextState, Packet, packet_id};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::configuration::clientbound as cfg_cb;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::entities::clientbound::{RemoveEntities, SpawnEntity};
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess};
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_world_v774::{BlockRegistry, ItemRegistry};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(10);
const PLAYER: u128 = 7;
const ORB_VALUE: u8 = 8;
/// Farther from the start of the world than an orb flies to a player, and in sight.
const FAR: [f64; 3] = [20.5, -60.0, 0.5];
/// Level 16. Its death leaves the most there is.
const LEVEL_16: i32 = 352;
const MOST: i32 = 100;

const BLOCKS: &[u8] = br#"{
    "minecraft:air": {"states": [{"id": 0, "default": true}]},
    "minecraft:grass_block": {"states": [{"id": 1, "default": true}]},
    "minecraft:dirt": {"states": [{"id": 2, "default": true}]},
    "minecraft:bedrock": {"states": [{"id": 3, "default": true}]}
}"#;

/// As version 0.2.0 wrote it.
const MOBS_OF_0_2_0: &str = r#"{"format":1,"mobs":[{"kind":"minecraft:cow","position":[20.5,-60.0,8.5],"yaw":53.00909,"health":7.0,"age":0,"persistent":true,"colour":0,"sheared":false,"growth":0,"breed_wait":0,"rides":false,"ridden":false,"gear":null}],"populated":[[-3,-3],[-3,-2],[1,0]]}"#;

struct World {
    _temp: tempfile::TempDir,
    saves: SavesV774,
    folder: String,
}

impl World {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let saves = SavesV774::new(Some(temp.path().join("saves")));
        let (folder, _) = saves
            .create("Orbs", 0, GameMode::Survival, WorldTypeV774::Flat, now_ms())
            .unwrap();
        saves.set_commands(&folder, true).unwrap();
        Self {
            _temp: temp,
            saves,
            folder,
        }
    }

    /// A world with this `mobs.json`.
    fn with_mobs(mobs: &Value) -> Self {
        let world = Self::new();
        std::fs::write(world.mob_file(), serde_json::to_vec(mobs).unwrap()).unwrap();
        world
    }

    fn mob_file(&self) -> PathBuf {
        self.saves.dir(&self.folder).unwrap().join("mobs.json")
    }

    fn mobs(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.mob_file()).unwrap()).unwrap()
    }

    fn serve(&self) -> LocalServer {
        let blocks = Arc::new(BlockRegistry::from_blocks_report(BLOCKS).unwrap());
        let items = ItemRegistry::from_items_report(br#"{"minecraft:air": {}}"#).unwrap();
        let target = self
            .saves
            .open_locked(&self.folder, blocks.clone(), items.into())
            .unwrap();
        let config = ServerConfig {
            view_distance: 3,
            one_player: true,
            ..ServerConfig::default()
        };
        LocalServer::spawn_saved(config, FlatBlocks::from_registry(&blocks), target).unwrap()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Orb {
    id: i32,
    at: [f64; 3],
    value: i32,
}

struct Client(LocalConnection);

impl Client {
    fn send(&self, packet: &impl Packet) {
        self.0.send(packet.encode().unwrap()).unwrap();
    }

    fn join(server: &LocalServer) -> Self {
        let client = Self(server.connect().unwrap());
        client.send(&Handshake {
            protocol_version: PROTOCOL,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        });
        client.send(&LoginStart {
            name: "Looker".into(),
            uuid: PLAYER,
        });
        let next = || client.0.recv_timeout(WAIT).unwrap();
        LoginSuccess::decode(&next()).unwrap();
        client.send(&LoginAcknowledged);
        loop {
            match packet_id(&next()).unwrap() {
                cfg_cb::KnownPacks::ID => {
                    client.send(&cfg_sb::ClientInformation::default());
                    client.send(&cfg_sb::KnownPacks { packs: Vec::new() });
                }
                cfg_cb::FinishConfiguration::ID => break,
                _ => {}
            }
        }
        client.send(&cfg_sb::AcknowledgeFinishConfiguration);
        client
    }

    /// The orbs that came into sight and those that went, in `time`.
    fn look(&self, time: Duration) -> (Vec<Orb>, Vec<i32>) {
        let (mut born, mut orbs, mut gone) = (Vec::new(), Vec::new(), Vec::new());
        let end = Instant::now() + time;
        while let Ok(payload) = self
            .0
            .recv_timeout(end.saturating_duration_since(Instant::now()))
        {
            match packet_id(&payload).unwrap() {
                play_cb::SyncPosition::ID => {
                    let teleport_id = play_cb::SyncPosition::decode(&payload).unwrap().teleport_id;
                    self.send(&play_sb::ConfirmTeleport { teleport_id });
                    self.send(&play_sb::PlayerLoaded);
                }
                SpawnEntity::ID => {
                    let spawn = SpawnEntity::decode(&payload).unwrap();
                    if spawn.kind == EntityIds::default().experience_orb {
                        born.push((spawn.entity_id, spawn.position));
                    }
                }
                SetEntityData::ID => {
                    let data = SetEntityData::decode(&payload).unwrap();
                    let at = born.iter().find(|(id, _)| *id == data.entity_id);
                    let value = data.entries.iter().find_map(|entry| match entry.value {
                        EntityDataValue::Int(value) if entry.index == ORB_VALUE => Some(value),
                        _ => None,
                    });
                    if let (Some((id, at)), Some(value)) = (at, value)
                        && !orbs.iter().any(|orb: &Orb| orb.id == *id)
                    {
                        let (id, at) = (*id, *at);
                        orbs.push(Orb { id, at, value });
                    }
                }
                RemoveEntities::ID => {
                    gone.extend(RemoveEntities::decode(&payload).unwrap().entity_ids);
                }
                _ => {}
            }
        }
        (orbs, gone)
    }
}

fn sum(orbs: &[Orb]) -> i32 {
    orbs.iter().map(|orb| orb.value).sum()
}

#[test]
fn what_a_dead_player_left_is_there_after_the_world_was_closed() {
    let world = World::new();
    let mut player = PlayerDataV774::new();
    player.experience = LEVEL_16;
    let [x, y, z] = FAR;
    player.position = Some(mako_integrated_server::PlayerState {
        x,
        y,
        z,
        yaw: 0.0,
        pitch: 0.0,
    });
    let dir = world.saves.dir(&world.folder).unwrap();
    write_player(&dir, PLAYER, &player).unwrap();

    let server = world.serve();
    let client = Client::join(&server);
    client.look(Duration::from_millis(500));
    client.send(&play_sb::ChatCommand {
        command: "kill".into(),
    });
    let (left, _) = client.look(Duration::from_millis(1000));
    assert_eq!(sum(&left), MOST, "{left:?}");
    drop(client);
    server.shutdown().unwrap();

    for time in ["first", "second"] {
        let server = world.serve();
        let (orbs, _) = Client::join(&server).look(Duration::from_millis(1000));
        server.shutdown().unwrap();
        assert_eq!(sum(&orbs), MOST, "opened the {time} time: {orbs:?}");
        for orb in orbs {
            let off = [0, 1, 2].map(|axis| (orb.at[axis] - FAR[axis]).abs());
            assert!(off.iter().all(|off| *off < 6.0), "{orb:?}");
        }
    }
}

fn orb(at: [f64; 3], value: i64, age: u64) -> Value {
    json!({"position": at, "velocity": [0.0, 0.0, 0.0], "value": value, "age": age})
}

fn with_orbs(orbs: Vec<Value>) -> World {
    let mut mobs: Value = serde_json::from_str(MOBS_OF_0_2_0).unwrap();
    mobs["orbs"] = orbs.into();
    World::with_mobs(&mobs)
}

/// An orb is gone when it is 6,000 ticks old, however often the world was closed.
#[test]
fn an_orb_keeps_its_value_and_its_age() {
    let world = with_orbs(vec![orb(FAR, 37, 100), orb([21.5, -60.0, 2.5], 17, 5900)]);
    let server = world.serve();
    let begun = Instant::now();
    let (orbs, gone) = Client::join(&server).look(Duration::from_secs(7));
    server.shutdown().unwrap();
    let most = 100 + begun.elapsed().as_millis() as u64 / 50 + 20;
    let values: Vec<i32> = orbs.iter().map(|orb| orb.value).collect();
    assert_eq!(values, [37, 17]);
    assert_eq!(gone, [orbs[1].id]);

    let saved = &world.mobs()["orbs"];
    assert_eq!(saved.as_array().map(Vec::len), Some(1), "{saved}");
    assert_eq!(saved[0]["value"], 37);
    let age = saved[0]["age"].as_u64().unwrap();
    assert!((101..=most).contains(&age), "{age} of {most}");
}

/// While nobody plays nothing moves, so everything of it has to be there again.
#[test]
fn an_orb_in_the_air_flies_on_after_the_world_was_closed() {
    let flying = json!({
        "position": [20.5, -52.25, 0.75], "velocity": [0.125, 0.3, -0.0625], "value": 7, "age": 12,
    });
    let world = with_orbs(vec![flying.clone()]);
    for _ in 0..2 {
        world.serve().shutdown().unwrap();
        let saved = &world.mobs()["orbs"][0];
        for field in ["position", "velocity", "value", "age"] {
            assert_eq!(saved[field], flying[field], "{field}");
        }
    }
}

/// A broken entry takes neither the others nor the mobs with it, and no number in it does harm.
#[test]
fn only_the_broken_orbs_of_a_file_are_left_out() {
    let world = with_orbs(vec![
        orb(FAR, 0, 0),
        orb(FAR, -5, 0),
        orb(FAR, i64::from(i32::MAX), 0),
        orb([1.0e9, -60.0, 0.5], 3, 0),
        orb([20.5, -1.0e300, 0.5], 3, 0),
        json!({"position": FAR, "velocity": [1.0e300, 0.0, 0.0], "value": 3, "age": 0}),
        orb(FAR, 7, 0),
    ]);
    let server = world.serve();
    let (orbs, _) = Client::join(&server).look(Duration::from_millis(1000));
    server.shutdown().unwrap();
    let values: Vec<i32> = orbs.iter().map(|orb| orb.value).collect();
    assert_eq!(values, [7]);
    let mobs = world.mobs();
    assert_eq!(mobs["orbs"].as_array().map(Vec::len), Some(1));
    assert!(has_the_cow(&mobs), "{mobs}");
}

/// More orbs than the world ever had at once are no reason to take the file for damaged.
#[test]
fn a_file_with_very_many_orbs_opens_and_keeps_its_mobs() {
    let many = (0..30_000).map(|n| orb([20.5 + f64::from(n % 8), -60.0, 0.5], 1, 0));
    let world = with_orbs(many.collect());
    let server = world.serve();
    let (orbs, _) = Client::join(&server).look(Duration::from_millis(1500));
    server.shutdown().unwrap();
    assert!(!orbs.is_empty());
    assert!(has_the_cow(&world.mobs()));
    assert!(!world.mob_file().with_extension("json.damaged").exists());
}

fn has_the_cow(mobs: &Value) -> bool {
    mobs["mobs"].as_array().unwrap().iter().any(|mob| {
        mob["kind"] == "minecraft:cow" && mob["health"] == 7.0 && mob["persistent"] == true
    })
}

#[test]
fn a_world_of_an_older_version_has_its_mobs_and_no_orbs() {
    let world = World::with_mobs(&serde_json::from_str(MOBS_OF_0_2_0).unwrap());
    for _ in 0..2 {
        let server = world.serve();
        let (orbs, _) = Client::join(&server).look(Duration::from_millis(800));
        server.shutdown().unwrap();
        assert_eq!(orbs, []);
        let mobs = world.mobs();
        assert!(has_the_cow(&mobs), "{mobs}");
        assert_eq!(mobs["format"], 1);
        let populated = mobs["populated"].as_array().unwrap();
        for chunk in [json!([-3, -3]), json!([-3, -2]), json!([1, 0])] {
            assert!(populated.contains(&chunk), "{chunk}");
        }
    }
}
