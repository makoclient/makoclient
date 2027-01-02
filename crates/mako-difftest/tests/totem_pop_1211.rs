//! The item that saves the player and flies up to the eye: where the real 1.21.11 client puts it in
//! every recorded frame (`record_hand` of `tools/oracle-1211`), against `flying_item`.

use std::error::Error;
use std::fs;
use std::path::PathBuf;

use glam::{Mat4, Vec3};
use mako_render::first_person::{FLIGHT_TICKS, flying_item};
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

/// Each scene with its window and the ticks in which the server saves the player.
const SCENES: &[(&str, [f32; 2], &[i64])] = &[
    ("pop_first", [854.0, 480.0], &[10]),
    ("pop_wide", [1200.0, 480.0], &[10, 70]),
    ("pop_square", [640.0, 640.0], &[10, 70]),
    ("pop_behind", [854.0, 480.0], &[10]),
    ("pop_stick", [854.0, 480.0], &[10]),
    ("pop_looking_down", [854.0, 480.0], &[10]),
    ("pop_running", [854.0, 480.0], &[30]),
    ("pop_again", [854.0, 480.0], &[10, 27]),
];
const CLOSE: f32 = 2e-3;

struct Frame {
    tick: i64,
    partial: f32,
    sprite: String,
    matrix: Mat4,
}

fn frames(scene: &str) -> Result<Vec<Frame>> {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("traces/1.21.11-totem-pop")
        .join(format!("{scene}.json"));
    let trace: Value = serde_json::from_slice(&fs::read(file)?)?;
    let mut frames = Vec::new();
    for tick in trace["ticks"].as_array().ok_or("ticks")? {
        for frame in tick["screen_items"].as_array().into_iter().flatten() {
            let matrix: Vec<f32> = serde_json::from_value(frame["matrix"].clone())?;
            frames.push(Frame {
                tick: tick["tick"].as_i64().ok_or("tick")?,
                partial: frame["partial"].as_f64().ok_or("partial")? as f32,
                sprite: frame["sprite"].as_str().ok_or("sprite")?.to_owned(),
                matrix: Mat4::from_cols_slice(&matrix),
            });
        }
    }
    Ok(frames)
}

/// The `fixed` display of a flat item: half a turn, around the middle of its cell.
fn display() -> Mat4 {
    Mat4::from_rotation_y(std::f32::consts::PI) * Mat4::from_translation(Vec3::splat(-0.5))
}

fn middle(matrix: Mat4) -> Vec3 {
    matrix.transform_point3(Vec3::splat(0.5))
}

#[test]
fn the_item_flies_as_in_the_real_client() -> Result {
    for &(scene, [width, height], saves) in SCENES {
        let frames = frames(scene)?;
        for (index, save) in saves.iter().enumerate() {
            let next = saves.get(index + 1).map_or(i64::MAX, |next| next + 1);
            let first = save + 1;
            // The server's word can come after the first frames of its tick: they still show the
            // flight before, near the eye, and a new one starts far away.
            let old = |frame: &&Frame| frame.tick == first && middle(frame.matrix).z > -5.0;
            let flight: Vec<_> = frames
                .iter()
                .filter(|frame| (first..next).contains(&frame.tick) && !old(frame))
                .map(|frame| ((frame.tick - first) as f32 + frame.partial, frame.matrix))
                .collect();
            assert!(flight.len() > 10, "{scene} {save}: {}", flight.len());
            // How far it flies next to the middle is random: read it where it is widest.
            let aside = |age: f32| middle(flying_item(age, [1.0; 2]) * display()).x;
            let &(age, matrix) = flight
                .iter()
                .max_by(|a, b| aside(a.0).total_cmp(&aside(b.0)))
                .ok_or("frames")?;
            let drift = [middle(matrix).x, middle(matrix).y].map(|at| at / aside(age));
            assert!(drift[0].abs() <= 0.3 * width / height, "{scene} {drift:?}");
            assert!(drift[1].abs() <= 0.3, "{scene} {drift:?}");
            for &(age, real) in &flight {
                let ours = flying_item(age, drift) * display();
                let off = (ours - real).abs().to_cols_array();
                let off = off.into_iter().fold(0.0, f32::max);
                assert!(
                    off < CLOSE,
                    "{scene} {save}, age {age}: {off}\n{ours}\n{real}"
                );
            }
            if next == i64::MAX {
                let last = flight.iter().map(|(age, _)| *age).fold(0.0, f32::max);
                let end = FLIGHT_TICKS as f32;
                assert!((end - 1.0..end).contains(&last), "{scene} {save}: {last}");
            }
        }
    }
    Ok(())
}

/// With a stick that saves its holder in the main hand and a totem in the off hand.
#[test]
fn the_main_hand_saves_first() -> Result {
    let mut shown: Vec<(i64, String)> = Vec::new();
    for frame in frames("pop_main_first")? {
        if shown.last().is_none_or(|(_, last)| *last != frame.sprite) {
            shown.push((frame.tick, frame.sprite));
        }
    }
    let expected = [(11, "stick"), (61, "totem_of_undying")];
    assert_eq!(
        shown,
        expected.map(|(tick, item)| (tick, format!("minecraft:item/{item}")))
    );
    Ok(())
}

#[test]
fn nothing_flies_with_the_hud_hidden_or_for_others() -> Result {
    for scene in ["pop_no_hud", "pop_zombie"] {
        assert!(frames(scene)?.is_empty(), "{scene}");
    }
    Ok(())
}
