#![allow(clippy::unwrap_used)]

use std::io::BufReader;
use std::net::TcpStream;
use std::time::Duration;

use mako_integrated_server::v774::{FlatBlocks, HostConfig, LocalServer, ServerConfig, TcpHost};
use mako_protocol::frame::FrameCodec;
use mako_protocol::packet::{Handshake, NextState, Packet, packet_id};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::chunk::ChunkData;
use mako_protocol::v774::configuration::clientbound as cfg_cb;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess};
use mako_protocol::v774::play::clientbound as play_cb;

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
    host.stop().unwrap();
}
