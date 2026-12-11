use std::io::{BufReader, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use crate::error::{Error, Result};
use crate::frame::FrameCodec;
use crate::packet::{Handshake, NextState, Packet, Ping, Pong, StatusRequest, StatusResponse};
use crate::version::ProtocolVersion;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Version {
    pub name: String,
    pub protocol: i32,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Players {
    pub max: i32,
    pub online: i32,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct StatusInfo {
    #[serde(default)]
    pub version: Option<Version>,
    #[serde(default)]
    pub players: Option<Players>,
    #[serde(default)]
    pub description: Value,
    #[serde(default)]
    pub favicon: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub version: Option<Version>,
    pub players: Option<Players>,
    pub description: Value,
    pub favicon: Option<String>,
    pub latency: Option<Duration>,
}

impl Status {
    pub fn motd(&self) -> String {
        description_to_plain_text(&self.description)
    }
}

pub fn parse_status(json: &str) -> Result<StatusInfo> {
    serde_json::from_str(json).map_err(Error::InvalidStatus)
}

pub fn description_to_plain_text(description: &Value) -> String {
    let mut out = String::new();
    append_component(description, &mut out, 0);
    strip_formatting(&out)
}

const MAX_COMPONENT_DEPTH: usize = 32;

fn append_component(value: &Value, out: &mut String, depth: usize) {
    if depth > MAX_COMPONENT_DEPTH {
        return;
    }
    match value {
        Value::String(s) => out.push_str(s),
        Value::Array(items) => {
            for item in items {
                append_component(item, out, depth + 1);
            }
        }
        Value::Object(map) => {
            if let Some(Value::String(text)) = map.get("text") {
                out.push_str(text);
            }
            if let Some(Value::Array(extra)) = map.get("extra") {
                for item in extra {
                    append_component(item, out, depth + 1);
                }
            }
        }
        _ => {}
    }
}

pub fn strip_formatting(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{a7}' {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn send<P: Packet, W: Write>(
    stream: &mut W,
    codec: &FrameCodec,
    packet: &P,
) -> Result<()> {
    let payload = packet.encode()?;
    let mut out = Vec::with_capacity(payload.len() + 5);
    codec.encode(&payload, &mut out)?;
    stream.write_all(&out)?;
    Ok(())
}

fn ipv4_first(addrs: impl Iterator<Item = SocketAddr>) -> Vec<SocketAddr> {
    let mut addrs: Vec<SocketAddr> = addrs.collect();
    addrs.sort_by_key(SocketAddr::is_ipv6);
    addrs
}

pub(crate) fn connect(host: &str, port: u16, timeout: Duration) -> Result<TcpStream> {
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|_| Error::Connect(format!("{host}:{port}")))?;
    let mut last_error = None;
    for addr in ipv4_first(addrs) {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => return Ok(stream),
            Err(e) => last_error = Some(e),
        }
    }
    match last_error {
        Some(e) => Err(Error::from(e)),
        None => Err(Error::Connect(format!("{host}:{port}"))),
    }
}

pub fn ping(host: &str, port: u16, timeout: Duration) -> Result<Status> {
    ping_version(host, port, timeout, ProtocolVersion::V1_8_9)
}

pub fn ping_version(
    host: &str,
    port: u16,
    timeout: Duration,
    version: ProtocolVersion,
) -> Result<Status> {
    let mut stream = connect(host, port, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.set_nodelay(true)?;
    let codec = FrameCodec::new();

    send(
        &mut stream,
        &codec,
        &Handshake {
            protocol_version: version.number(),
            server_address: host.to_owned(),
            server_port: port,
            next_state: NextState::Status,
        },
    )?;
    send(&mut stream, &codec, &StatusRequest)?;

    let mut reader = BufReader::new(stream.try_clone()?);
    let response = StatusResponse::decode(&codec.read_frame(&mut reader)?)?;
    let info = parse_status(&response.json)?;
    let latency = measure_latency(&mut stream, &mut reader, &codec).ok();

    Ok(Status {
        version: info.version,
        players: info.players,
        description: info.description,
        favicon: info.favicon,
        latency,
    })
}

fn measure_latency(
    stream: &mut TcpStream,
    reader: &mut BufReader<TcpStream>,
    codec: &FrameCodec,
) -> Result<Duration> {
    let token = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0),
    )
    .unwrap_or(0);
    let started = Instant::now();
    send(stream, codec, &Ping { payload: token })?;
    let pong = Pong::decode(&codec.read_frame(reader)?)?;
    let latency = started.elapsed();
    if pong.payload != token {
        return Err(Error::PongMismatch);
    }
    Ok(latency)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv4_addresses_are_tried_first_in_resolver_order() {
        let v6a: SocketAddr = "[2001:db8::1]:25565".parse().unwrap();
        let v4a: SocketAddr = "192.0.2.1:25565".parse().unwrap();
        let v6b: SocketAddr = "[2001:db8::2]:25565".parse().unwrap();
        let v4b: SocketAddr = "192.0.2.2:25565".parse().unwrap();
        assert_eq!(
            ipv4_first([v6a, v4a, v6b, v4b].into_iter()),
            vec![v4a, v4b, v6a, v6b]
        );
    }
    use serde_json::json;

    #[test]
    fn plain_string_description() {
        assert_eq!(
            description_to_plain_text(&json!("\u{a7}aHello \u{a7}lWorld")),
            "Hello World"
        );
    }

    #[test]
    fn chat_object_description() {
        let v = json!({
            "text": "\u{a7}6Mako ",
            "extra": [
                {"text": "Server", "bold": true},
                " \u{a7}c!",
                {"text": "", "extra": [{"text": "x"}]}
            ]
        });
        assert_eq!(description_to_plain_text(&v), "Mako Server !x");
    }

    #[test]
    fn odd_descriptions_do_not_panic() {
        assert_eq!(description_to_plain_text(&Value::Null), "");
        assert_eq!(description_to_plain_text(&json!(5)), "");
        assert_eq!(description_to_plain_text(&json!({"text": 5})), "");
        assert_eq!(strip_formatting("abc\u{a7}"), "abc");
    }

    #[test]
    fn parse_status_json() {
        let json = r#"{
            "version": {"name": "1.8.9", "protocol": 47},
            "players": {"max": 100, "online": 5, "sample": []},
            "description": {"text": "hi"},
            "favicon": "data:image/png;base64,AAAA"
        }"#;
        let info = parse_status(json).unwrap();
        let version = info.version.unwrap();
        assert_eq!(version.name, "1.8.9");
        assert_eq!(version.protocol, 47);
        let players = info.players.unwrap();
        assert_eq!(players.online, 5);
        assert_eq!(players.max, 100);
        assert_eq!(info.description, json!({"text": "hi"}));
        assert!(info.favicon.is_some());

        let minimal = r#"{"version":{"name":"x","protocol":1},"players":{"max":1,"online":0}}"#;
        let info = parse_status(minimal).unwrap();
        assert!(info.favicon.is_none());
        assert!(parse_status("not json").is_err());
    }

    #[test]
    fn status_without_version_or_players_is_accepted() {
        let info = parse_status(r#"{"description":"hi"}"#).unwrap();
        assert!(info.version.is_none());
        assert!(info.players.is_none());
        assert_eq!(info.description, json!("hi"));
    }

    #[derive(Clone, Copy)]
    enum PongReply {
        Matching,
        Mismatched,
        Missing,
    }

    fn serve_status(json: &'static str, reply: PongReply) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let codec = FrameCodec::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            codec.read_frame(&mut reader).unwrap();
            StatusRequest::decode(&codec.read_frame(&mut reader).unwrap()).unwrap();
            send(&mut stream, &codec, &StatusResponse { json: json.into() }).unwrap();
            if let PongReply::Missing = reply {
                return;
            }
            let ping = Ping::decode(&codec.read_frame(&mut reader).unwrap()).unwrap();
            let payload = match reply {
                PongReply::Mismatched => ping.payload.wrapping_add(1),
                _ => ping.payload,
            };
            send(&mut stream, &codec, &Pong { payload }).unwrap();
        });
        port
    }

    #[test]
    fn pong_problems_still_return_the_status() {
        let json = r#"{"version":{"name":"x","protocol":47},"players":{"max":1,"online":0}}"#;
        for reply in [PongReply::Missing, PongReply::Mismatched] {
            let port = serve_status(json, reply);
            let status = ping_version(
                "127.0.0.1",
                port,
                Duration::from_secs(5),
                ProtocolVersion::V1_8_9,
            )
            .unwrap();
            assert_eq!(status.version.map(|v| v.protocol), Some(47));
            assert!(status.latency.is_none());
        }
    }

    #[test]
    fn status_without_version_or_players_pings_fine() {
        let port = serve_status(r#"{"description":"hi"}"#, PongReply::Matching);
        let status = ping_version(
            "127.0.0.1",
            port,
            Duration::from_secs(5),
            ProtocolVersion::V1_8_9,
        )
        .unwrap();
        assert!(status.version.is_none());
        assert!(status.players.is_none());
        assert!(status.latency.is_some());
    }

    #[test]
    fn ping_version_sends_the_protocol_number_of_that_version() {
        for version in ProtocolVersion::ALL {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let codec = FrameCodec::new();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut stream = stream;
                let handshake = Handshake::decode(&codec.read_frame(&mut reader).unwrap()).unwrap();
                StatusRequest::decode(&codec.read_frame(&mut reader).unwrap()).unwrap();
                send(
                    &mut stream,
                    &codec,
                    &StatusResponse {
                        json: r#"{"version":{"name":"x","protocol":774},"players":{"max":1,"online":0}}"#
                            .into(),
                    },
                )
                .unwrap();
                let ping = Ping::decode(&codec.read_frame(&mut reader).unwrap()).unwrap();
                send(
                    &mut stream,
                    &codec,
                    &Pong {
                        payload: ping.payload,
                    },
                )
                .unwrap();
                handshake
            });
            let status = ping_version("127.0.0.1", port, Duration::from_secs(5), version).unwrap();
            assert_eq!(status.version.map(|v| v.protocol), Some(774));
            let handshake = server.join().unwrap();
            assert_eq!(handshake.protocol_version, version.number());
            assert_eq!(handshake.next_state, NextState::Status);
        }
    }
}
