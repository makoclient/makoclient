use mako_protocol::packet::Packet;
use mako_protocol::v774::hud::SoundHolder;
use mako_protocol::v774::hud::clientbound::Sound;

use super::*;
use crate::v774::mob_sounds as snd;

fn trace2(name: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mako-difftest/traces/1.21.11-mobs-ai2")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Ticks of the real run in which the sound `id` was sent.
fn real_sound_ticks(trace: &serde_json::Value, id: i32) -> Vec<i64> {
    let mut out = Vec::new();
    for tick in trace["ticks"].as_array().unwrap() {
        for p in tick["packets"].as_array().into_iter().flatten() {
            if p["type"] != "recv_sound" {
                continue;
            }
            let wire = p["wire"].as_str().unwrap();
            let bytes: Vec<u8> = (0..wire.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&wire[i..i + 2], 16).unwrap())
                .collect();
            let mut payload = vec![Sound::ID as u8];
            payload.extend(bytes);
            if let Ok(sound) = Sound::decode(&payload)
                && sound.sound == SoundHolder::Registry(id)
            {
                out.push(tick["tick"].as_i64().unwrap());
            }
        }
    }
    out
}

/// Ticks of a simulated run in which the sound `id` was sent.
fn sim_sound_ticks(
    kind: MobKind,
    at: [f64; 3],
    player_at: [f64; 3],
    id: i32,
    ticks: usize,
) -> Vec<i64> {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    mobs.spawn(kind, [at[0], ground, at[2]], 180.0);
    let players = [player([player_at[0], ground, player_at[2]])];
    let mut found = Vec::new();
    for tick in 0..ticks {
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        for p in &out.broadcast {
            if mako_protocol::packet::packet_id(p).ok() == Some(Sound::ID)
                && Sound::decode(p).is_ok_and(|s| s.sound == SoundHolder::Registry(id))
            {
                found.push(tick as i64);
            }
        }
    }
    found
}

#[test]
fn footsteps_and_arrows_follow_the_real_servers_sound_timing() {
    // Zombie footsteps while it walks up to the player (real: 36 to 122, 14.4 ticks apart).
    let real = real_sound_ticks(&trace2("02_sounds_zombie.json"), snd::ZOMBIE_STEP);
    let real_walk: Vec<i64> = real.iter().copied().filter(|t| *t < 130).collect();
    let sim = sim_sound_ticks(
        MobKind::Zombie,
        [0.5, 0.0, 12.5],
        [0.5, 0.0, 0.5],
        snd::ZOMBIE_STEP,
        130,
    );
    let gap = |t: &[i64]| (t[t.len() - 1] - t[0]) as f64 / (t.len() - 1) as f64;
    eprintln!(
        "zombie step gap: real {:.1}, ours {:.1}",
        gap(&real_walk),
        gap(&sim)
    );
    assert!((gap(&sim) / gap(&real_walk) - 1.0).abs() < 0.1);
    // A skeleton with a bow shoots every 60 ticks, the first at 23.
    let real = real_sound_ticks(&trace2("04_sounds_skeleton.json"), snd::SKELETON_SHOOT);
    let sim = sim_sound_ticks(
        MobKind::Skeleton,
        [0.5, 0.0, 12.5],
        [0.5, 0.0, 0.5],
        snd::SKELETON_SHOOT,
        300,
    );
    eprintln!("skeleton shots: real {real:?}, ours {sim:?}");
    assert!(sim.windows(2).all(|w| (58..=62).contains(&(w[1] - w[0]))));
    assert!((sim[0] - real[0]).abs() <= 3);
    assert_eq!(sim.len(), real.len());
}
