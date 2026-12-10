#![allow(clippy::unwrap_used)]

use std::io::BufReader;
use std::net::TcpStream;
use std::time::{Duration, Instant};

use mako_integrated_server::v774::{FlatBlocks, HostConfig, LocalServer, ServerConfig, TcpHost};
use mako_physics_v774::{
    Direction, InteractionPacket, Interactor, PlayerAttributes, WorldCollider, raycast_block,
    view_vector,
};
use mako_protocol::frame::FrameCodec;
use mako_protocol::packet::{Handshake, NextState, Packet, packet_id};
use mako_protocol::v774::chunk::ChunkData;
use mako_protocol::v774::configuration::clientbound as cfg_cb;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess};
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::clientbound::SyncPosition;
use mako_protocol::v774::{ConnectOptions, PROTOCOL, PlayEvent, PlaySender, connect};
use mako_world_v774::{AIR, BlockRegistry, Dimension, World};

const WAIT: Duration = Duration::from_secs(10);

fn host(config: HostConfig) -> TcpHost {
    let server = LocalServer::spawn(ServerConfig::default(), FlatBlocks::default()).unwrap();
    TcpHost::start(server, config).unwrap()
}

fn open(host: &TcpHost) -> (TcpStream, BufReader<TcpStream>) {
    let stream = TcpStream::connect(host.local_addr()).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    let reader = BufReader::new(stream.try_clone().unwrap());
    (stream, reader)
}

fn send(stream: &mut TcpStream, packet: &impl Packet) {
    FrameCodec::new()
        .write_frame(stream, &packet.encode().unwrap())
        .unwrap();
}

fn read(reader: &mut BufReader<TcpStream>) -> Vec<u8> {
    FrameCodec::new().read_frame(reader).unwrap()
}

#[test]
fn the_default_host_listens_on_localhost_only() {
    let config = HostConfig::localhost(0);
    assert!(config.bind.ip().is_loopback());
    let host = host(config);
    assert!(host.local_addr().ip().is_loopback());
    assert!(!HostConfig::lan(0).bind.ip().is_loopback());
    host.stop().unwrap();
}

#[test]
fn a_tcp_client_joins_with_framed_packets() {
    let host = host(HostConfig::localhost(0));
    let (mut stream, mut reader) = open(&host);
    send(
        &mut stream,
        &Handshake {
            protocol_version: PROTOCOL,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        },
    );
    send(
        &mut stream,
        &LoginStart {
            name: "Friend".into(),
            uuid: 7,
        },
    );
    let success = LoginSuccess::decode(&read(&mut reader)).unwrap();
    assert_eq!(success.name, "Friend");
    send(&mut stream, &LoginAcknowledged);
    loop {
        let payload = read(&mut reader);
        match packet_id(&payload).unwrap() {
            cfg_cb::KnownPacks::ID => {
                send(&mut stream, &cfg_sb::ClientInformation::default());
                send(&mut stream, &cfg_sb::KnownPacks { packs: Vec::new() });
            }
            cfg_cb::FinishConfiguration::ID => {
                send(&mut stream, &cfg_sb::AcknowledgeFinishConfiguration);
                break;
            }
            _ => {}
        }
    }
    assert_eq!(packet_id(&read(&mut reader)).unwrap(), play_cb::Login::ID);
    let mut chunks = 0;
    loop {
        let payload = read(&mut reader);
        let id = packet_id(&payload).unwrap();
        if id == ChunkData::ID {
            chunks += 1;
        }
        if id == play_cb::ChunkBatchFinished::ID {
            break;
        }
    }
    assert_eq!(chunks, 17 * 17);
    host.stop().unwrap();
}

#[test]
fn a_wrong_protocol_closes_the_connection() {
    let host = host(HostConfig::localhost(0));
    let (mut stream, mut reader) = open(&host);
    send(
        &mut stream,
        &Handshake {
            protocol_version: 47,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        },
    );
    assert!(FrameCodec::new().read_frame(&mut reader).is_err());
    host.stop().unwrap();
}

#[test]
fn extra_players_are_turned_away() {
    let mut config = HostConfig::localhost(0);
    config.max_players = 1;
    let host = host(config);
    let (_first, _first_reader) = open(&host);
    std::thread::sleep(Duration::from_millis(300));
    let (_second, mut second_reader) = open(&host);
    assert!(FrameCodec::new().read_frame(&mut second_reader).is_err());
    host.stop().unwrap();
}

#[test]
fn the_server_list_ping_works() {
    let host = host(HostConfig::localhost(0));
    let status = mako_protocol::status::ping_version(
        "127.0.0.1",
        host.local_addr().port(),
        WAIT,
        mako_protocol::ProtocolVersion::V1_21_11,
    )
    .unwrap();
    assert_eq!(status.version.protocol, 774);
    assert_eq!(status.players.online, 0);
    assert_eq!(status.motd(), "Mako Client");
}

fn interact(sender: &PlaySender, packet: InteractionPacket) {
    match packet {
        InteractionPacket::Swing(packet) => sender.send(&packet).unwrap(),
        InteractionPacket::Action(packet) => sender.send(&packet).unwrap(),
        InteractionPacket::UseItemOn(packet) => sender.send(&packet).unwrap(),
        InteractionPacket::UseItem(packet) => sender.send(&packet).unwrap(),
        InteractionPacket::HeldSlot(packet) => sender.send(&packet).unwrap(),
        InteractionPacket::Attack(packet) => sender.send(&packet).unwrap(),
    }
}

struct TestClient {
    world: World,
    spawn: SyncPosition,
    abilities: i8,
}

fn join(play: &mut mako_protocol::v774::PlaySession, options: &ConnectOptions) -> TestClient {
    let mut world = None;
    let mut spawn = None;
    let mut abilities = 0;
    let deadline = Instant::now() + WAIT;
    while spawn.is_none()
        || world
            .as_ref()
            .is_none_or(|world: &World| world.column(0, 0).is_none())
    {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the spawn and chunks"
        );
        match play.next_event(options).unwrap() {
            PlayEvent::Joined(login) => {
                let dimension = play
                    .configured()
                    .dimension_info(login.spawn.dimension_type)
                    .and_then(|(min_y, height)| Dimension::from_min_y_height(min_y, height))
                    .unwrap();
                world = Some(World::new(dimension));
            }
            PlayEvent::Position(sync) => spawn = Some(sync),
            PlayEvent::Abilities(packet) => abilities = packet.flags,
            PlayEvent::Chunk(chunk) => {
                if let Some(world) = &mut world {
                    world.load_chunk(&chunk).unwrap();
                }
            }
            _ => {}
        }
    }
    TestClient {
        world: world.unwrap(),
        spawn: spawn.unwrap(),
        abilities,
    }
}

fn pump_until_ack(
    play: &mut mako_protocol::v774::PlaySession,
    options: &ConnectOptions,
    world: &mut World,
    sequence: i32,
) -> Vec<(i32, i32, i32, i32)> {
    let mut updates = Vec::new();
    let deadline = Instant::now() + WAIT;
    loop {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for acknowledge block change {sequence}"
        );
        match play.next_event(options).unwrap() {
            PlayEvent::BlockUpdate(update) => {
                updates.push((
                    update.location.x,
                    update.location.y,
                    update.location.z,
                    update.block_state,
                ));
                let _ = world.apply_block_update(&update);
            }
            PlayEvent::AcknowledgeBlockChange(ack) if ack == sequence => return updates,
            _ => {}
        }
    }
}

#[test]
fn digging_and_placing_blocks_work_over_a_real_tcp_session() {
    let host = host(HostConfig::localhost(0));
    let addr = host.local_addr();
    let options = ConnectOptions::default();
    let configured = connect(
        &addr.ip().to_string(),
        addr.port(),
        "Digger",
        11,
        None,
        &options,
    )
    .unwrap();
    let mut play = configured.play().unwrap();
    let sender = play.sender();
    let mut client = join(&mut play, &options);
    assert_ne!(
        client.abilities & 0x08,
        0,
        "the flat world server puts players in creative mode"
    );

    let registry = BlockRegistry::empty();
    let eye = [
        client.spawn.position[0],
        client.spawn.position[1] + 1.62,
        client.spawn.position[2],
    ];
    let straight_down = view_vector(client.spawn.yaw, 90.0);
    let reach = PlayerAttributes::default().block_interaction_range;
    let target = |world: &World| {
        raycast_block(
            &WorldCollider::new(world, &registry),
            eye,
            straight_down,
            reach,
        )
        .unwrap()
    };

    let mut interactor = Interactor::new();
    let hit = target(&client.world);
    assert_eq!(hit.pos, [0, -61, 0]);
    assert_eq!(hit.face, Direction::Up);
    for packet in interactor.press_attack(Some(&hit), true, 0.0) {
        interact(&sender, packet);
    }
    let updates = pump_until_ack(&mut play, &options, &mut client.world, 1);
    assert!(
        updates.contains(&(0, -61, 0, AIR as i32)),
        "the dig must echo a block update: {updates:?}"
    );
    assert_eq!(
        host.server().unwrap().block(0, -61, 0).unwrap(),
        Some(AIR),
        "the grass block must be gone on the server"
    );

    let hit = target(&client.world);
    assert_eq!(
        hit.pos,
        [0, -62, 0],
        "the ray must pass through the dug hole down to the dirt"
    );
    assert_eq!(hit.face, Direction::Up);
    for packet in interactor.press_use(Some(&hit), client.spawn.yaw, 90.0) {
        interact(&sender, packet);
    }
    let place_state = ServerConfig::default().place_state;
    let updates = pump_until_ack(&mut play, &options, &mut client.world, 3);
    assert!(
        updates.contains(&(0, -61, 0, place_state as i32)),
        "the placement must echo a block update: {updates:?}"
    );
    assert_eq!(
        host.server().unwrap().block(0, -61, 0).unwrap(),
        Some(place_state),
        "the placed block must be present on the server"
    );
    host.stop().unwrap();
}
