//! When the 1.21.11 client leaves over a missed or reordered player message and when it says how
//! many and which ones it has seen, against the real client. Recorded by Oracle traces runs
//! 52133057656 (`state.json`), 52134355769 (`limits.json`), 52154003505 (`senders.json`) and
//! 52151294146 (`signed.json`) from `scenarios/1.21.11-network`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use mako_client_v774::v774_chat::ChatOrder;
use mako_protocol::packet::Packet;
use mako_protocol::v774::PlayEvent;
use mako_protocol::v774::chat_sign::LastSeenTracker;
use mako_protocol::v774::entities::clientbound::{PlayerInfoRemove, PlayerInfoUpdate};
use mako_protocol::v774::hud::LastSeenUpdate;
use mako_protocol::v774::hud::clientbound::{DeleteChat, PlayerChat};
use mako_protocol::v774::hud::serverbound::{ChatAck, ChatMessage};
use mako_protocol::v774::play::clientbound::Login;
use mako_protocol::v774::seen_chat::SeenChat;
use serde_json::Value;

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn recorded(file: &str) -> Vec<Value> {
    let path = format!("traces/1.21.11-network/{file}.json");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    let recorded: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    recorded["scenarios"].as_array().unwrap().clone()
}

/// The packets in what the server sent: id and body.
fn packets(mut frames: &[u8]) -> Vec<(i32, Vec<u8>)> {
    let mut out = Vec::new();
    while !frames.is_empty() {
        let digits = 1 + frames.iter().position(|byte| byte & 0x80 == 0).unwrap();
        let length = frames[..digits]
            .iter()
            .rev()
            .fold(0, |sum, byte| sum << 7 | usize::from(byte & 0x7f));
        let (packet, rest) = frames[digits..].split_at(length);
        // The ids from 0x80 on take two bytes; none of them matters here.
        out.push((i32::from(packet[0]), packet[1..].to_vec()));
        frames = rest;
    }
    out
}

/// The Logins and player messages in what the server sent.
fn events(frames: &[u8]) -> Vec<PlayEvent> {
    packets(frames)
        .into_iter()
        .filter_map(|(id, body)| match id {
            Login::ID => Some(PlayEvent::Joined(Box::new(decode(&body)))),
            PlayerChat::ID => Some(PlayEvent::PlayerChat(Box::new(decode(&body)))),
            _ => None,
        })
        .collect()
}

fn decode<P: Packet>(mut body: &[u8]) -> P {
    P::decode_body(&mut body).unwrap()
}

/// Whether the real client was still there when the server ended the scene.
fn stayed(connection: &Value) -> bool {
    let events = connection["events"].as_array().unwrap();
    events.iter().any(|e| e["kind"] == "disconnect")
}

#[test]
fn a_player_message_out_of_order_ends_the_connection_like_in_the_real_client() {
    let (mut kept, mut left) = (0, 0);
    for file in ["state", "limits", "senders", "signed"] {
        for scenario in recorded(file) {
            let name = scenario["name"].as_str().unwrap();
            // The other files have scenes about more than chat; the last two leave for a place in
            // the cache (`what_the_client_has_seen_is_what_the_real_one_has_seen`).
            if ["state", "limits"].contains(&file) && !name.starts_with("chat_")
                || EMPTY_PLACES.contains(&name)
            {
                continue;
            }
            // One order for all connections: the server of a transfer starts with a Login too.
            let mut order = ChatOrder::default();
            let connections = scenario["connections"].as_array().unwrap();
            let in_order = connections
                .iter()
                .flat_map(|connection| connection["events"].as_array().unwrap())
                .filter(|event| event["dir"] == "out" && event["state"] == "play")
                .flat_map(|event| events(&unhex(event["frames"].as_str().unwrap_or_default())))
                .all(|event| order.accept(&event));
            assert_eq!(in_order, stayed(connections.last().unwrap()), "{name}");
            *if in_order { &mut kept } else { &mut left } += 1;
        }
    }
    assert_eq!((kept, left), (57, 7));
}

/// Scenes that name a place in the cache of signatures that holds none.
const EMPTY_PLACES: [&str; 2] = ["delete_empty_place", "previous_unknown_place"];

/// What the client says about the messages it has seen: alone, or with its own chat line.
#[derive(Debug, PartialEq)]
enum Said {
    Count(i32),
    Line(LastSeenUpdate),
    InvalidPacket,
}

/// Up to three players take turns, with signed, badly signed, filtered, repeated and unsigned
/// messages, new sessions, players who leave and deleted messages, before and after a chat line of
/// our own.
#[test]
fn what_the_client_has_seen_is_what_the_real_one_has_seen() {
    let mut lines = 0;
    for scenario in recorded("senders").iter().chain(&recorded("signed")) {
        let name = scenario["name"].as_str().unwrap();
        // Its first line was on the way before the client had read what the server had already
        // sent; `enforced_signed_turns` is the same scene in order.
        if name == "signed_turns" {
            continue;
        }
        let connection = &scenario["connections"][0];
        let mut seen = SeenChat::default();
        let (mut ours, mut real) = (Vec::new(), Vec::new());
        for event in connection["events"].as_array().unwrap() {
            if event["state"] != "play" {
                continue;
            }
            if event["dir"] == "in" {
                let body = unhex(event["hex"].as_str().unwrap_or_default());
                if event["id"] == ChatAck::ID {
                    real.push(Said::Count(decode::<ChatAck>(&body).offset));
                } else if event["id"] == ChatMessage::ID {
                    real.push(Said::Line(decode::<ChatMessage>(&body).last_seen));
                    ours.push(Said::Line(seen.tracker.build_update().0));
                    lines += 1;
                }
                continue;
            }
            for (id, body) in packets(&unhex(event["frames"].as_str().unwrap_or_default())) {
                let mut result = Ok(());
                match id {
                    Login::ID => seen.join(decode::<Login>(&body).enforces_secure_chat),
                    PlayerInfoUpdate::ID => seen.players(&decode(&body)),
                    PlayerInfoRemove::ID => seen.players_gone(&decode(&body)),
                    PlayerChat::ID => result = seen.message(&decode(&body)),
                    DeleteChat::ID => result = seen.delete(&mut decode(&body)),
                    _ => {}
                }
                if result.is_err() {
                    ours.push(Said::InvalidPacket);
                }
                if let Some(ack) = seen.tracker.take_ack() {
                    ours.push(Said::Count(ack.offset));
                }
            }
        }
        if EMPTY_PLACES.contains(&name) {
            assert!(!stayed(connection), "{name}");
            real.push(Said::InvalidPacket);
        }
        assert_eq!(ours, real, "{name}");
    }
    assert!(lines > 60, "{lines}");
}

/// Seventy signed messages in one go.
#[test]
fn seen_messages_are_counted_like_in_the_real_client() {
    let scenarios = recorded("state");
    let scene = scenarios
        .iter()
        .find(|s| s["name"] == "seen_control")
        .unwrap();
    let real: Vec<i32> = scene["connections"][0]["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["dir"] == "in" && e["state"] == "play" && e["id"] == ChatAck::ID)
        .map(|e| {
            let body = unhex(e["hex"].as_str().unwrap());
            ChatAck::decode_body(&mut body.as_slice()).unwrap().offset
        })
        .collect();
    let mut tracker = LastSeenTracker::new();
    let ours: Vec<i32> = (0..70)
        .filter_map(|nth| {
            tracker.add_pending([nth + 1; 256], true);
            tracker.take_ack().map(|ack| ack.offset)
        })
        .collect();
    assert_eq!(real, [65]);
    assert_eq!(ours, real);
}
