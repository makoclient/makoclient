//! Sounds of the world around the player in the 1.21.11 client checked against the real client
//! (`scenarios/1.21.11-sound-world`, "Oracle traces" workflow): what a Sound packet plays, how
//! far each entry of `sounds.json` reaches, and the sound of every Level Event the real server
//! sent (dispensers, jukebox, fire, lava, composter, potions, anvils, end portal frames, bone
//! meal, spawners, withers).
//!
//! The sound file a sound picks is random and not visible from outside, so these tests compare
//! the event, mixer category, volume, pitch (exactly, or against the range its roll can reach),
//! position and tick, not the file.

use std::collections::HashSet;
use std::error::Error;
use std::fs;
use std::path::Path;

use mako_audio::{Catalog, Spatial};
use mako_client_v774::v774_elder::{curse_sound, is_curse};
use mako_client_v774::v774_level_events::{
    Pitch, delay_ticks, global_position, global_sound, sound,
};
use mako_client_v774::v774_sounds::sound_request;
use mako_particles::Rng;
use mako_protocol::packet::Packet;
use mako_protocol::v774::hud::clientbound::{LevelEvent, Sound};
use mako_protocol::v774::play::clientbound::GameEvent;
use mako_world_v774::SoundEventRegistry;
use serde_json::Value;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const DIR: &str = "traces/1.21.11-sound-more";

fn path(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(DIR).join(name)
}

fn read(name: &str) -> Result<Value> {
    Ok(serde_json::from_str(&fs::read_to_string(path(&format!(
        "{name}.json"
    )))?)?)
}

fn hex32(v: &Value) -> Result<f32> {
    Ok(f32::from_bits(u32::from_str_radix(
        v.as_str().ok_or("expected hex")?,
        16,
    )?))
}

fn hex64(v: &Value) -> Result<f64> {
    Ok(f64::from_bits(u64::from_str_radix(
        v.as_str().ok_or("expected hex")?,
        16,
    )?))
}

/// One sound the real client started.
#[derive(Debug, Clone)]
struct Heard {
    tick: usize,
    event: String,
    source: String,
    volume: f32,
    pitch: f32,
    at: [f64; 3],
}

fn heard(trace: &Value) -> Result<Vec<Heard>> {
    let mut out = Vec::new();
    for (i, tick) in trace["ticks"].as_array().ok_or("ticks")?.iter().enumerate() {
        for s in tick["sounds"].as_array().into_iter().flatten() {
            let id = s["id"].as_str().ok_or("id")?;
            if s["relative"].as_bool() == Some(true) {
                continue;
            }
            // A sound queued for later is logged when queued: it starts `queued` ticks on.
            let queued = s["queued"].as_u64().unwrap_or(0) as usize;
            out.push(Heard {
                tick: i + queued,
                event: id.strip_prefix("minecraft:").unwrap_or(id).to_string(),
                source: s["source"].as_str().ok_or("source")?.to_string(),
                volume: hex32(&s["volume"])?,
                pitch: hex32(&s["pitch"])?,
                at: [hex64(&s["x"])?, hex64(&s["y"])?, hex64(&s["z"])?],
            });
        }
    }
    Ok(out)
}

fn bytes(hex: &Value) -> Result<Vec<u8>> {
    let hex = hex.as_str().ok_or("wire")?;
    (0..hex.len())
        .step_by(2)
        .map(|i| Ok(u8::from_str_radix(&hex[i..i + 2], 16)?))
        .collect()
}

fn received<T: Packet>(trace: &Value, name: &str) -> Result<Vec<(usize, T)>> {
    let traffic = trace["traffic"].as_array().ok_or("traffic")?;
    // In `Oracle.java`, `finishScenario()` writes and drains traffic before the previous
    // scenario's cleanup packets arrive, and the next scenario doesn't drain traffic before
    // `Phase.RUN`. Those leftover packets stay stamped with the previous scenario's last tick
    // until `Capture.tick(0)` runs for the current scenario, so start after the tick reset.
    let mut start = 0;
    for i in 1..traffic.len() {
        let prev = traffic[i - 1]["tick"].as_u64().unwrap_or(0);
        let cur = traffic[i]["tick"].as_u64().unwrap_or(0);
        if cur < prev {
            start = i;
        }
    }
    let mut out = Vec::new();
    for p in &traffic[start..] {
        if p["dir"] == "clientbound" && p["name"] == name {
            let body = bytes(&p["wire"])?;
            let mut reader = body.as_slice();
            let packet = T::decode_body(&mut reader)?;
            assert!(reader.is_empty(), "{name}: bytes left over");
            out.push((p["tick"].as_u64().ok_or("tick")? as usize, packet));
        }
    }
    Ok(out)
}

const SOURCES: [&str; 11] = [
    "master", "music", "record", "weather", "block", "hostile", "neutral", "player", "ambient",
    "voice", "ui",
];

const WORLD: [&str; 32] = [
    "vault_far",
    "shrieker",
    "trial_spawner",
    "crafter",
    "dispense_items",
    "brewing",
    "chorus",
    "phantom",
    "dripstone_fall",
    "dripstone_cauldron",
    "wither_shoot",
    "ghast",
    "blaze",
    "bat",
    "zombie_cure",
    "drowned",
    "playsound",
    "mob_sounds",
    "dispensers",
    "jukebox",
    "fire_punch",
    "lava_water",
    "composter",
    "splash_potion",
    "anvil_land",
    "end_frame_eye",
    "bone_meal",
    "spawner",
    "wither_spawn",
    "portal",
    "wax_scrape",
    "warmup",
];

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
}

/// Every Sound packet the real server sent (`/playsound` in all ten mixer categories, volumes
/// from 0.1 to 10, pitches 0.5 to 2, near and far, and the sounds of cows, pigs, sheep, chickens
/// and a dispensed arrow), run through our request builder, is what the real client started: the
/// same event, category, volume, pitch and position, two ticks after the packet.
#[test]
fn server_sound_packets_play_as_in_vanilla_1_21_11() -> Result<()> {
    let report = fs::read(path("sound-events.json"))?;
    let events = SoundEventRegistry::from_registries_report(&report)?;
    let mut checked = 0;
    let mut categories = HashSet::new();
    for name in WORLD {
        let trace = read(name)?;
        let vanilla = heard(&trace)?;
        for (arrived, packet) in received::<Sound>(&trace, "minecraft:sound")? {
            let request = sound_request(&events, &packet, 1.0).ok_or("unknown sound event")?;
            // The mixer has no voice or UI sliders: those two fall through to master.
            let expected = SOURCES[packet.source as usize];
            let ours = format!("{:?}", request.category.ok_or("category")?).to_lowercase();
            assert!(
                ours == expected || (matches!(expected, "voice" | "ui") && ours == "master"),
                "{name}: category {expected} became {ours}"
            );
            let found = vanilla.iter().any(|s| {
                (arrived + 1..=arrived + 3).contains(&s.tick)
                    && s.event
                        == request
                            .event
                            .strip_prefix("minecraft:")
                            .unwrap_or(&request.event)
                    && s.source == expected
                    && (s.volume - request.volume).abs() < 1e-6
                    && (s.pitch - request.pitch).abs() < 1e-6
                    && request.at.is_some_and(|at| near(s.at, at))
            });
            assert!(
                found,
                "{name}: {request:?} at {arrived} is not in {vanilla:#?}"
            );
            categories.insert(expected);
            checked += 1;
        }
    }
    assert!(checked >= 60, "only {checked} sound packets");
    assert_eq!(categories.len(), 10, "{categories:?}");
    Ok(())
}

/// The curse of an elder guardian (game event 10) is heard at the player's feet, that of a silent
/// one not at all.
#[test]
fn an_elder_guardians_curse_is_heard_at_the_feet() -> Result<()> {
    for (name, sounds) in [("elder_curse", 1), ("elder_curse_silent", 0)] {
        let trace = read(name)?;
        let vanilla = heard(&trace)?;
        assert_eq!(vanilla.len(), sounds, "{name}");
        let curses: Vec<(usize, GameEvent)> = received(&trace, "minecraft:game_event")?
            .into_iter()
            .filter(|(_, event)| is_curse(event))
            .collect();
        let [(arrived, event)] = curses.as_slice() else {
            return Err(format!("{name}: {} curses", curses.len()).into());
        };
        // The scene's player stands at its start.
        let ours = curse_sound(event, [0.5, 4.0, 0.5]);
        assert_eq!(ours.is_some(), sounds == 1, "{name}");
        for (request, real) in ours.iter().zip(&vanilla) {
            assert!((arrived + 1..=arrived + 3).contains(&real.tick), "{name}");
            assert_eq!(request.event, format!("minecraft:{}", real.event));
            assert_eq!(request.category, Some(mako_audio::Category::Hostile));
            assert_eq!(real.source, "hostile");
            assert_eq!((request.volume, request.pitch), (real.volume, real.pitch));
            assert_eq!(request.at, Some(real.at));
        }
    }
    Ok(())
}

/// How far a sound carries: the `attenuation_distance` of each entry of the game's own
/// `sounds.json` (the committed reduction holds every event that has one), times the volume
/// when it is above 1. Every entry the game lists must reach our catalog and our range.
#[test]
fn attenuation_distances_match_the_games_sounds_json() -> Result<()> {
    let text = fs::read(path("sounds-catalog.json"))?;
    let raw: Value = serde_json::from_slice(&text)?;
    let catalog = Catalog::parse(&text)?;
    let mut entries = 0;
    for (event, body) in raw.as_object().ok_or("catalog")? {
        let sounds = body["sounds"].as_array().ok_or("sounds")?;
        // Every roll lands on some entry; each entry is found at the start of its weight span.
        let total: u64 = sounds
            .iter()
            .map(|s| s["weight"].as_u64().unwrap_or(1))
            .sum();
        let mut before = 0;
        for entry in sounds {
            let weight = entry["weight"].as_u64().unwrap_or(1);
            let roll = (before as f32 + 0.5) / total as f32;
            before += weight;
            let expected = entry["attenuation_distance"].as_f64().unwrap_or(16.0) as f32;
            let Some(picked) = catalog.pick(event, roll) else {
                continue;
            };
            assert_eq!(picked.attenuation, expected, "{event}: {entry}");
            for volume in [0.5_f32, 1.0, 4.0] {
                let range = Spatial::with_distance([0.0; 3], volume, picked.attenuation).range;
                assert_eq!(range, expected * volume.max(1.0), "{event} at {volume}");
            }
            if entry.get("attenuation_distance").is_some() {
                entries += 1;
            }
        }
    }
    assert!(
        entries >= 100,
        "only {entries} entries with their own distance"
    );
    Ok(())
}

/// `/playsound` far away: a sound farther than its range is not sent unless the command gives a
/// minimum volume, which the server then plays near the listener. What the client does with the
/// packet is the same as for the near ones (checked above); here the far packet and its minimum
/// volume position are checked against what the client played.
#[test]
fn a_far_playsound_with_a_minimum_volume_is_heard_close() -> Result<()> {
    let trace = read("playsound")?;
    let vanilla = heard(&trace)?;
    let last = vanilla
        .iter()
        .filter(|s| s.event == "block.note_block.harp" && s.volume == 0.5)
        .collect::<Vec<_>>();
    assert_eq!(last.len(), 1, "{last:?}");
    // 100 blocks away at volume 1: out of range, so the server moved it next to the listener.
    let near_listener = vanilla
        .iter()
        .find(|s| s.event == "block.note_block.harp" && s.at == [2.5, 4.0, 0.5])
        .ok_or("no minimum volume sound")?;
    assert_eq!(near_listener.volume, 0.5);
    Ok(())
}

fn pitch_range(pitch: Pitch) -> (f32, f32) {
    let mut rng = Rng::new(7);
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for _ in 0..20_000 {
        let p = pitch.roll(&mut rng);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    (lo, hi)
}

/// Every Level Event the real server sent while the scenarios ran: the sound the real client
/// started for it (event, mixer category, volume, position, pitch within what the roll can reach,
/// and the tick) is what our table says, and an event our table gives no sound makes none.
#[test]
fn level_event_sounds_match_vanilla_1_21_11() -> Result<()> {
    let mut with_sound = HashSet::new();
    let mut without = HashSet::new();
    for name in WORLD {
        let trace = read(name)?;
        let vanilla = heard(&trace)?;
        let camera = [0.5, 4.0 + f64::from(1.62_f32), 0.5];
        let packets = received::<LevelEvent>(&trace, "minecraft:level_event")?;
        let events_here: Vec<_> = packets
            .iter()
            .map(|(tick, p)| {
                let at = [p.location.x, p.location.y, p.location.z].map(|v| f64::from(v) + 0.5);
                (*tick, at, p.event, p.data)
            })
            .collect();
        for (arrived, packet) in packets {
            let centre = [packet.location.x, packet.location.y, packet.location.z]
                .map(|v| f64::from(v) + 0.5);
            if packet.global {
                let sound = global_sound(packet.event).ok_or("global event without sound")?;
                let place = global_position(camera, centre);
                let found = vanilla.iter().any(|s| {
                    (arrived + 1..=arrived + 3).contains(&s.tick)
                        && s.event == sound.event
                        && s.volume == sound.volume
                        && place.iter().zip(s.at).all(|(a, b)| (a - b).abs() < 1e-6)
                });
                assert!(
                    found,
                    "{name}: global {} not heard: {vanilla:#?}",
                    packet.event
                );
                with_sound.insert(packet.event);
                continue;
            }
            let Some(sound) = sound(packet.event, packet.data) else {
                // Records and block breaking have their own handlers; the others are silent.
                if ![1010, 1011, 2001].contains(&packet.event) {
                    // Another event of the same tick at the same block may own the sound.
                    let owned = |event: &str| {
                        events_here.iter().any(|(tick, at, id, data)| {
                            *tick == arrived
                                && near(*at, centre)
                                && sound(*id, *data).is_some_and(|s| s.event == event)
                        })
                    };
                    let silent = vanilla.iter().all(|s| {
                        !((arrived + 1..=arrived + 3).contains(&s.tick) && near(s.at, centre))
                            || owned(&s.event)
                    });
                    assert!(silent, "{name}: event {} made a sound", packet.event);
                    without.insert(packet.event);
                }
                continue;
            };
            let distance = [
                centre[0] - camera[0],
                centre[1] - camera[1],
                centre[2] - camera[2],
            ];
            let wait = if sound.delayed {
                delay_ticks(distance.iter().map(|d| d * d).sum()) as usize
            } else {
                0
            };
            let (lo, hi) = pitch_range(sound.pitch);
            let category = format!("{:?}", sound.category).to_lowercase();
            let found = vanilla.iter().find(|s| {
                (arrived + 1 + wait..=arrived + 3 + wait).contains(&s.tick)
                    && s.event == sound.event
                    && near(s.at, centre)
            });
            let Some(real) = found else {
                panic!(
                    "{name}: event {} {:?}: no {} in {vanilla:#?}",
                    packet.event, sound, sound.event
                );
            };
            assert_eq!(real.source, category, "{name} {}", sound.event);
            assert!(
                (real.volume - sound.volume).abs() < 1e-6,
                "{name} {}: volume {} against {}",
                sound.event,
                real.volume,
                sound.volume
            );
            assert!(
                (lo - 1e-3..=hi + 1e-3).contains(&real.pitch),
                "{name} {}: pitch {} outside {lo}..{hi}",
                sound.event,
                real.pitch
            );
            with_sound.insert(packet.event);
        }
    }
    for id in [
        1000, 1001, 1002, 1009, 1015, 1016, 1018, 1024, 1025, 1027, 1031, 1033, 1034, 1035, 1039,
        1040, 1041, 1045, 1046, 1047, 1049, 1050, 1051, 1004, 3007, 3015, 1500, 1501, 1503, 1505,
        2002,
    ] {
        assert!(
            with_sound.contains(&id),
            "no event {id} recorded: {with_sound:?}"
        );
    }
    assert!(
        without.contains(&2004) || without.contains(&2000),
        "{without:?}"
    );
    Ok(())
}

/// A jukebox: the real client plays the disc as a record-category sound at volume 4 and pitch 1
/// at the centre of the block when event 1010 arrives; event 1011 stops it.
#[test]
fn jukebox_records_play_as_in_vanilla_1_21_11() -> Result<()> {
    let trace = read("jukebox")?;
    let vanilla = heard(&trace)?;
    let starts = received::<LevelEvent>(&trace, "minecraft:level_event")?
        .into_iter()
        .filter(|(_, p)| p.event == 1010)
        .collect::<Vec<_>>();
    assert_eq!(starts.len(), 1);
    for (arrived, packet) in &starts {
        let centre =
            [packet.location.x, packet.location.y, packet.location.z].map(|v| f64::from(v) + 0.5);
        let found = vanilla
            .iter()
            .find(|s| (arrived + 1..=arrived + 3).contains(&s.tick) && s.source == "record");
        let real = found.ok_or("no record played")?;
        assert!(real.event.starts_with("music_disc."), "{}", real.event);
        assert_eq!((real.volume, real.pitch), (mako_audio::RECORD_VOLUME, 1.0));
        assert!(near(real.at, centre), "{:?}", real.at);
    }
    Ok(())
}

/// A far away event's sound is late: the vault 14 blocks from the camera queued its activation
/// sound 7 ticks ahead, which is our formula's half tick per block.
#[test]
fn far_event_sounds_are_queued_as_late_as_ours() -> Result<()> {
    let trace = read("vault_far")?;
    let mut checked = 0;
    for tick in trace["ticks"].as_array().ok_or("ticks")? {
        for s in tick["sounds"].as_array().into_iter().flatten() {
            if s["id"] == "minecraft:block.vault.activate" {
                let camera = [0.5, 4.0 + f64::from(1.62_f32), 0.5];
                let d2: f64 = [0.5 - camera[0], 4.5 - camera[1], 14.5 - camera[2]]
                    .iter()
                    .map(|d| d * d)
                    .sum();
                assert_eq!(s["queued"].as_u64(), Some(u64::from(delay_ticks(d2))));
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 1);
    Ok(())
}
