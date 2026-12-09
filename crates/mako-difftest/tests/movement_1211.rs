use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use mako_physics_v774::{
    BlockKind, BlockPhysics, CollisionWorld, Input, MovePacket, Player, Pose, SentState,
    TickOutput, movement_flags,
};
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const TRACE_HINT: &str = "record it with tools/oracle-1211 (see docs/17-minecraft-1-21-11.md)";

fn dir(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(kind)
        .join("1.21.11")
}

fn int(v: &Value) -> Result<i32> {
    Ok(i32::try_from(v.as_i64().ok_or("expected integer")?)?)
}

fn num(v: &Value) -> Result<f64> {
    v.as_f64().ok_or_else(|| "expected number".into())
}

fn hex64(v: &Value) -> Result<u64> {
    Ok(u64::from_str_radix(v.as_str().ok_or("expected hex")?, 16)?)
}

fn hex32(v: &Value) -> Result<u32> {
    Ok(u32::from_str_radix(v.as_str().ok_or("expected hex")?, 16)?)
}

fn physics_of(state: &str) -> Result<BlockPhysics> {
    let (name, props) = match state.split_once('[') {
        Some((name, rest)) => (name, rest.trim_end_matches(']')),
        None => (state, ""),
    };
    let short = name
        .strip_prefix("minecraft:")
        .ok_or("state needs minecraft:")?;
    let prop = |key: &str| {
        props
            .split(',')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v)
    };
    let kind = |kind| BlockPhysics {
        kind,
        ..BlockPhysics::AIR
    };
    let solid = |kind, friction, speed_factor, jump_factor| BlockPhysics {
        kind,
        friction,
        speed_factor,
        jump_factor,
    };
    Ok(match short {
        "air" => BlockPhysics::AIR,
        "stone" => BlockPhysics::SOLID,
        "water" => kind(BlockKind::Water),
        "lava" => kind(BlockKind::Lava),
        "cobweb" => kind(BlockKind::Cobweb),
        "ice" => solid(BlockKind::Ice, 0.98, 1.0, 1.0),
        "packed_ice" => solid(BlockKind::PackedIce, 0.98, 1.0, 1.0),
        "blue_ice" => solid(BlockKind::BlueIce, 0.989, 1.0, 1.0),
        "soul_sand" => solid(BlockKind::SoulSand, 0.6, 0.4, 1.0),
        "honey_block" => solid(BlockKind::Honey, 0.6, 0.4, 0.5),
        "slime_block" => solid(BlockKind::Slime, 0.8, 1.0, 1.0),
        "stone_slab" => BlockPhysics {
            kind: match prop("type") {
                Some("double") => BlockKind::Solid,
                Some("top") => BlockKind::SlabTop,
                _ => BlockKind::SlabBottom,
            },
            ..BlockPhysics::SOLID
        },
        other => return Err(format!("unsupported block state {other}").into()),
    })
}

struct GridWorld {
    blocks: HashMap<(i32, i32, i32), BlockPhysics>,
}

impl GridWorld {
    fn from_scenario(scenario: &Value) -> Result<Self> {
        let mut blocks = HashMap::new();
        for b in scenario["blocks"].as_array().ok_or("blocks")? {
            let corner = |key: &str| -> Result<[i32; 3]> {
                let list = b[key].as_array().ok_or("corner")?;
                Ok([int(&list[0])?, int(&list[1])?, int(&list[2])?])
            };
            let (from, to) = (corner("from")?, corner("to")?);
            let physics = physics_of(b["state"].as_str().ok_or("state")?)?;
            for x in from[0].min(to[0])..=from[0].max(to[0]) {
                for y in from[1].min(to[1])..=from[1].max(to[1]) {
                    for z in from[2].min(to[2])..=from[2].max(to[2]) {
                        blocks.insert((x, y, z), physics);
                    }
                }
            }
        }
        Ok(Self { blocks })
    }
}

impl CollisionWorld for GridWorld {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        self.blocks
            .get(&(x, y, z))
            .copied()
            .unwrap_or(BlockPhysics::AIR)
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<mako_physics_v774::Aabb>) {
        mako_physics_v774::collision::push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        (-8..=8).contains(&chunk_x) && (-8..=8).contains(&chunk_z)
    }
}

struct Step {
    ticks: usize,
    input: Input,
    yaw: Option<f32>,
    pitch: Option<f32>,
}

fn steps(scenario: &Value) -> Result<Vec<Step>> {
    scenario["steps"]
        .as_array()
        .ok_or("steps")?
        .iter()
        .map(|s| {
            let keys = s["keys"].as_str().unwrap_or("");
            Ok(Step {
                ticks: usize::try_from(int(&s["ticks"])?)?,
                input: Input {
                    forward: keys.contains('W'),
                    backward: keys.contains('S'),
                    left: keys.contains('A'),
                    right: keys.contains('D'),
                    jump: keys.contains('J'),
                    shift: keys.contains('N'),
                    sprint: keys.contains('R'),
                    using_item: false,
                },
                yaw: s.get("yaw").map(num).transpose()?.map(|v| v as f32),
                pitch: s.get("pitch").map(num).transpose()?.map(|v| v as f32),
            })
        })
        .collect()
}

fn pose_name(pose: Pose) -> &'static str {
    match pose {
        Pose::Standing => "STANDING",
        Pose::Crouching => "CROUCHING",
        Pose::Swimming => "SWIMMING",
        Pose::FallFlying => "FALL_FLYING",
        Pose::SpinAttack => "SPIN_ATTACK",
        Pose::Sleeping => "SLEEPING",
        Pose::Dying => "DYING",
    }
}

fn rust_packets(out: &TickOutput) -> Vec<String> {
    let mut list = Vec::new();
    if let Some(input) = out.input_packet {
        list.push(format!("input {}", input.inputs));
    }
    match out.move_packet {
        Some(MovePacket::Pos(p)) => list.push(format!(
            "position {:x} {:x} {:x} {}",
            p.x.to_bits(),
            p.y.to_bits(),
            p.z.to_bits(),
            p.flags
        )),
        Some(MovePacket::PosRot(p)) => list.push(format!(
            "position_look {:x} {:x} {:x} {:x} {:x} {}",
            p.x.to_bits(),
            p.y.to_bits(),
            p.z.to_bits(),
            p.yaw.to_bits(),
            p.pitch.to_bits(),
            p.flags
        )),
        Some(MovePacket::Rot(p)) => list.push(format!(
            "look {:x} {:x} {}",
            p.yaw.to_bits(),
            p.pitch.to_bits(),
            p.flags
        )),
        Some(MovePacket::StatusOnly(p)) => list.push(format!("ground {}", p.flags)),
        None => {}
    }
    list
}

fn java_packets(expected: &Value) -> Result<Vec<String>> {
    let mut list = Vec::new();
    for p in expected["packets"].as_array().ok_or("packets")? {
        let kind = p["type"].as_str().ok_or("type")?;
        let flags = || -> Result<u8> {
            Ok(movement_flags(
                p["on_ground"].as_bool().ok_or("on_ground")?,
                p["horizontal_collision"].as_bool().unwrap_or(false),
            ))
        };
        let bits64 = |key: &str| -> Result<String> { Ok(format!("{:x}", hex64(&p[key])?)) };
        let bits32 = |key: &str| -> Result<String> { Ok(format!("{:x}", hex32(&p[key])?)) };
        match kind {
            "input" => list.push(format!("input {}", int(&p["bits"])?)),
            "position" => list.push(format!(
                "position {} {} {} {}",
                bits64("x")?,
                bits64("y")?,
                bits64("z")?,
                flags()?
            )),
            "position_look" => list.push(format!(
                "position_look {} {} {} {} {} {}",
                bits64("x")?,
                bits64("y")?,
                bits64("z")?,
                bits32("yaw")?,
                bits32("pitch")?,
                flags()?
            )),
            "look" => list.push(format!(
                "look {} {} {}",
                bits32("yaw")?,
                bits32("pitch")?,
                flags()?
            )),
            "ground" => list.push(format!("ground {}", flags()?)),
            _ => {}
        }
    }
    Ok(list)
}

fn compare_tick(
    player: &Player,
    out: &TickOutput,
    input: Input,
    expected: &Value,
) -> Result<Vec<String>> {
    let mut diffs = Vec::new();
    let mut bits = |what: &str, ours: u64, key: &str| -> Result {
        let theirs = hex64(&expected[key])?;
        let both_zero = ours << 1 == 0 && theirs << 1 == 0;
        if ours != theirs && !both_zero {
            diffs.push(format!(
                "{what}: ours {:e} ({ours:x}) vs vanilla {:e} ({theirs:x})",
                f64::from_bits(ours),
                f64::from_bits(theirs)
            ));
        }
        Ok(())
    };
    bits("x", player.position[0].to_bits(), "x")?;
    bits("y", player.position[1].to_bits(), "y")?;
    bits("z", player.position[2].to_bits(), "z")?;
    bits("motion_x", player.velocity[0].to_bits(), "motion_x")?;
    bits("motion_y", player.velocity[1].to_bits(), "motion_y")?;
    bits("motion_z", player.velocity[2].to_bits(), "motion_z")?;
    let mut bits32 = |what: &str, ours: u32, key: &str| -> Result {
        let theirs = hex32(&expected[key])?;
        if ours != theirs {
            diffs.push(format!("{what}: ours {ours:x} vs vanilla {theirs:x}"));
        }
        Ok(())
    };
    bits32("yaw", player.yaw.to_bits(), "yaw")?;
    bits32("pitch", player.pitch.to_bits(), "pitch")?;
    bits32("eye_height", player.eye_height().to_bits(), "eye_height")?;
    let flags = [
        ("on_ground", player.on_ground, "on_ground"),
        ("sprinting", player.sprinting, "sprinting"),
        (
            "collided_horizontally",
            player.horizontal_collision,
            "collided_horizontally",
        ),
    ];
    for (what, ours, key) in flags {
        let theirs = expected[key].as_bool().ok_or("flag")?;
        if ours != theirs {
            diffs.push(format!("{what}: ours {ours} vs vanilla {theirs}"));
        }
    }
    let pose = expected["pose"].as_str().ok_or("pose")?;
    if pose_name(player.pose) != pose {
        diffs.push(format!(
            "pose: ours {} vs vanilla {pose}",
            pose_name(player.pose)
        ));
    }
    if i32::from(input.to_wire_bits()) != int(&expected["input"])? {
        diffs.push("input bits differ".to_string());
    }
    if let Some(fall) = expected.get("fall_distance") {
        let ours = f64::from(player.fall_distance).to_bits();
        let theirs = hex64(fall)?;
        if ours != theirs {
            diffs.push(format!(
                "fall_distance: ours {:e} vs vanilla {:e}",
                f64::from_bits(ours),
                f64::from_bits(theirs)
            ));
        }
    }
    let (ours, theirs) = (rust_packets(out), java_packets(expected)?);
    if ours != theirs {
        diffs.push(format!("packets: ours {ours:?} vs vanilla {theirs:?}"));
    }
    Ok(diffs)
}

fn build_player(initial: &Value) -> Result<Player> {
    let mut player = Player::new(
        f64::from_bits(hex64(&initial["x"])?),
        f64::from_bits(hex64(&initial["y"])?),
        f64::from_bits(hex64(&initial["z"])?),
        f32::from_bits(hex32(&initial["yaw"])?),
        f32::from_bits(hex32(&initial["pitch"])?),
    );
    player.velocity = [
        f64::from_bits(hex64(&initial["motion_x"])?),
        f64::from_bits(hex64(&initial["motion_y"])?),
        f64::from_bits(hex64(&initial["motion_z"])?),
    ];
    player.on_ground = initial["on_ground"].as_bool().ok_or("on_ground")?;
    let last = &initial["last_sent"];
    if last.is_null() {
        return Err("trace has no last_sent state; record it again".into());
    }
    player.sent = SentState {
        position: [
            f64::from_bits(hex64(&last["x"])?),
            f64::from_bits(hex64(&last["y"])?),
            f64::from_bits(hex64(&last["z"])?),
        ],
        yaw: f32::from_bits(hex32(&last["yaw"])?),
        pitch: f32::from_bits(hex32(&last["pitch"])?),
        on_ground: last["on_ground"].as_bool().ok_or("on_ground")?,
        horizontal_collision: last["horizontal_collision"].as_bool().unwrap_or(false),
        ticks_since_position: int(&last["ticks_since_position"])?,
        inputs: Some(u8::try_from(int(&last["input"])?)?),
    };
    Ok(player)
}

fn replay(path: &Path) -> Result<Vec<String>> {
    let scenario: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let name = scenario["name"].as_str().ok_or("name")?;
    let trace_path = dir("traces").join(format!("{name}.json"));
    let trace: Value = serde_json::from_str(
        &fs::read_to_string(&trace_path)
            .map_err(|e| format!("missing trace {} ({e}); {TRACE_HINT}", trace_path.display()))?,
    )?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let (initial, recorded) = ticks.split_first().ok_or("empty trace")?;
    let world = GridWorld::from_scenario(&scenario)?;
    let mut player = build_player(initial)?;
    let mut expected = recorded.iter();
    let mut tick = 0usize;
    for step in steps(&scenario)? {
        for _ in 0..step.ticks {
            if let Some(yaw) = step.yaw {
                player.yaw = yaw;
            }
            if let Some(pitch) = step.pitch {
                player.pitch = pitch;
            }
            let out = player.tick(step.input, &world);
            let want = expected
                .next()
                .ok_or_else(|| format!("{name}: trace has fewer ticks than the scenario"))?;
            let diffs = compare_tick(&player, &out, step.input, want)?;
            if let Some(first) = diffs.first() {
                return Ok(vec![format!("{name} tick {tick}: {first}")]);
            }
            tick += 1;
        }
    }
    if expected.next().is_some() {
        return Err(format!("{name}: trace has more ticks than the scenario").into());
    }
    Ok(Vec::new())
}

fn scenario_paths() -> Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir("scenarios"))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?;
    paths.retain(|p| p.extension().is_some_and(|e| e == "json"));
    paths.sort();
    Ok(paths)
}

#[test]
fn scenarios_are_well_formed_and_run_on_the_rust_player() -> Result {
    let paths = scenario_paths()?;
    assert!(!paths.is_empty());
    for path in paths {
        let scenario: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
        let name = scenario["name"].as_str().ok_or("name")?;
        let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("stem")?;
        assert!(stem.ends_with(name), "{stem} must end with its name {name}");
        let world = GridWorld::from_scenario(&scenario)?;
        let start = &scenario["start"];
        let mut player = Player::new(
            num(&start["x"])?,
            num(&start["y"])?,
            num(&start["z"])?,
            num(&start["yaw"])? as f32,
            num(&start["pitch"])? as f32,
        );
        for step in steps(&scenario)? {
            for _ in 0..step.ticks {
                if let Some(yaw) = step.yaw {
                    player.yaw = yaw;
                }
                if let Some(pitch) = step.pitch {
                    player.pitch = pitch;
                }
                player.tick(step.input, &world);
                assert!(
                    player.position.iter().all(|v| v.is_finite()),
                    "{name}: position left the finite range"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn movement_matches_vanilla_1_21_11_tick_for_tick() -> Result {
    let mut failures = Vec::new();
    for path in scenario_paths()? {
        if path.file_stem().is_some_and(|s| s == "00_warmup") {
            continue;
        }
        failures.extend(replay(&path).map_err(|e| format!("{}: {e}", path.display()))?);
    }
    assert!(
        failures.is_empty(),
        "first mismatch per scenario:\n{}",
        failures.join("\n")
    );
    Ok(())
}
