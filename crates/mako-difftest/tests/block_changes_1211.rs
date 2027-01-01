//! The recordings of `1.21.11-block-changes` can be read and hold everything: no change is missing, every
//! scheduled tick and block event that ran was asked for, and every one that was asked for ran.

use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use serde_json::Value;

mod block_log;
use block_log::{AIR, BlockLog, Entry, Pos, Result, Set, Timer, What, put, recording, state_at};

fn folder(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(kind)
        .join("1.21.11-block-changes")
}

fn scenes() -> Result<Vec<(String, Value)>> {
    let mut found = Vec::new();
    for file in std::fs::read_dir(folder("scenarios"))? {
        let scene: Value = serde_json::from_str(&std::fs::read_to_string(file?.path())?)?;
        found.push((scene["name"].as_str().ok_or("name")?.to_owned(), scene));
    }
    Ok(found)
}

#[test]
fn every_scene_has_its_recording() -> Result {
    let scenes = scenes()?;
    for (name, scene) in &scenes {
        let log = recording(name)?;
        let asked = &scene["block_log"];
        let [low, high] = log.area;
        assert_eq!(
            asked["box"],
            serde_json::json!([low, high].concat()),
            "{name}"
        );
        assert_eq!(asked["ticks"], log.ticks, "{name}");
        assert_eq!(
            asked["updates"].as_bool().unwrap_or(false),
            log.updates,
            "{name}"
        );
        assert!(log.entries.iter().all(|e| e.tick <= log.ticks), "{name}");
    }
    let wanted: BTreeSet<String> = scenes.into_iter().map(|(name, _)| name).collect();
    let mut recorded = BTreeSet::new();
    for file in std::fs::read_dir(folder("traces"))? {
        let file = file?.file_name().into_string().map_err(|_| "file name")?;
        recorded.insert(
            file.strip_suffix(".block-log.json")
                .ok_or("suffix")?
                .to_owned(),
        );
    }
    assert_eq!(wanted, recorded);
    Ok(())
}

#[test]
fn no_change_is_missing() -> Result {
    for (name, _) in scenes()? {
        let log = recording(&name)?;
        let mut now = log.start.clone();
        for (tick, set) in log.changes() {
            assert_eq!(
                state_at(&now, set.pos),
                set.old,
                "{name}, tick {tick}, {:?}",
                set.pos
            );
            put(&mut now, set);
        }
        assert_eq!(now, log.end, "{name}");
        assert_eq!(log.blocks_after(log.ticks), log.end, "{name}");
    }
    Ok(())
}

/// While the due ticks of a tick run, a block that is due but has not had its turn does not count as waiting:
/// asked for again, it runs now and once more after the delay (`water_flat`, tick 15, lines 55, 80 and 117 of
/// `log`, counted from 0).
#[test]
fn scheduled_ticks_run_when_they_were_asked_for() -> Result {
    for (name, _) in scenes()? {
        let log = recording(&name)?;
        let mut waiting: BTreeSet<(&Timer, i64)> = BTreeSet::new();
        for entry in &log.entries {
            let tick = i64::from(entry.tick);
            match &entry.what {
                What::Ask {
                    timer,
                    delay,
                    waits,
                    ..
                } => {
                    let last = waiting
                        .iter()
                        .filter(|(t, _)| *t == timer)
                        .map(|(_, due)| *due);
                    let last = last.max().unwrap_or(0);
                    if *waits {
                        assert!(last >= tick, "{name}, tick {tick}, {timer:?}");
                    } else {
                        assert!(last <= tick, "{name}, tick {tick}, {timer:?}");
                        assert!(waiting.insert((timer, tick + delay)), "{name}, {timer:?}");
                    }
                }
                What::Run(timer) => {
                    assert!(
                        waiting.remove(&(timer, tick)),
                        "{name}, tick {tick}, {timer:?}"
                    );
                }
                _ => {}
            }
        }
        waiting.retain(|(_, due)| *due <= i64::from(log.ticks));
        assert!(waiting.is_empty(), "{name}: {waiting:?} never ran");
    }
    Ok(())
}

#[test]
fn block_events_run_in_the_order_they_were_asked_for() -> Result {
    for (name, _) in scenes()? {
        let log = recording(&name)?;
        let mut asked = VecDeque::new();
        for entry in &log.entries {
            match &entry.what {
                What::AskEvent(event) => asked.push_back(event),
                What::Event { event, .. } => {
                    assert_eq!(
                        asked.pop_front(),
                        Some(event),
                        "{name}, tick {}",
                        entry.tick
                    );
                }
                _ => {}
            }
        }
        assert!(asked.is_empty(), "{name}: {asked:?} never ran");
    }
    Ok(())
}

/// When the state of a cell changed to one that `wanted` takes.
fn changed(log: &BlockLog, pos: Pos, wanted: impl Fn(&str) -> bool) -> Vec<u32> {
    let to = log
        .changes()
        .filter(|(_, set)| set.pos == pos && wanted(&set.new));
    to.map(|(tick, _)| tick).collect()
}

#[test]
fn every_scene_shows_what_it_is_for() -> Result {
    let gone = |state: &str| state == AIR;
    let on = |state: &str| state.contains("powered=true");
    let off = |state: &str| state.contains("powered=false");

    let torch = recording("torch_support")?;
    assert_eq!(changed(&torch, [-1, 5, 4], gone), [5]);
    assert_eq!(changed(&torch, [3, 4, 4], gone), [15]);

    let door = recording("door_support")?;
    assert_eq!(changed(&door, [-2, 5, 4], gone), [5]);
    assert_eq!(changed(&door, [-2, 6, 4], gone), [5]);
    assert_eq!(changed(&door, [2, 4, 4], gone), [15]);

    let sand = recording("sand_support")?;
    assert_eq!(state_at(&sand.end, [0, 4, 4]), "sand");
    assert_eq!(state_at(&sand.end, [0, 5, 4]), "sand");

    let falls = |e: &Entry| matches!(&e.what, What::Set(set) if set.old == "sand");
    for entry in sand.entries.iter().filter(|e| falls(e)) {
        let cause = entry.inside.map(|at| &sand.entries[at].what);
        assert!(matches!(cause, Some(What::Run(_))), "{entry:?}");
    }

    for (fluid, far) in [("water", 7), ("lava", 3)] {
        for place in ["flat", "edge"] {
            let log = recording(&format!("{fluid}_{place}"))?;
            let wet = log.changes().filter(|(_, set)| set.new.starts_with(fluid));
            let cells: BTreeSet<Pos> = wet.map(|(_, set)| set.pos).collect();
            assert!(cells.iter().any(|[x, _, _]| *x == far), "{fluid} {place}");
            assert!(
                !log.end.values().any(|state| state.starts_with(fluid)),
                "{fluid} {place}"
            );
        }
    }

    let lever = recording("lever_dust")?;
    let lit = lever.blocks_after(40);
    let lit = lit
        .iter()
        .filter(|(_, state)| state.contains("power=") && !state.contains("power=0,"));
    let lit: Vec<i32> = lit.map(|(pos, _)| pos[0]).collect();
    assert_eq!(lit, (0..15).collect::<Vec<_>>());

    let repeaters = recording("repeater_delays")?;
    for (x, delay) in [(-4, 2), (-2, 4), (0, 6), (2, 8)] {
        assert_eq!(changed(&repeaters, [x, 4, 5], on)[0], 5 + delay);
        assert_eq!(changed(&repeaters, [x, 4, 5], off)[0], 30 + delay);
    }
    assert!(changed(&repeaters, [4, 4, 5], on).is_empty());

    let torch = [1, 4, 4];
    let lit = |state: &str| state.contains("lit=true");
    let dark = |state: &str| state.contains("lit=false");
    let clock = recording("torch_clock")?;
    assert!(changed(&clock, torch, lit).len() > 3);

    let burnout = recording("torch_burnout")?;
    assert_eq!(changed(&burnout, torch, lit).last(), Some(&33));
    assert_eq!(changed(&burnout, torch, dark).last(), Some(&35));
    let burnt = burnout
        .entries
        .iter()
        .filter(|e| matches!(e.what, What::LevelEvent { pos, kind: 1502, .. } if pos == torch));
    assert_eq!(burnt.map(|e| e.tick).collect::<Vec<_>>(), [35]);
    assert_eq!(burnout.ticks, 240);
    assert!(dark(state_at(&burnout.end, torch)));

    let piston = recording("piston_push")?;
    assert_eq!(state_at(&piston.blocks_after(24), [-3, 4, 6]), "stone");
    assert_eq!(state_at(&piston.blocks_after(44), [-3, 4, 6]), "stone");
    assert_eq!(state_at(&piston.blocks_after(44), [1, 4, 5]), "stone");

    let plates = recording("pressure_plates")?;
    let buttons = recording("buttons")?;
    for (log, pos) in [
        (&plates, [-3, 4, 4]),
        (&plates, [3, 4, 4]),
        (&buttons, [0, 4, 2]),
        (&buttons, [-2, 4, 2]),
    ] {
        assert_eq!(
            (changed(log, pos, on).len(), changed(log, pos, off).len()),
            (1, 1),
            "{pos:?}"
        );
    }

    let notes = recording("note_block")?;
    assert!(
        notes
            .entries
            .iter()
            .any(|e| matches!(e.what, What::Event { .. }))
    );
    for scene in ["random_ticks", "random_ticks_natural"] {
        let log = recording(scene)?;
        assert!(
            log.entries
                .iter()
                .any(|e| matches!(e.what, What::Random(_))),
            "{scene}"
        );
        assert!(log.changes().count() > 0, "{scene}");
    }
    let grass = recording("random_ticks_natural")?;
    let spread = |set: &Set| set.old == "dirt" && set.new.starts_with("grass_block");
    assert!(grass.changes().any(|(_, set)| spread(set)));
    Ok(())
}

#[test]
fn a_log_that_does_not_fit_its_blocks_is_an_error() -> Result {
    let log = |line: &str| {
        BlockLog::parse(&format!(
            r#"{{"version":"1.21.11","box":[0,0,0,1,1,1],"ticks":1,"updates":false,"clock":0,"start":{{}},"end":{{"stone":["0 0 0"]}},"log":["@0","{line}"]}}"#
        ))
    };
    log("0 set 0 0 0 air stone 3")?.check()?;
    assert!(log("0 set 0 0 0 dirt stone 3")?.check().is_err());
    assert!(log("0 set 0 0 0 air dirt 3")?.check().is_err());
    assert!(log("0 set 0 0 0 air stone 3 refused")?.check().is_err());
    let outside = log("0 set 9 0 0 air stone 3")?;
    assert_eq!(outside.entries.len(), 1);
    assert_eq!(outside.changes().count(), 0);
    Ok(())
}

#[test]
fn a_recorder_that_missed_something_is_an_error() {
    let log = |line: &str| {
        BlockLog::parse(&format!(
            r#"{{"version":"1.21.11","box":[0,0,0,1,1,1],"ticks":1,"updates":false,"clock":0,"start":{{}},"end":{{}},"log":["@1",{line}]}}"#
        ))
    };
    assert!(log(r#""0 set 0 0 0 air stone 3""#).is_ok());
    for wrong in [
        r#""! missed 0 0 0 air stone""#,
        r#""0 set 0 0 0 air stone""#,
        r#""0 set 0 0 0 air stone 3 4""#,
        r#""1 set 0 0 0 air stone 3""#,
        r#""0 something 0 0 0""#,
    ] {
        assert!(log(wrong).is_err(), "{wrong}");
    }
}
