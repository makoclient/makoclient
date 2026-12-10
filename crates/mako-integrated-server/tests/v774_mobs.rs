#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mako_integrated_server::v774::{
    FlatBlocks, ItemPatch, LocalConnection, LocalServer, MobKind, PlayerDataV774, SavedItemV774,
    SavedSlotV774, SavesV774, ServerConfig, WorldTypeV774, read_mobs, write_player,
};
use mako_integrated_server::{GameMode, now_ms};
use mako_protocol::packet::{Handshake, NextState, Packet, packet_id};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::configuration::clientbound as cfg_cb;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::entities::clientbound::{
    EntityEvent, HurtAnimation, MoveEntityPosRot, RemoveEntities, SetEntityMotion, SpawnEntity,
};
use mako_protocol::v774::entities::serverbound::{Interact, InteractKind};
use mako_protocol::v774::hud::SoundHolder;
use mako_protocol::v774::hud::clientbound::Sound;
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess};
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_world_v774::{BlockRegistry, ItemRegistry};

const WAIT: Duration = Duration::from_secs(10);
const ITEM_KIND: i32 = 1;
const GROUND: f64 = -60.0;
const STATUS_DEATH: i8 = 3;

const BLOCKS_REPORT: &[u8] = br#"{
    "minecraft:air": {"states": [{"id": 0, "default": true}]},
    "minecraft:stone": {"states": [{"id": 1, "default": true}]},
    "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
    "minecraft:dirt": {"states": [{"id": 10, "default": true}]},
    "minecraft:bedrock": {"states": [{"id": 85, "default": true}]}
}"#;

const ITEMS_REPORT: &[u8] = br#"{
    "minecraft:dirt": {}, "minecraft:diamond_sword": {}, "minecraft:beef": {},
    "minecraft:leather": {}, "minecraft:rotten_flesh": {}
}"#;

#[derive(Debug)]
enum Seen {
    Spawn(SpawnEntity),
    Moved(MoveEntityPosRot),
    Hurt(HurtAnimation),
    Event(EntityEvent),
    Sound(String),
    Removed(RemoveEntities),
    Health(play_cb::SetHealth),
    Motion(SetEntityMotion),
}

struct Client {
    connection: LocalConnection,
    entity_id: i32,
}

impl Client {
    fn send(&self, packet: &impl Packet) {
        self.connection.send(packet.encode().unwrap()).unwrap();
    }

    fn connect(server: &LocalServer, uuid: u128) -> Self {
        let mut client = Self {
            connection: server.connect().unwrap(),
            entity_id: 0,
        };
        client.send(&Handshake {
            protocol_version: PROTOCOL,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        });
        client.send(&LoginStart {
            name: "Fighter".into(),
            uuid,
        });
        let next = |client: &Client| client.connection.recv_timeout(WAIT).unwrap();
        LoginSuccess::decode(&next(&client)).unwrap();
        client.send(&LoginAcknowledged);
        loop {
            let payload = next(&client);
            match packet_id(&payload).unwrap() {
                cfg_cb::KnownPacks::ID => {
                    client.send(&cfg_sb::ClientInformation::default());
                    client.send(&cfg_sb::KnownPacks { packs: Vec::new() });
                }
                cfg_cb::FinishConfiguration::ID => {
                    client.send(&cfg_sb::AcknowledgeFinishConfiguration);
                    break;
                }
                _ => {}
            }
        }
        loop {
            let payload = next(&client);
            match packet_id(&payload).unwrap() {
                play_cb::Login::ID => {
                    client.entity_id = play_cb::Login::decode(&payload).unwrap().entity_id;
                }
                play_cb::SyncPosition::ID => {
                    let sync = play_cb::SyncPosition::decode(&payload).unwrap();
                    client.send(&play_sb::ConfirmTeleport {
                        teleport_id: sync.teleport_id,
                    });
                }
                play_cb::ChunkBatchFinished::ID => {
                    client.send(&play_sb::ChunkBatchReceived {
                        chunks_per_tick: 10.0,
                    });
                    break;
                }
                _ => {}
            }
        }
        client.send(&play_sb::PlayerLoaded);
        client.send(&play_sb::MovePlayerPos {
            x: 0.5,
            y: GROUND,
            z: 0.5,
            flags: 1,
        });
        client
    }

    fn attack(&self, target: i32) {
        self.send(&Interact {
            target,
            kind: InteractKind::Attack,
            sneaking: false,
        });
    }

    fn next_seen(&self, wait: Duration) -> Option<Seen> {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let payload = self.connection.recv_timeout(left).ok()?;
            let seen = match packet_id(&payload).unwrap() {
                SpawnEntity::ID => Seen::Spawn(SpawnEntity::decode(&payload).unwrap()),
                MoveEntityPosRot::ID => Seen::Moved(MoveEntityPosRot::decode(&payload).unwrap()),
                HurtAnimation::ID => Seen::Hurt(HurtAnimation::decode(&payload).unwrap()),
                EntityEvent::ID => Seen::Event(EntityEvent::decode(&payload).unwrap()),
                Sound::ID => match Sound::decode(&payload).unwrap().sound {
                    SoundHolder::Direct(custom) => Seen::Sound(custom.name),
                    SoundHolder::Registry(_) => continue,
                },
                RemoveEntities::ID => Seen::Removed(RemoveEntities::decode(&payload).unwrap()),
                play_cb::SetHealth::ID => {
                    Seen::Health(play_cb::SetHealth::decode(&payload).unwrap())
                }
                SetEntityMotion::ID => Seen::Motion(SetEntityMotion::decode(&payload).unwrap()),
                _ => continue,
            };
            return Some(seen);
        }
    }

    fn wait_for<T>(&self, wait: Duration, mut pick: impl FnMut(Seen) -> Option<T>) -> Option<T> {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if let Some(found) = pick(self.next_seen(left)?) {
                return Some(found);
            }
        }
    }

    fn gather(&self, wait: Duration, done: impl Fn(&[Seen]) -> bool) -> Vec<Seen> {
        let deadline = Instant::now() + wait;
        let mut seen = Vec::new();
        while !done(&seen) {
            let left = deadline.saturating_duration_since(Instant::now());
            let Some(next) = self.next_seen(left) else {
                break;
            };
            seen.push(next);
        }
        seen
    }

    fn mob(&self, kind: MobKind) -> SpawnEntity {
        self.wait_for(WAIT, |seen| match seen {
            Seen::Spawn(spawn) if spawn.kind == kind_id(kind) => Some(spawn),
            _ => None,
        })
        .expect("the mob is announced")
    }
}

fn kind_id(kind: MobKind) -> i32 {
    kind.registry_id()
}

struct World {
    _temp: tempfile::TempDir,
    saves: SavesV774,
    folder: String,
}

impl World {
    fn new(mode: GameMode) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let saves = SavesV774::new(Some(temp.path().join("saves-1.21.11")));
        let (folder, _) = saves
            .create("Mobs", 0, mode, WorldTypeV774::Flat, now_ms())
            .unwrap();
        Self {
            _temp: temp,
            saves,
            folder,
        }
    }

    fn dir(&self) -> PathBuf {
        self.saves.dir(&self.folder).unwrap()
    }

    fn give_sword(&self, uuid: u128) {
        let mut data = PlayerDataV774::new();
        data.inventory = vec![SavedSlotV774 {
            slot: 0,
            stack: SavedItemV774 {
                item: "minecraft:diamond_sword".into(),
                count: 1,
                patch: ItemPatch::default(),
            },
        }];
        write_player(&self.dir(), uuid, &data).unwrap();
    }

    fn serve(&self, spawning: bool) -> LocalServer {
        let blocks = Arc::new(BlockRegistry::from_blocks_report(BLOCKS_REPORT).unwrap());
        let items = Arc::new(ItemRegistry::from_items_report(ITEMS_REPORT).unwrap());
        let target = self
            .saves
            .open_locked(&self.folder, blocks.clone(), items)
            .unwrap();
        let flat = FlatBlocks::from_registry(&blocks);
        let config = ServerConfig {
            mob_spawning: spawning,
            ..ServerConfig::default()
        };
        LocalServer::spawn_saved(config, flat, target).unwrap()
    }
}

#[test]
fn a_sword_kills_a_cow_that_is_shoved_hurt_and_drops_beef() {
    let world = World::new(GameMode::Survival);
    world.give_sword(1);
    let server = world.serve(false);
    let client = Client::connect(&server, 1);
    server.spawn_mob(MobKind::Cow, [0.5, GROUND, 2.0]).unwrap();
    let cow = client.mob(MobKind::Cow);

    client.attack(cow.entity_id);
    let seen = client.gather(Duration::from_millis(900), |_| false);
    let hurt = seen
        .iter()
        .any(|s| matches!(s, Seen::Hurt(h) if h.entity_id == cow.entity_id));
    let sound = seen
        .iter()
        .any(|s| matches!(s, Seen::Sound(name) if name == "minecraft:entity.cow.hurt"));
    let strong = seen
        .iter()
        .any(|s| matches!(s, Seen::Sound(name) if name == "minecraft:entity.player.attack.strong"));
    assert!(hurt && sound && strong, "{seen:?}");
    let pushed: i32 = seen
        .iter()
        .filter_map(|s| match s {
            Seen::Moved(m) if m.entity_id == cow.entity_id => Some(i32::from(m.dz)),
            _ => None,
        })
        .sum();
    assert!(pushed > 0, "knocked away from the player (+z): {pushed}");
    assert!(
        !seen
            .iter()
            .any(|s| matches!(s, Seen::Event(e) if e.status == STATUS_DEATH)),
        "7 damage does not kill a cow yet"
    );

    client.attack(cow.entity_id);
    let seen = client.gather(Duration::from_millis(2500), |seen| {
        seen.iter()
            .any(|s| matches!(s, Seen::Removed(r) if r.entity_ids.contains(&cow.entity_id)))
    });
    assert!(
        seen.iter().any(
            |s| matches!(s, Seen::Event(e) if e.entity_id == cow.entity_id && e.status == STATUS_DEATH)
        ),
        "{seen:?}"
    );
    assert!(
        seen.iter()
            .any(|s| matches!(s, Seen::Sound(name) if name == "minecraft:entity.cow.death"))
    );
    assert!(
        seen.iter()
            .any(|s| matches!(s, Seen::Removed(r) if r.entity_ids.contains(&cow.entity_id))),
        "the body goes away after a second"
    );
    let drops = seen
        .iter()
        .filter(|s| matches!(s, Seen::Spawn(spawn) if spawn.kind == ITEM_KIND))
        .count();
    assert!(drops >= 1, "beef at least: {seen:?}");
    server.shutdown().unwrap();
}

#[test]
fn a_swing_at_a_mob_out_of_reach_or_a_made_up_entity_does_nothing() {
    let world = World::new(GameMode::Survival);
    let server = world.serve(false);
    let client = Client::connect(&server, 2);
    server.spawn_mob(MobKind::Pig, [0.5, GROUND, 20.0]).unwrap();
    let pig = client.mob(MobKind::Pig);
    client.attack(pig.entity_id);
    client.attack(123_456);
    let hurt = client.wait_for(Duration::from_millis(800), |seen| match seen {
        Seen::Hurt(_) => Some(()),
        _ => None,
    });
    assert!(hurt.is_none());
    server.shutdown().unwrap();
}

#[test]
fn a_zombie_walks_up_and_hurts_the_player() {
    let world = World::new(GameMode::Survival);
    let server = world.serve(false);
    let client = Client::connect(&server, 3);
    server
        .spawn_mob(MobKind::Zombie, [0.5, GROUND, 6.5])
        .unwrap();
    let zombie = client.mob(MobKind::Zombie);
    let seen = client.gather(WAIT, |seen| {
        seen.iter()
            .any(|s| matches!(s, Seen::Health(h) if h.health < 20.0))
    });
    let health = seen
        .iter()
        .find_map(|s| match s {
            Seen::Health(h) if h.health < 20.0 => Some(h.health),
            _ => None,
        })
        .expect("the zombie hurts the player");
    assert_eq!(health, 17.0);
    let rest = client.gather(Duration::from_millis(300), |_| false);
    let hurt = seen
        .iter()
        .chain(&rest)
        .any(|s| matches!(s, Seen::Hurt(h) if h.entity_id == client.entity_id));
    assert!(hurt, "the player's own hurt animation");
    assert!(
        seen.iter()
            .chain(&rest)
            .any(|s| matches!(s, Seen::Motion(m) if m.entity_id == client.entity_id)),
        "and a shove away from the zombie"
    );
    assert!(zombie.entity_id != client.entity_id);
    server.shutdown().unwrap();
}

#[test]
fn a_creeper_explodes_and_damages_the_player() {
    let world = World::new(GameMode::Survival);
    let server = world.serve(false);
    let client = Client::connect(&server, 4);
    server
        .spawn_mob(MobKind::Creeper, [0.5, GROUND, 2.5])
        .unwrap();
    let creeper = client.mob(MobKind::Creeper);
    let seen = client.gather(WAIT, |seen| {
        seen.iter()
            .any(|s| matches!(s, Seen::Health(h) if h.health < 20.0))
            && seen.iter().any(|s| matches!(s, Seen::Removed(_)))
    });
    let health = seen
        .iter()
        .find_map(|s| match s {
            Seen::Health(h) if h.health < 20.0 => Some(h.health),
            _ => None,
        })
        .expect("the blast hurts");
    assert!(health <= 12.0, "{health}");
    assert!(
        seen.iter()
            .any(|s| matches!(s, Seen::Sound(name) if name == "minecraft:entity.creeper.primed"))
    );
    assert!(
        seen.iter()
            .any(|s| matches!(s, Seen::Sound(name) if name == "minecraft:entity.generic.explode"))
    );
    assert!(
        seen.iter()
            .any(|s| matches!(s, Seen::Removed(r) if r.entity_ids.contains(&creeper.entity_id)))
    );
    server.shutdown().unwrap();
}

#[test]
fn creative_players_are_left_alone_by_hostile_mobs() {
    let world = World::new(GameMode::Creative);
    let server = world.serve(false);
    let client = Client::connect(&server, 5);
    server
        .spawn_mob(MobKind::Zombie, [0.5, GROUND, 2.0])
        .unwrap();
    client.mob(MobKind::Zombie);
    let hurt = client.wait_for(Duration::from_millis(1500), |seen| match seen {
        Seen::Health(_) | Seen::Hurt(_) => Some(()),
        _ => None,
    });
    assert!(hurt.is_none());
    server.shutdown().unwrap();
}

#[test]
fn passive_mobs_are_saved_and_come_back_and_hostile_ones_do_not() {
    let world = World::new(GameMode::Survival);
    let server = world.serve(false);
    let client = Client::connect(&server, 6);
    server.spawn_mob(MobKind::Pig, [4.5, GROUND, -3.5]).unwrap();
    server
        .spawn_mob(MobKind::Zombie, [0.5, GROUND, 30.5])
        .unwrap();
    client.mob(MobKind::Pig);
    client.mob(MobKind::Zombie);
    drop(client);
    server.shutdown().unwrap();

    let saved = read_mobs(&world.dir()).unwrap();
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert_eq!(saved[0].kind, "minecraft:pig");
    assert!((saved[0].position[1] - GROUND).abs() < 0.01);

    let server = world.serve(false);
    let client = Client::connect(&server, 6);
    let pig = client.mob(MobKind::Pig);
    assert!((pig.position[0] - 4.5).abs() < 3.0, "{:?}", pig.position);
    assert!((pig.position[2] + 3.5).abs() < 3.0, "{:?}", pig.position);
    let zombie = client.wait_for(Duration::from_millis(500), |seen| match seen {
        Seen::Spawn(spawn) if spawn.kind == MobKind::Zombie.registry_id() => Some(spawn),
        _ => None,
    });
    assert!(zombie.is_none());
    server.shutdown().unwrap();
}

#[test]
fn the_spawner_fills_the_land_around_a_player_with_animals() {
    let world = World::new(GameMode::Survival);
    let server = world.serve(true);
    let client = Client::connect(&server, 7);
    let animals =
        [MobKind::Cow, MobKind::Pig, MobKind::Sheep, MobKind::Chicken].map(MobKind::registry_id);
    let seen = client.gather(Duration::from_secs(9), |seen| {
        seen.iter()
            .filter(|s| matches!(s, Seen::Spawn(spawn) if animals.contains(&spawn.kind)))
            .count()
            >= 2
    });
    let spawned: Vec<&SpawnEntity> = seen
        .iter()
        .filter_map(|s| match s {
            Seen::Spawn(spawn) if animals.contains(&spawn.kind) => Some(spawn),
            _ => None,
        })
        .collect();
    assert!(spawned.len() >= 2, "a herd appears: {seen:?}");
    for spawn in spawned {
        assert!((spawn.position[1] - GROUND).abs() < 0.01);
        let distance = (spawn.position[0] - 0.5).hypot(spawn.position[2] - 0.5);
        assert!(distance < 60.0, "{distance}");
    }
    server.shutdown().unwrap();
}
