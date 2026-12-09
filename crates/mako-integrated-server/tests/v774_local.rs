#![allow(clippy::unwrap_used)]

use std::time::Duration;

use mako_integrated_server::v774::{FlatBlocks, LocalConnection, LocalServer, ServerConfig};
use mako_protocol::packet::{Handshake, NextState, Packet, packet_id};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::chunk::ChunkData;
use mako_protocol::v774::configuration::clientbound as cfg_cb;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::entities::clientbound::AcknowledgeBlockChange;
use mako_protocol::v774::entities::serverbound::PlayerAction;
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess};
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_world_v774::{AIR, Dimension, World};

const WAIT: Duration = Duration::from_secs(10);

struct Client {
    connection: LocalConnection,
    world: World,
    acknowledged: Vec<i32>,
}

impl Client {
    fn send(&self, packet: &impl Packet) {
        self.connection.send(packet.encode().unwrap()).unwrap();
    }

    fn next(&self) -> Vec<u8> {
        self.connection.recv_timeout(WAIT).unwrap()
    }

    fn expect<P: Packet>(&self) -> P {
        P::decode(&self.next()).unwrap()
    }

    fn connect(server: &LocalServer, name: &str) -> Self {
        let connection = server.connect().unwrap();
        let mut client = Self {
            connection,
            world: World::new(Dimension::OVERWORLD),
            acknowledged: Vec::new(),
        };
        client.send(&Handshake {
            protocol_version: PROTOCOL,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        });
        client.send(&LoginStart {
            name: name.into(),
            uuid: 42,
        });
        let success: LoginSuccess = client.expect();
        assert_eq!(success.name, name);
        client.send(&LoginAcknowledged);
        client.configure();
        client.play_entry();
        client
    }

    fn configure(&mut self) {
        let mut registries = 0;
        loop {
            let payload = self.next();
            match packet_id(&payload).unwrap() {
                cfg_cb::PluginMessage::ID | cfg_cb::FeatureFlags::ID => {}
                cfg_cb::KnownPacks::ID => {
                    self.send(&cfg_sb::ClientInformation::default());
                    self.send(&cfg_sb::KnownPacks { packs: Vec::new() });
                }
                cfg_cb::RegistryData::ID => registries += 1,
                cfg_cb::UpdateTags::ID => {}
                cfg_cb::FinishConfiguration::ID => {
                    self.send(&cfg_sb::AcknowledgeFinishConfiguration);
                    break;
                }
                other => panic!("unexpected configuration packet {other:#04x}"),
            }
        }
        assert!(registries >= 2);
    }

    fn play_entry(&mut self) {
        let login: play_cb::Login = self.expect();
        assert_eq!(login.spawn.dimension, "minecraft:overworld");
        let mut positioned = false;
        loop {
            let payload = self.next();
            match packet_id(&payload).unwrap() {
                play_cb::SyncPosition::ID => {
                    let sync = play_cb::SyncPosition::decode(&payload).unwrap();
                    self.send(&play_sb::ConfirmTeleport {
                        teleport_id: sync.teleport_id,
                    });
                    positioned = true;
                }
                ChunkData::ID => {
                    self.world
                        .load_chunk(&ChunkData::decode(&payload).unwrap())
                        .unwrap();
                }
                play_cb::ChunkBatchFinished::ID => {
                    self.send(&play_sb::ChunkBatchReceived {
                        chunks_per_tick: 10.0,
                    });
                    break;
                }
                _ => {}
            }
        }
        assert!(positioned);
        self.send(&play_sb::PlayerLoaded);
    }

    fn pump_until_block(&mut self, pos: BlockPos, state: u32) {
        loop {
            let payload = self.next();
            match packet_id(&payload).unwrap() {
                play_cb::BlockUpdate::ID => {
                    let update = play_cb::BlockUpdate::decode(&payload).unwrap();
                    self.world.apply_block_update(&update).unwrap();
                    if update.location == pos && update.block_state == state as i32 {
                        return;
                    }
                }
                AcknowledgeBlockChange::ID => {
                    self.acknowledged
                        .push(AcknowledgeBlockChange::decode(&payload).unwrap().sequence);
                }
                _ => {}
            }
        }
    }
}

fn server() -> LocalServer {
    LocalServer::spawn(ServerConfig::default(), FlatBlocks::default()).unwrap()
}

#[test]
fn a_local_client_joins_and_receives_the_flat_world() {
    let server = server();
    let client = Client::connect(&server, "Solo");
    let blocks = FlatBlocks::default();
    assert_eq!(client.world.len(), 17 * 17);
    assert_eq!(client.world.block(0, -64, 0), Some(blocks.bedrock));
    assert_eq!(client.world.block(0, -61, 0), Some(blocks.grass));
    assert_eq!(client.world.block(0, -60, 0), Some(AIR));
    server.shutdown().unwrap();
}

#[test]
fn breaking_a_block_reaches_the_client_and_a_second_player() {
    let server = server();
    let mut first = Client::connect(&server, "First");
    let mut second = Client::connect(&server, "Second");
    first.send(&PlayerAction {
        status: 0,
        location: BlockPos { x: 1, y: -61, z: 1 },
        face: 1,
        sequence: 5,
    });
    first.pump_until_block(BlockPos { x: 1, y: -61, z: 1 }, 0);
    second.pump_until_block(BlockPos { x: 1, y: -61, z: 1 }, 0);
    assert_eq!(first.world.block(1, -61, 1), Some(AIR));
    assert_eq!(second.world.block(1, -61, 1), Some(AIR));
    assert_eq!(
        first.world.block(2, -61, 1),
        Some(FlatBlocks::default().grass)
    );
    loop {
        if first.acknowledged.contains(&5) {
            break;
        }
        let payload = first.next();
        if packet_id(&payload).unwrap() == AcknowledgeBlockChange::ID {
            first
                .acknowledged
                .push(AcknowledgeBlockChange::decode(&payload).unwrap().sequence);
        }
    }
    server.shutdown().unwrap();
}

#[test]
fn the_host_can_set_a_block() {
    let server = server();
    let mut client = Client::connect(&server, "Host");
    let pos = BlockPos { x: 3, y: -60, z: 3 };
    server.set_block(pos, 1).unwrap();
    client.pump_until_block(pos, 1);
    assert_eq!(client.world.block(3, -60, 3), Some(1));
    server.shutdown().unwrap();
}

#[test]
fn a_bad_client_is_dropped() {
    let server = server();
    let connection = server.connect().unwrap();
    connection
        .send(
            Handshake {
                protocol_version: 47,
                server_address: "localhost".into(),
                server_port: 25565,
                next_state: NextState::Login,
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    assert!(connection.recv_timeout(WAIT).is_err());
    server.shutdown().unwrap();
}
